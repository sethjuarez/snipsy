//! A whole project in one declarative file. `apply` converges a project
//! folder to a spec through the same raw store and validator every other
//! edit uses; `export` writes a project back out as a spec.
//!
//! Entities are matched by ID, so re-applying an unchanged spec writes
//! nothing. A list left out of the spec leaves that part of the project as it
//! is (or empties it with `prune`). Fields this build doesn't know about are
//! kept on every entity the spec updates.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::images::{self, IMAGES_DIR, MAX_IMAGE_BYTES};
use crate::models::{Project, ProjectVariable, Script, TextSnippet, VideoSnippet};
use crate::ops::{self, OpError, OpResult};
use crate::rules;
use crate::store::{self, automation_file, RawProject, PROJECT_FILE, TEXT_SNIPPETS_FILE, VIDEO_SNIPPETS_FILE};
use crate::validate::{self, Issue, Report};

pub const SPEC_VERSION: u32 = 1;
pub const VIDEOS_DIR: &str = "videos";

/// A whole Snipsy project. Snippets and automations use the same shapes as
/// the project files (see `snipsy-cli schema`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectSpec {
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Always 1.
    pub spec_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectInfo>,
    /// The full variable list, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<ProjectVariable>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_snippets: Option<Vec<TextSnippet>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_snippets: Option<Vec<VideoSnippet>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automations: Option<Vec<Script>>,
    /// Images referenced as `{{image:<key>}}`, copied into `images/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<ImageAsset>>,
    /// Video files referenced by video snippets, copied into `videos/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub videos: Option<Vec<VideoAsset>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectInfo {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageAsset {
    /// File name inside `images/`, e.g. `logo.png`.
    pub key: String,
    /// Image file to copy, relative to the spec file's folder or absolute.
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VideoAsset {
    /// Path inside the project, `videos/<name>`, as used by `videoFile`.
    pub file: String,
    /// Video file to copy, relative to the spec file's folder or absolute.
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Add,
    Update,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Project,
    Variable,
    TextSnippet,
    VideoSnippet,
    Automation,
    Image,
    Video,
}

/// One entity `apply` adds, updates or removes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub action: Action,
    pub kind: Kind,
    pub id: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ApplyOptions {
    /// Remove entities the spec doesn't list; an omitted list means empty.
    pub prune: bool,
    /// Plan only; write nothing.
    pub dry_run: bool,
}

/// What `apply` did (or, on a dry run, would do).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    /// The folder had no project and one was (or would be) created.
    pub created: bool,
    pub dry_run: bool,
    pub changes: Vec<Change>,
    /// Files written or deleted, relative to the project folder.
    pub files: Vec<String>,
    pub warnings: Vec<Issue>,
}

/// Reads a spec file. Relative asset sources resolve against its folder.
pub fn load_spec(path: &Path) -> OpResult<(ProjectSpec, PathBuf)> {
    let text = fs::read_to_string(path)
        .map_err(|e| OpError::Invalid(format!("Couldn't read spec {}: {e}", path.display())))?;
    let spec = parse_spec(&text)?;
    let base = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Ok((spec, base))
}

pub fn parse_spec(text: &str) -> OpResult<ProjectSpec> {
    let spec: ProjectSpec = serde_json::from_str(text)
        .map_err(|e| OpError::Invalid(format!("The spec doesn't match the Snipsy spec format: {e}")))?;
    if spec.spec_version != SPEC_VERSION {
        return Err(OpError::Invalid(format!(
            "Unsupported specVersion {}; this snipsy-cli understands {SPEC_VERSION}.",
            spec.spec_version
        )));
    }
    Ok(spec)
}

/// Converges the project in `dir` to `spec`. A folder that is missing or
/// empty becomes a new project. Nothing is written if the result would be
/// invalid, so a bad spec leaves the folder exactly as it was.
pub fn apply(dir: &Path, spec: &ProjectSpec, base: &Path, options: ApplyOptions) -> OpResult<Applied> {
    check_spec_shape(spec, base)?;
    if dir.join(PROJECT_FILE).is_file() {
        let mut changes = Vec::new();
        let outcome = ops::mutate_with(dir, !options.dry_run, |raw, before| {
            changes = converge(raw, spec, base, options.prune, before)?;
            Ok(())
        })?;
        return Ok(Applied {
            created: false,
            dry_run: options.dry_run,
            changes,
            files: outcome.files,
            warnings: outcome.warnings,
        });
    }
    create_from_spec(dir, spec, base, options)
}

fn create_from_spec(dir: &Path, spec: &ProjectSpec, base: &Path, options: ApplyOptions) -> OpResult<Applied> {
    let existed = dir.exists();
    if existed {
        let mut entries = fs::read_dir(dir)
            .map_err(|e| OpError::Invalid(format!("Couldn't read {}: {e}", dir.display())))?;
        if entries.next().is_some() {
            return Err(OpError::Invalid(format!(
                "{} isn't empty and has no {PROJECT_FILE}; apply a spec to an existing project or an empty folder.",
                dir.display()
            )));
        }
    }
    let info = spec.project.as_ref().filter(|p| !p.name.trim().is_empty()).ok_or_else(|| {
        OpError::Invalid("A new project needs project.name in the spec.".into())
    })?;

    // Build and check the whole project in memory first.
    let mut raw = RawProject::empty(dir);
    let mut changes = converge(&mut raw, spec, base, options.prune, &Report::default())?;
    changes.retain(|c| c.kind != Kind::Project);
    changes.insert(0, Change { action: Action::Add, kind: Kind::Project, id: info.name.trim().to_string() });
    let report = validate::validate(&raw);
    if !report.errors.is_empty() {
        return Err(OpError::Rejected(report.errors));
    }
    let mut files = raw.touched_files();
    // create_project writes these even when the spec leaves them empty.
    for name in [PROJECT_FILE, TEXT_SNIPPETS_FILE, VIDEO_SNIPPETS_FILE] {
        files.push(name.to_string());
    }
    files.sort();
    files.dedup();
    if options.dry_run {
        return Ok(Applied { created: true, dry_run: true, changes, files, warnings: report.warnings });
    }

    let result = store::create_project(dir, info.name.trim(), info.description.trim())
        .map_err(OpError::from)
        .and_then(|_| {
            ops::mutate_with(dir, true, |raw, _| {
                converge(raw, spec, base, options.prune, &Report::default()).map(|_| ())
            })
        });
    match result {
        Ok(outcome) => {
            Ok(Applied { created: true, dry_run: false, changes, files, warnings: outcome.warnings })
        }
        Err(error) => {
            if existed {
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
                    }
                }
            } else {
                let _ = fs::remove_dir_all(dir);
            }
            Err(error)
        }
    }
}

/// Checks the spec on its own: unique IDs, safe asset paths, readable sources.
fn check_spec_shape(spec: &ProjectSpec, base: &Path) -> OpResult<()> {
    fn unique<'a>(what: &str, ids: impl Iterator<Item = &'a str>) -> OpResult<()> {
        let mut seen = HashSet::new();
        for id in ids {
            if id.trim().is_empty() {
                return Err(OpError::Invalid(format!("Every {what} in the spec needs an id.")));
            }
            if !seen.insert(id.to_lowercase()) {
                return Err(OpError::Invalid(format!("The spec lists {what} \"{id}\" more than once.")));
            }
        }
        Ok(())
    }
    if let Some(variables) = &spec.variables {
        unique("variable", variables.iter().map(|v| v.name.as_str()))?;
    }
    if let Some(items) = &spec.text_snippets {
        unique("text snippet", items.iter().map(|s| s.id.as_str()))?;
    }
    if let Some(items) = &spec.video_snippets {
        unique("video snippet", items.iter().map(|s| s.id.as_str()))?;
    }
    if let Some(items) = &spec.automations {
        unique("automation", items.iter().map(|s| s.id.as_str()))?;
    }
    if let Some(items) = &spec.images {
        unique("image", items.iter().map(|i| i.key.as_str()))?;
        for image in items {
            if !rules::is_image_key(&image.key) {
                return Err(OpError::Invalid(format!(
                    "Invalid image key \"{}\": use a plain file name ending in .png, .jpg, .gif or .webp.",
                    image.key
                )));
            }
            check_image_source(&image.key, &source_path(base, &image.source))?;
        }
    }
    if let Some(items) = &spec.videos {
        unique("video", items.iter().map(|v| v.file.as_str()))?;
        for video in items {
            video_name(&video.file)?;
            let source = source_path(base, &video.source);
            if !source.is_file() {
                return Err(OpError::Invalid(format!(
                    "Video source {} for {} doesn't exist.",
                    source.display(),
                    video.file
                )));
            }
        }
    }
    Ok(())
}

fn check_image_source(key: &str, source: &Path) -> OpResult<()> {
    let invalid = |m: String| OpError::Invalid(format!("Image {key}: {m}"));
    let file = fs::File::open(source).map_err(|e| invalid(format!("couldn't open {}: {e}", source.display())))?;
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| invalid(format!("couldn't read {}: {e}", source.display())))?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(invalid(images::too_large()));
    }
    let (format, _) = images::detect_format(&bytes).map_err(invalid)?;
    if images::format_of_key(key) != Some(format) {
        return Err(invalid("the key's extension doesn't match the image's format.".into()));
    }
    images::validate_image(&bytes, format).map_err(invalid)?;
    Ok(())
}

/// `videos/<name>` → `<name>`, rejecting anything that would land elsewhere.
fn video_name(file: &str) -> OpResult<&str> {
    let name = file.strip_prefix(&format!("{VIDEOS_DIR}/")).unwrap_or("");
    let ok = !name.is_empty()
        && !name.contains(['/', '\\', ':'])
        && name != "."
        && name != ".."
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !rules::is_reserved_windows_name(name.split('.').next().unwrap_or(""));
    if ok {
        Ok(name)
    } else {
        Err(OpError::Invalid(format!("Invalid video file \"{file}\": use videos/<file name>.")))
    }
}

fn source_path(base: &Path, source: &str) -> PathBuf {
    base.join(source)
}

/// Field names a model owns; anything else on an entity is kept as is.
fn known_keys<T: JsonSchema>() -> HashSet<String> {
    serde_json::to_value(schemars::schema_for!(T))
        .ok()
        .and_then(|schema| schema.get("properties")?.as_object().map(|p| p.keys().cloned().collect()))
        .unwrap_or_default()
}

/// The spec's entity laid over the existing one, keeping unknown fields.
fn merged<T: Serialize>(existing: Option<&Value>, item: &T, known: &HashSet<String>) -> Value {
    let Value::Object(fields) = serde_json::to_value(item).expect("serializable model") else {
        unreachable!("models serialize to objects")
    };
    let mut out: Map<String, Value> = existing
        .and_then(Value::as_object)
        .map(|old| old.iter().filter(|(k, _)| !known.contains(*k)).map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    out.extend(fields);
    Value::Object(out)
}

fn same_as<T: DeserializeOwned + PartialEq>(existing: &Value, item: &T) -> bool {
    serde_json::from_value::<T>(existing.clone()).is_ok_and(|old| &old == item)
}

/// Applies the spec to `raw` in memory and returns what changed. Fails if a
/// spec ID collides with an existing one by case only, or if the result has
/// an error that is new or sits on an entity the spec changed.
fn converge(raw: &mut RawProject, spec: &ProjectSpec, base: &Path, prune: bool, before: &Report) -> OpResult<Vec<Change>> {
    let mut changes = Vec::new();
    // (file, entity) pairs whose errors block the apply; "*" means any entity.
    let mut touched: HashSet<(String, String)> = HashSet::new();

    if let Some(info) = &spec.project {
        let current = raw.project.as_ref().ok().and_then(|p| serde_json::from_value::<Project>(p.clone()).ok());
        let name = info.name.trim();
        let description = info.description.trim();
        if current.as_ref().is_none_or(|p| p.name != name || p.description != description) {
            ops::set_project(raw, Some(name), Some(description))?;
            changes.push(Change { action: Action::Update, kind: Kind::Project, id: name.to_string() });
            touched.insert((PROJECT_FILE.into(), "*".into()));
        }
    }

    if spec.variables.is_some() || prune {
        let wanted = spec.variables.clone().unwrap_or_default();
        let current: Vec<ProjectVariable> = raw
            .project
            .as_ref()
            .ok()
            .and_then(|p| p.get("variables").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        if current != wanted {
            let old: HashMap<&str, &ProjectVariable> = current.iter().map(|v| (v.name.as_str(), v)).collect();
            let new: HashSet<&str> = wanted.iter().map(|v| v.name.as_str()).collect();
            for variable in &wanted {
                match old.get(variable.name.as_str()) {
                    None => changes.push(Change { action: Action::Add, kind: Kind::Variable, id: variable.name.clone() }),
                    Some(existing) if *existing != variable => {
                        changes.push(Change { action: Action::Update, kind: Kind::Variable, id: variable.name.clone() })
                    }
                    Some(_) => {}
                }
            }
            for variable in &current {
                if !new.contains(variable.name.as_str()) {
                    changes.push(Change { action: Action::Remove, kind: Kind::Variable, id: variable.name.clone() });
                }
            }
            let fields = raw.project_fields().map_err(OpError::Broken)?;
            if wanted.is_empty() {
                fields.remove("variables");
            } else {
                fields.insert("variables".into(), serde_json::to_value(&wanted).expect("variables"));
            }
            touched.insert((PROJECT_FILE.into(), "*".into()));
        }
    }

    if spec.text_snippets.is_some() || prune {
        let items = spec.text_snippets.clone().unwrap_or_default();
        let list = raw.text_snippets.as_ref().ok().and_then(Value::as_array).cloned();
        if let Some(next) = converge_list(list.as_deref(), &items, |s| &s.id, prune, Kind::TextSnippet, TEXT_SNIPPETS_FILE, &mut changes, &mut touched)? {
            *raw.text_snippets_mut().map_err(OpError::Broken)? = next;
        }
    }

    if spec.video_snippets.is_some() || prune {
        let items = spec.video_snippets.clone().unwrap_or_default();
        let list = raw.video_snippets.as_ref().ok().and_then(Value::as_array).cloned();
        if let Some(next) = converge_list(list.as_deref(), &items, |s| &s.id, prune, Kind::VideoSnippet, VIDEO_SNIPPETS_FILE, &mut changes, &mut touched)? {
            *raw.video_snippets_mut().map_err(OpError::Broken)? = next;
        }
    }

    if spec.automations.is_some() || prune {
        let items = spec.automations.clone().unwrap_or_default();
        let known = known_keys::<Script>();
        for script in &items {
            let id = script.id.as_str();
            let existing = raw.automation(id).cloned();
            match existing {
                Some(Ok(value)) if same_as(&value, script) => continue,
                Some(found) => {
                    let value = merged(found.as_ref().ok(), script, &known);
                    raw.insert_automation(id, value);
                    changes.push(Change { action: Action::Update, kind: Kind::Automation, id: id.into() });
                }
                None => {
                    rules::check_new_id(id).map_err(OpError::Invalid)?;
                    if let Some(other) = raw.automation_case_clash(id) {
                        return Err(OpError::Invalid(format!(
                            "Automation \"{id}\" differs from existing automation \"{other}\" only by case."
                        )));
                    }
                    raw.insert_automation(id, merged(None, script, &known));
                    changes.push(Change { action: Action::Add, kind: Kind::Automation, id: id.into() });
                }
            }
            touched.insert((automation_file(id), "*".into()));
        }
        if prune {
            let keep: HashSet<&str> = items.iter().map(|s| s.id.as_str()).collect();
            let stems: Vec<String> = raw.automations.iter().map(|(s, _)| s.clone()).filter(|s| !keep.contains(s.as_str())).collect();
            for stem in stems {
                raw.remove_automation(&stem);
                changes.push(Change { action: Action::Remove, kind: Kind::Automation, id: stem });
            }
        }
    }

    if spec.images.is_some() || prune {
        let items = spec.images.clone().unwrap_or_default();
        let wanted: Vec<(String, PathBuf)> = items
            .iter()
            .map(|i| (format!("{IMAGES_DIR}/{}", i.key), source_path(base, &i.source)))
            .collect();
        let present = files_in(&raw.dir.join(IMAGES_DIR), IMAGES_DIR, rules::is_image_key);
        converge_assets(raw, &wanted, &present, prune, Kind::Image, &mut changes)?;
    }

    if spec.videos.is_some() || prune {
        let items = spec.videos.clone().unwrap_or_default();
        let wanted: Vec<(String, PathBuf)> = items
            .iter()
            .map(|v| (v.file.clone(), source_path(base, &v.source)))
            .collect();
        let present = files_in(&raw.dir.join(VIDEOS_DIR), VIDEOS_DIR, |_| true);
        converge_assets(raw, &wanted, &present, prune, Kind::Video, &mut changes)?;
    }

    let after = validate::validate(raw);
    let mut blocking = after.new_errors(before);
    for issue in &after.errors {
        let entity = issue.key.split('|').nth(2).unwrap_or("");
        let hit = touched.contains(&(issue.file.clone(), entity.to_string()))
            || touched.contains(&(issue.file.clone(), "*".to_string()));
        if hit && !blocking.contains(issue) {
            blocking.push(issue.clone());
        }
    }
    if !blocking.is_empty() {
        return Err(OpError::Rejected(blocking));
    }
    Ok(changes)
}

/// Returns the new array when it differs from `existing`. Existing entries
/// keep their position; new ones are appended in spec order.
#[allow(clippy::too_many_arguments)]
fn converge_list<T: Serialize + DeserializeOwned + PartialEq + JsonSchema>(
    existing: Option<&[Value]>,
    items: &[T],
    id_of: fn(&T) -> &String,
    prune: bool,
    kind: Kind,
    file: &str,
    changes: &mut Vec<Change>,
    touched: &mut HashSet<(String, String)>,
) -> OpResult<Option<Vec<Value>>> {
    let known = known_keys::<T>();
    let existing = existing.unwrap_or(&[]);
    let by_id: HashMap<&str, &T> = items.iter().map(|item| (id_of(item).as_str(), item)).collect();
    let existing_ids: Vec<Option<&str>> = existing.iter().map(|v| v.get("id").and_then(Value::as_str)).collect();
    let mut changed = false;
    let mut next = Vec::with_capacity(existing.len() + items.len());
    let mut matched: BTreeSet<&str> = BTreeSet::new();
    for (value, id) in existing.iter().zip(&existing_ids) {
        match id.and_then(|id| by_id.get(id).map(|item| (id, *item))) {
            Some((id, item)) => {
                matched.insert(id);
                if same_as(value, item) {
                    next.push(value.clone());
                } else {
                    next.push(merged(Some(value), item, &known));
                    changed = true;
                    changes.push(Change { action: Action::Update, kind, id: id.into() });
                    touched.insert((file.into(), id.into()));
                }
            }
            None if prune => {
                changed = true;
                changes.push(Change { action: Action::Remove, kind, id: id.unwrap_or("").into() });
            }
            None => next.push(value.clone()),
        }
    }
    for item in items {
        let id = id_of(item).as_str();
        if matched.contains(id) {
            continue;
        }
        if let Some(other) = existing_ids.iter().flatten().find(|other| other.eq_ignore_ascii_case(id)) {
            return Err(OpError::Invalid(format!(
                "\"{id}\" differs from existing ID \"{other}\" only by case; use the existing ID."
            )));
        }
        rules::check_new_id(id).map_err(OpError::Invalid)?;
        next.push(merged(None, item, &known));
        changed = true;
        changes.push(Change { action: Action::Add, kind, id: id.into() });
        touched.insert((file.into(), id.into()));
    }
    Ok(changed.then_some(next))
}

/// Files directly in `dir` (not following a symlinked folder), as
/// `<prefix>/<name>`.
fn files_in(dir: &Path, prefix: &str, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let is_real_dir = fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir());
    if !is_real_dir {
        return Vec::new();
    }
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| keep(name))
                .map(|name| format!("{prefix}/{name}"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn converge_assets(
    raw: &mut RawProject,
    wanted: &[(String, PathBuf)],
    present: &[String],
    prune: bool,
    kind: Kind,
    changes: &mut Vec<Change>,
) -> OpResult<()> {
    let id = |relative: &str| relative.split_once('/').map_or(relative, |(_, name)| name).to_string();
    for (relative, source) in wanted {
        let target = raw.dir.join(relative);
        if target.is_file() {
            if same_contents(source, &target)
                .map_err(|e| OpError::Invalid(format!("Couldn't compare {}: {e}", source.display())))?
            {
                continue;
            }
            changes.push(Change { action: Action::Update, kind, id: id(relative) });
        } else {
            changes.push(Change { action: Action::Add, kind, id: id(relative) });
        }
        raw.put_asset(relative, source.clone());
    }
    if prune {
        let keep: HashSet<&str> = wanted.iter().map(|(r, _)| r.as_str()).collect();
        for relative in present.iter().filter(|r| !keep.contains(r.as_str())) {
            raw.remove_asset(relative);
            changes.push(Change { action: Action::Remove, kind, id: id(relative) });
        }
    }
    Ok(())
}

/// Byte-for-byte comparison, reading both files in chunks.
fn same_contents(a: &Path, b: &Path) -> std::io::Result<bool> {
    if fs::metadata(a)?.len() != fs::metadata(b)?.len() {
        return Ok(false);
    }
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut left, mut right) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(true);
        }
        b.read_exact(&mut right[..read])?;
        if left[..read] != right[..read] {
            return Ok(false);
        }
    }
}

/// The project in `dir` as a spec. Asset sources point at the project's own
/// files, relative to `spec_dir` (the folder the spec will be saved in) when
/// given, otherwise absolute.
pub fn export(dir: &Path, spec_dir: Option<&Path>) -> Result<ProjectSpec, String> {
    let data = store::load_project_data(dir)?;
    let mut automations = store::load_automations(dir)?;
    automations.sort_by(|a, b| a.id.cmp(&b.id));
    let mut image_list = images::list_images(dir)?;
    image_list.sort_by(|a, b| a.key.cmp(&b.key));
    let images = image_list
        .into_iter()
        .map(|image| ImageAsset {
            source: source_for(&dir.join(IMAGES_DIR).join(&image.key), spec_dir),
            key: image.key,
        })
        .collect();
    let mut seen = BTreeSet::new();
    let videos = data
        .video_snippets
        .iter()
        .map(|s| s.video_file.clone())
        .filter(|file| !file.is_empty() && video_name(file).is_ok() && dir.join(file).is_file())
        .filter(|file| seen.insert(file.clone()))
        .map(|file| VideoAsset { source: source_for(&dir.join(&file), spec_dir), file })
        .collect();
    Ok(ProjectSpec {
        schema: None,
        spec_version: SPEC_VERSION,
        project: Some(ProjectInfo { name: data.project.name, description: data.project.description }),
        variables: Some(data.project.variables),
        text_snippets: Some(data.text_snippets),
        video_snippets: Some(data.video_snippets),
        automations: Some(automations),
        images: Some(images),
        videos: Some(videos),
    })
}

/// `path` relative to `base` with forward slashes, or absolute when there's
/// no base or the two don't share a root (another drive).
fn source_for(path: &Path, base: Option<&Path>) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let Some(base) = base else {
        return absolute.to_string_lossy().into_owned();
    };
    let base = std::path::absolute(base).unwrap_or_else(|_| base.to_path_buf());
    let from: Vec<Component> = base.components().filter(|c| *c != Component::CurDir).collect();
    let to: Vec<Component> = absolute.components().filter(|c| *c != Component::CurDir).collect();
    let same = |a: &Component, b: &Component| a.as_os_str().to_string_lossy().eq_ignore_ascii_case(&b.as_os_str().to_string_lossy());
    if from.first().zip(to.first()).is_none_or(|(a, b)| !same(a, b)) {
        return absolute.to_string_lossy().into_owned();
    }
    let common = from.iter().zip(&to).take_while(|(a, b)| same(a, b)).count();
    let mut parts: Vec<String> = vec!["..".into(); from.len() - common];
    parts.extend(to[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    fn png(shade: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, 0, 0, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    /// A spec folder with assets and a full spec, as an agent would write it.
    fn spec_dir() -> (TempDir, ProjectSpec) {
        let tmp = TempDir::new().unwrap();
        fs::create_dir(tmp.path().join("assets")).unwrap();
        fs::write(tmp.path().join("assets/logo.png"), png(10)).unwrap();
        fs::write(tmp.path().join("assets/intro.mp4"), b"not really a video").unwrap();
        let spec = parse_spec(
            &json!({
                "specVersion": 1,
                "project": {"name": "Demo", "description": "A demo"},
                "variables": [{"name": "site", "value": "https://example.com"}],
                "textSnippets": [{
                    "id": "hello", "title": "Hello", "description": "",
                    "text": "Visit {{var:site}} {{image:logo.png}}", "hotkey": "CmdOrControl+Shift+1",
                    "delivery": "fast-type"
                }],
                "videoSnippets": [{
                    "id": "intro", "title": "Intro", "description": "", "videoFile": "videos/intro.mp4",
                    "startTime": 0.0, "endTime": 0.0, "hotkey": "", "speed": 1.0
                }],
                "automations": [{
                    "id": "setup", "title": "Setup", "description": "",
                    "contributionGroups": [{"id": "step-1", "title": "Open", "contributions": [
                        {"kind": "openSite", "id": "open-site", "url": "{{var:site}}"}
                    ]}]
                }],
                "images": [{"key": "logo.png", "source": "assets/logo.png"}],
                "videos": [{"file": "videos/intro.mp4", "source": "assets/intro.mp4"}]
            })
            .to_string(),
        )
        .unwrap();
        (tmp, spec)
    }

    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                    out.push((name, fs::read(&path).unwrap()));
                }
            }
        }
        if dir.exists() {
            walk(dir, dir, &mut out);
        }
        out.sort();
        out
    }

    fn apply_now(dir: &Path, spec: &ProjectSpec, base: &Path) -> Applied {
        apply(dir, spec, base, ApplyOptions::default()).unwrap()
    }

    #[test]
    fn a_spec_creates_a_project_and_reapplying_it_changes_nothing() {
        let (src, spec) = spec_dir();
        let dir = src.path().join("project");
        let first = apply_now(&dir, &spec, src.path());
        assert!(first.created);
        assert!(first.changes.contains(&Change { action: Action::Add, kind: Kind::TextSnippet, id: "hello".into() }));
        assert!(first.files.contains(&"images/logo.png".to_string()));
        assert_eq!(fs::read(dir.join("images/logo.png")).unwrap(), png(10));
        let data = store::load_project_data(&dir).unwrap();
        assert_eq!(data.project.name, "Demo");
        assert_eq!(data.text_snippets[0].text, "Visit {{var:site}} {{image:logo.png}}");
        assert_eq!(store::load_automations(&dir).unwrap()[0].id, "setup");
        assert!(validate::validate(&RawProject::load(&dir).unwrap()).is_valid());

        let before = snapshot(&dir);
        let again = apply_now(&dir, &spec, src.path());
        assert!(!again.created);
        assert!(again.changes.is_empty(), "{:?}", again.changes);
        assert!(again.files.is_empty(), "{:?}", again.files);
        assert_eq!(snapshot(&dir), before);
    }

    #[test]
    fn a_dry_run_writes_nothing() {
        let (src, mut spec) = spec_dir();
        let dir = src.path().join("project");
        let plan = apply(&dir, &spec, src.path(), ApplyOptions { dry_run: true, prune: false }).unwrap();
        assert!(plan.created && plan.dry_run && !plan.changes.is_empty());
        assert!(!dir.exists());

        apply_now(&dir, &spec, src.path());
        let before = snapshot(&dir);
        spec.text_snippets.as_mut().unwrap()[0].title = "Changed".into();
        let plan = apply(&dir, &spec, src.path(), ApplyOptions { dry_run: true, prune: false }).unwrap();
        assert_eq!(plan.changes, vec![Change { action: Action::Update, kind: Kind::TextSnippet, id: "hello".into() }]);
        assert_eq!(plan.files, vec![TEXT_SNIPPETS_FILE.to_string()]);
        assert_eq!(snapshot(&dir), before);
    }

    #[test]
    fn an_invalid_spec_changes_nothing() {
        let (src, mut spec) = spec_dir();
        let dir = src.path().join("project");
        spec.text_snippets.as_mut().unwrap()[0].text = "{{var:missing}}".into();
        assert!(matches!(apply(&dir, &spec, src.path(), ApplyOptions::default()), Err(OpError::Rejected(_))));
        assert!(!dir.exists(), "a rejected spec must not create the folder");

        let (src, good) = spec_dir();
        let dir = src.path().join("project");
        apply_now(&dir, &good, src.path());
        let before = snapshot(&dir);
        assert!(matches!(apply(&dir, &spec, src.path(), ApplyOptions::default()), Err(OpError::Rejected(_))));
        let mut duplicate = good.clone();
        let copy = duplicate.text_snippets.as_ref().unwrap()[0].clone();
        duplicate.text_snippets.as_mut().unwrap().push(TextSnippet { id: "HELLO".into(), ..copy });
        assert!(matches!(apply(&dir, &duplicate, src.path(), ApplyOptions::default()), Err(OpError::Invalid(_))));
        let mut bad_image = good.clone();
        bad_image.images = Some(vec![ImageAsset { key: "logo.jpg".into(), source: "assets/logo.png".into() }]);
        assert!(matches!(apply(&dir, &bad_image, src.path(), ApplyOptions::default()), Err(OpError::Invalid(_))));
        assert_eq!(snapshot(&dir), before);
    }

    #[test]
    fn a_folder_with_other_files_is_not_turned_into_a_project() {
        let (src, spec) = spec_dir();
        let dir = src.path().join("busy");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        assert!(matches!(apply(&dir, &spec, src.path(), ApplyOptions::default()), Err(OpError::Invalid(_))));
        assert_eq!(snapshot(&dir).len(), 1);
    }

    #[test]
    fn prune_removes_what_the_spec_leaves_out_and_merge_keeps_it() {
        let (src, spec) = spec_dir();
        let dir = src.path().join("project");
        apply_now(&dir, &spec, src.path());
        crate::ops::mutate(&dir, |raw| {
            crate::ops::add_automation(raw, Some("extra"), "Extra", "", None)?;
            Ok(())
        })
        .unwrap();
        let partial = ProjectSpec { spec_version: 1, ..ProjectSpec::default() };
        assert!(apply_now(&dir, &partial, src.path()).changes.is_empty());
        assert!(dir.join("automations/extra.json").is_file());

        let mut keep = spec.clone();
        keep.text_snippets = Some(Vec::new());
        keep.images = Some(Vec::new());
        let pruned = apply(&dir, &keep, src.path(), ApplyOptions { prune: true, dry_run: false }).unwrap();
        assert!(pruned.changes.contains(&Change { action: Action::Remove, kind: Kind::Automation, id: "extra".into() }));
        assert!(pruned.changes.contains(&Change { action: Action::Remove, kind: Kind::TextSnippet, id: "hello".into() }));
        assert!(pruned.changes.contains(&Change { action: Action::Remove, kind: Kind::Image, id: "logo.png".into() }));
        assert!(!dir.join("automations/extra.json").exists());
        assert!(!dir.join("images/logo.png").exists());
        assert!(store::load_project_data(&dir).unwrap().text_snippets.is_empty());
    }

    #[test]
    fn updates_keep_fields_this_build_does_not_know() {
        let (src, mut spec) = spec_dir();
        let dir = src.path().join("project");
        apply_now(&dir, &spec, src.path());
        let mut list: Value = serde_json::from_str(&fs::read_to_string(dir.join(TEXT_SNIPPETS_FILE)).unwrap()).unwrap();
        list[0]["futureField"] = json!({"a": 1});
        fs::write(dir.join(TEXT_SNIPPETS_FILE), list.to_string()).unwrap();
        spec.text_snippets.as_mut().unwrap()[0].title = "Renamed".into();
        apply_now(&dir, &spec, src.path());
        let saved: Value = serde_json::from_str(&fs::read_to_string(dir.join(TEXT_SNIPPETS_FILE)).unwrap()).unwrap();
        assert_eq!(saved[0]["title"], "Renamed");
        assert_eq!(saved[0]["futureField"], json!({"a": 1}));
    }

    #[test]
    fn export_then_apply_reproduces_the_project() {
        let (src, spec) = spec_dir();
        let dir = src.path().join("project");
        apply_now(&dir, &spec, src.path());

        let out = src.path().join("out");
        fs::create_dir(&out).unwrap();
        let exported = export(&dir, Some(&out)).unwrap();
        assert_eq!(exported.images.as_ref().unwrap()[0].source, "../project/images/logo.png");
        let text = serde_json::to_string_pretty(&exported).unwrap();
        fs::write(out.join("demo.snipsy.json"), &text).unwrap();
        let (loaded, base) = load_spec(&out.join("demo.snipsy.json")).unwrap();
        assert_eq!(loaded, exported);

        let copy = src.path().join("copy");
        apply_now(&copy, &loaded, &base);
        assert_eq!(store::load_project_data(&copy).unwrap(), store::load_project_data(&dir).unwrap());
        assert_eq!(store::load_automations(&copy).unwrap(), store::load_automations(&dir).unwrap());
        assert_eq!(snapshot(&copy), snapshot(&dir));
        assert!(apply_now(&dir, &loaded, &base).changes.is_empty(), "export matches the project it came from");
        assert!(Path::new(&export(&dir, None).unwrap().images.unwrap()[0].source).is_absolute());
    }

    #[test]
    fn unknown_spec_fields_and_versions_are_rejected() {
        assert!(parse_spec(r#"{"specVersion":1,"snippets":[]}"#).is_err());
        assert!(parse_spec(r#"{"specVersion":2}"#).is_err());
        assert!(video_name("videos/../x.mp4").is_err());
        assert!(video_name("other/x.mp4").is_err());
        assert_eq!(video_name("videos/x.mp4").unwrap(), "x.mp4");
    }
}
