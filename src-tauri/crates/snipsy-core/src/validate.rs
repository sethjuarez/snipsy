//! One validator for the whole project, used by the CLI (and available to the
//! app). Errors are things the app would reject or fail on at run time;
//! warnings are legal but probably not what the author meant.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::models::{
    AutomationContribution, DeliveryMethod, Project, ProjectVariable, Script, TextSnippet,
    VideoSnippet, TOKEN_GRAMMAR,
};
use crate::rules;
use crate::snippet_text::{self, Segment};
use crate::store::{automation_file, RawFile, RawProject, PROJECT_FILE, TEXT_SNIPPETS_FILE, VIDEO_SNIPPETS_FILE};

pub const MAX_TYPO_CHANCE: u32 = 20;
pub const MAX_TYPE_VARIATION: u32 = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    /// Rule that fired, e.g. `undefined-variable`.
    pub code: String,
    /// Stable identity: rule, file, entity ID and field. Survives edits to
    /// other entities, so a mutation can tell which errors it introduced.
    pub key: String,
    /// File relative to the project folder.
    pub file: String,
    /// Where in the file, for people.
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
}

impl Report {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    /// Errors in `self` that `before` didn't have.
    pub fn new_errors(&self, before: &Report) -> Vec<Issue> {
        let old: HashSet<&str> = before.errors.iter().map(|i| i.key.as_str()).collect();
        self.errors
            .iter()
            .filter(|issue| !old.contains(issue.key.as_str()))
            .cloned()
            .collect()
    }
}

struct Ctx<'a> {
    dir: &'a Path,
    raw: &'a RawProject,
    report: Report,
    variables: Vec<ProjectVariable>,
    images: Option<HashSet<String>>,
}

impl Ctx<'_> {
    fn push(&mut self, error: bool, code: &str, file: &str, entity: &str, field: &str, path: String, message: String) {
        let issue = Issue {
            code: code.into(),
            key: format!("{code}|{file}|{entity}|{field}"),
            file: file.into(),
            path,
            message,
        };
        if error {
            self.report.errors.push(issue);
        } else {
            self.report.warnings.push(issue);
        }
    }

    fn error(&mut self, code: &str, file: &str, entity: &str, field: &str, path: String, message: String) {
        self.push(true, code, file, entity, field, path, message);
    }

    fn warn(&mut self, code: &str, file: &str, entity: &str, field: &str, path: String, message: String) {
        self.push(false, code, file, entity, field, path, message);
    }

    fn has_image(&mut self, key: &str) -> bool {
        if let Some(change) = self.raw.asset_change(&format!("images/{key}")) {
            return matches!(change, crate::store::AssetChange::Write(_));
        }
        let dir = self.dir.join("images");
        self.images
            .get_or_insert_with(|| {
                std::fs::read_dir(dir)
                    .map(|entries| {
                        entries
                            .filter_map(|e| e.ok())
                            .filter(|e| e.path().is_file())
                            .filter_map(|e| e.file_name().into_string().ok())
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .contains(key)
    }

    fn has_variable(&self, name: &str) -> bool {
        self.variables.iter().any(|v| v.name == name)
    }
}

/// Fills value tokens so a field can be checked as it would run. Date, time
/// and random tokens become placeholder digits. `None` if a variable is
/// missing (reported separately).
fn resolve_field(segments: &[Segment], variables: &[ProjectVariable]) -> Option<String> {
    let mut out = String::new();
    for segment in segments {
        match segment {
            Segment::Text(text) => out.push_str(text),
            Segment::Var(name) => out.push_str(&variables.iter().find(|v| &v.name == name)?.value),
            Segment::Date(_) | Segment::Time | Segment::Random(_) => out.push('0'),
            Segment::Image(_) | Segment::Cursor | Segment::Clipboard => {}
        }
    }
    Some(out)
}

fn entity_id(value: &Value, index: usize) -> String {
    value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("#{index}"))
}

/// Parses each element of a JSON array file into `T`, reporting the ones
/// that don't fit.
fn typed_items<T: serde::de::DeserializeOwned>(
    ctx: &mut Ctx,
    file: &RawFile,
    name: &str,
) -> Vec<T> {
    let value = match file {
        Ok(value) => value,
        Err(error) => {
            ctx.error("unreadable-file", name, "", "", name.into(), error.clone());
            return Vec::new();
        }
    };
    let Some(items) = value.as_array() else {
        ctx.error("invalid-file", name, "", "", name.into(), format!("{name} must contain a JSON array."));
        return Vec::new();
    };
    let mut typed = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match serde_json::from_value::<T>(item.clone()) {
            Ok(parsed) => typed.push(parsed),
            Err(error) => {
                let id = entity_id(item, index);
                ctx.error(
                    "invalid-entry",
                    name,
                    &id,
                    "",
                    format!("{name}[{id}]"),
                    format!("Entry {} doesn't match the Snipsy format: {error}", index + 1),
                );
            }
        }
    }
    typed
}

pub fn validate(raw: &RawProject) -> Report {
    let mut ctx = Ctx {
        dir: &raw.dir,
        raw,
        report: Report::default(),
        variables: Vec::new(),
        images: None,
    };

    check_project(&mut ctx, &raw.project);
    let text: Vec<TextSnippet> = typed_items(&mut ctx, &raw.text_snippets, TEXT_SNIPPETS_FILE);
    let video: Vec<VideoSnippet> = typed_items(&mut ctx, &raw.video_snippets, VIDEO_SNIPPETS_FILE);
    check_text_snippets(&mut ctx, &text);
    check_video_snippets(&mut ctx, &video);
    let automations = check_automations(&mut ctx, raw);
    check_hotkey_duplicates(&mut ctx, &text, &video, &automations);
    ctx.report
}

fn check_project(ctx: &mut Ctx, file: &RawFile) -> Option<Project> {
    let value = match file {
        Ok(value) => value,
        Err(error) => {
            ctx.error("unreadable-file", PROJECT_FILE, "", "", PROJECT_FILE.into(), error.clone());
            return None;
        }
    };
    let project: Project = match serde_json::from_value(value.clone()) {
        Ok(project) => project,
        Err(error) => {
            ctx.error(
                "invalid-file",
                PROJECT_FILE,
                "",
                "",
                PROJECT_FILE.into(),
                format!("{PROJECT_FILE} doesn't match the Snipsy format: {error}"),
            );
            return None;
        }
    };
    for (name, problem) in rules::variable_problems(&project.variables) {
        ctx.error("invalid-variable", PROJECT_FILE, &name, "variables", format!("{PROJECT_FILE} variables"), problem);
    }
    // Duplicates keep the first value, as `{{var:...}}` lookup does.
    let mut seen = HashSet::new();
    ctx.variables = project
        .variables
        .iter()
        .filter(|v| seen.insert(v.name.clone()))
        .cloned()
        .collect();
    if project.token_grammar.is_some_and(|g| g > TOKEN_GRAMMAR) {
        ctx.warn(
            "newer-token-grammar",
            PROJECT_FILE,
            "",
            "tokenGrammar",
            format!("{PROJECT_FILE} tokenGrammar"),
            format!(
                "Saved by a newer Snipsy (token grammar {}); this build understands {TOKEN_GRAMMAR} and may type newer tokens literally.",
                project.token_grammar.unwrap_or_default()
            ),
        );
    }
    Some(project)
}

fn check_ids<'a>(ctx: &mut Ctx, file: &str, ids: impl Iterator<Item = &'a str>, what: &str) {
    let mut seen = HashSet::new();
    for id in ids {
        if id.trim().is_empty() {
            ctx.error("empty-id", file, id, "id", format!("{file}"), format!("A {what} has no ID."));
        } else if !seen.insert(id) {
            ctx.error("duplicate-id", file, id, "id", format!("{file}[{id}]"), format!("{what} ID \"{id}\" is used twice."));
        }
    }
}

fn check_undefined_variables(ctx: &mut Ctx, segments: &[Segment], file: &str, entity: &str, field: &str, path: &str) {
    for segment in segments {
        if let Segment::Var(name) = segment {
            if !ctx.has_variable(name) {
                ctx.error(
                    "undefined-variable",
                    file,
                    entity,
                    &format!("{field}:{name}"),
                    path.into(),
                    format!("{{{{var:{name}}}}} isn't defined. Add it with `snipsy-cli var set {name} <value>`."),
                );
            }
        }
    }
}

fn check_hotkey_shape(ctx: &mut Ctx, file: &str, entity: &str, path: &str, hotkey: &str) {
    if !hotkey.trim().is_empty() {
        if let Err(message) = rules::parse_hotkey(hotkey) {
            ctx.error("invalid-hotkey", file, entity, "hotkey", format!("{path} hotkey"), message);
        }
    }
}

fn check_text_snippets(ctx: &mut Ctx, snippets: &[TextSnippet]) {
    let file = TEXT_SNIPPETS_FILE;
    check_ids(ctx, file, snippets.iter().map(|s| s.id.as_str()), "Text snippet");
    for snippet in snippets {
        let id = snippet.id.as_str();
        let path = format!("{file}[{id}]");
        match snippet_text::parse_snippet(&snippet.text, snippet.raw.unwrap_or(false)) {
            Err(message) => ctx.error("invalid-token", file, id, "text", format!("{path} text"), message),
            Ok(segments) => {
                check_undefined_variables(ctx, &segments, file, id, "text", &format!("{path} text"));
                if let Err(message) = snippet_text::check_image_order(&segments) {
                    ctx.error("image-after-cursor", file, id, "text", format!("{path} text"), message);
                }
                let keys = snippet_text::image_keys(&segments);
                for key in &keys {
                    if !ctx.has_image(key) {
                        ctx.error(
                            "missing-image",
                            file,
                            id,
                            &format!("text:{key}"),
                            format!("{path} text"),
                            format!("Image \"{key}\" isn't in the project's images/ folder."),
                        );
                    }
                }
                if !keys.is_empty() && snippet.delivery == DeliveryMethod::Paste {
                    ctx.error(
                        "paste-with-images",
                        file,
                        id,
                        "delivery",
                        format!("{path} delivery"),
                        "Paste delivery can't include images. Switch this snippet to fast-type.".into(),
                    );
                }
            }
        }
        if snippet.typo_chance.is_some_and(|v| v > MAX_TYPO_CHANCE) {
            ctx.error("out-of-range", file, id, "typoChance", format!("{path} typoChance"), format!("typoChance must be 0-{MAX_TYPO_CHANCE}."));
        }
        if snippet.type_variation.is_some_and(|v| v > MAX_TYPE_VARIATION) {
            ctx.error("out-of-range", file, id, "typeVariation", format!("{path} typeVariation"), format!("typeVariation must be 0-{MAX_TYPE_VARIATION}."));
        }
        check_hotkey_shape(ctx, file, id, &path, &snippet.hotkey);
    }
}

fn check_video_snippets(ctx: &mut Ctx, snippets: &[VideoSnippet]) {
    let file = VIDEO_SNIPPETS_FILE;
    check_ids(ctx, file, snippets.iter().map(|s| s.id.as_str()), "Video snippet");
    for snippet in snippets {
        let id = snippet.id.as_str();
        let path = format!("{file}[{id}]");
        if !snippet.video_file.is_empty() && !ctx.raw.file_exists(&snippet.video_file) {
            ctx.error(
                "missing-video",
                file,
                id,
                "videoFile",
                format!("{path} videoFile"),
                format!("Video file \"{}\" isn't in the project.", snippet.video_file),
            );
        }
        if snippet.speed.is_nan() || snippet.speed <= 0.0 {
            ctx.error("out-of-range", file, id, "speed", format!("{path} speed"), "speed must be greater than 0.".into());
        }
        check_hotkey_shape(ctx, file, id, &path, &snippet.hotkey);
    }
}

fn check_automations(ctx: &mut Ctx, raw: &RawProject) -> Vec<Script> {
    let mut scripts = Vec::new();
    let mut seen_lower: HashMap<String, String> = HashMap::new();
    for (stem, file_value) in &raw.automations {
        let file = automation_file(stem);
        if !rules::is_safe_automation_id(stem) {
            ctx.error(
                "unsafe-id",
                &file,
                stem,
                "id",
                file.clone(),
                format!("Automation file name \"{stem}\" must use 1-128 letters, digits, - and _."),
            );
        }
        if let Some(other) = seen_lower.insert(stem.to_ascii_lowercase(), stem.clone()) {
            ctx.error(
                "case-clash",
                &file,
                stem,
                "id",
                file.clone(),
                format!("Automations \"{other}\" and \"{stem}\" differ only by case; they collide on Windows and macOS."),
            );
        }
        let value = match file_value {
            Ok(value) => value,
            Err(error) => {
                ctx.error("unreadable-file", &file, stem, "", file.clone(), error.clone());
                continue;
            }
        };
        let script: Script = match serde_json::from_value(value.clone()) {
            Ok(script) => script,
            Err(error) => {
                ctx.error("invalid-file", &file, stem, "", file.clone(), format!("{file} doesn't match the Snipsy format: {error}"));
                continue;
            }
        };
        if &script.id != stem {
            ctx.error(
                "id-mismatch",
                &file,
                stem,
                "id",
                format!("{file} id"),
                format!("Automation ID \"{}\" must match its file name \"{stem}\".", script.id),
            );
        }
        check_script(ctx, &file, &script);
        scripts.push(script);
    }
    scripts
}

fn check_script(ctx: &mut Ctx, file: &str, script: &Script) {
    let id = script.id.as_str();
    check_ids(ctx, file, script.contribution_groups.iter().map(|g| g.id.as_str()), "Step");
    check_ids(
        ctx,
        file,
        script
            .contribution_groups
            .iter()
            .flat_map(|g| g.contributions.iter())
            .map(contribution_id),
        "Action",
    );
    if let Some(hotkey) = &script.hotkey {
        check_hotkey_shape(ctx, file, id, file, hotkey);
    }
    for (step_index, group) in script.contribution_groups.iter().enumerate() {
        for (index, action) in group.contributions.iter().enumerate() {
            let action_id = contribution_id(action);
            let place = format!("{file} step {} action {}", step_index + 1, index + 1);
            check_action(ctx, file, action_id, &place, action);
        }
    }
}

pub fn contribution_id(action: &AutomationContribution) -> &str {
    match action {
        AutomationContribution::OpenSite { id, .. }
        | AutomationContribution::LaunchApp { id, .. }
        | AutomationContribution::WaitFor { id, .. } => id,
    }
}

fn check_action(ctx: &mut Ctx, file: &str, action_id: &str, place: &str, action: &AutomationContribution) {
    let mut copy = action.clone();
    let mut resolved: HashMap<String, Option<String>> = HashMap::new();
    let mut broken = false;
    for (field, text) in copy.text_fields_mut() {
        let path = format!("{place} {field}");
        match snippet_text::parse_field(text) {
            Err(message) => {
                broken = true;
                ctx.error("invalid-token", file, action_id, &field, path, message);
            }
            Ok(segments) => {
                check_undefined_variables(ctx, &segments, file, action_id, &field, &path);
                let value = resolve_field(&segments, &ctx.variables);
                broken |= value.is_none();
                resolved.insert(field, value);
            }
        }
    }
    if broken {
        return;
    }
    let get = |field: &str| resolved.get(field).cloned().flatten();
    match action {
        AutomationContribution::OpenSite { .. } => {
            if let Err(message) = rules::validate_site_url(&get("URL").unwrap_or_default()) {
                ctx.error("invalid-url", file, action_id, "url", format!("{place} url"), message);
            }
        }
        AutomationContribution::LaunchApp { args, .. } => {
            let path = get("path").unwrap_or_default();
            if let Err(message) = rules::check_launch_fields(&path, args) {
                ctx.error("invalid-launch", file, action_id, "path", format!("{place} path"), message);
            } else {
                warn_if_missing(ctx, file, action_id, place, "path", &path, false);
            }
            if let Some(dir) = get("working folder").filter(|d| !d.trim().is_empty()) {
                warn_if_missing(ctx, file, action_id, place, "workingDir", &dir, true);
            }
        }
        AutomationContribution::WaitFor {
            target, port, timeout_ms, ..
        } => {
            if let Err(message) =
                rules::check_wait_target(*target, get("URL").as_deref(), get("host").as_deref(), *port)
            {
                ctx.error("invalid-wait", file, action_id, "target", format!("{place} target"), message);
            }
            if let Some(ms) = timeout_ms {
                if rules::wait_timeout_ms(Some(*ms)) != *ms {
                    ctx.warn(
                        "timeout-clamped",
                        file,
                        action_id,
                        "timeoutMs",
                        format!("{place} timeoutMs"),
                        format!(
                            "timeoutMs {ms} is outside {}-{} and will be clamped to {}.",
                            rules::MIN_WAIT_TIMEOUT_MS,
                            rules::MAX_WAIT_TIMEOUT_MS,
                            rules::wait_timeout_ms(Some(*ms))
                        ),
                    );
                }
            }
        }
    }
}

/// Launch paths can be bare program names found on PATH, so only paths with a
/// folder part are checked, and only as a warning: the demo machine may differ.
fn warn_if_missing(ctx: &mut Ctx, file: &str, action_id: &str, place: &str, field: &str, value: &str, folder: bool) {
    let value = value.trim();
    if !folder && !value.contains(['/', '\\']) {
        return;
    }
    // Never probe network paths (UNC): looking one up reaches the network.
    if value.starts_with("\\\\") || value.starts_with("//") {
        return;
    }
    let path = Path::new(value);
    let path = if path.is_absolute() { path.to_path_buf() } else { ctx.dir.join(path) };
    let exists = if folder { path.is_dir() } else { path.exists() };
    if !exists {
        ctx.warn(
            "not-on-this-machine",
            file,
            action_id,
            field,
            format!("{place} {field}"),
            format!("\"{value}\" isn't on this machine. Fine if the demo machine has it."),
        );
    }
}

fn check_hotkey_duplicates(ctx: &mut Ctx, text: &[TextSnippet], video: &[VideoSnippet], automations: &[Script]) {
    let owners = text
        .iter()
        .map(|s| (TEXT_SNIPPETS_FILE.to_string(), s.id.as_str(), s.title.as_str(), s.hotkey.as_str()))
        .chain(video.iter().map(|s| (VIDEO_SNIPPETS_FILE.to_string(), s.id.as_str(), s.title.as_str(), s.hotkey.as_str())))
        .chain(automations.iter().filter_map(|a| {
            a.hotkey
                .as_deref()
                .map(|h| (automation_file(&a.id), a.id.as_str(), a.title.as_str(), h))
        }));
    let mut seen: Vec<(global_hotkey::hotkey::HotKey, String)> = Vec::new();
    for (file, id, title, hotkey) in owners {
        let Ok(parsed) = rules::parse_hotkey(hotkey) else { continue };
        if let Some((_, first)) = seen.iter().find(|(existing, _)| *existing == parsed) {
            let message = format!("Hotkey {hotkey} is already used by \"{first}\"; in demo mode the first one wins.");
            ctx.warn("duplicate-hotkey", &file, id, "hotkey", format!("{file}[{id}] hotkey"), message);
        } else {
            seen.push((parsed, title.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{create_project, RawProject};
    use serde_json::json;
    use std::fs;
    use tempfile::TempDir;

    fn project_with(text: Value, project: Value, automations: &[(&str, Value)]) -> (TempDir, Report) {
        let tmp = TempDir::new().unwrap();
        create_project(tmp.path(), "x", "").unwrap();
        fs::write(tmp.path().join(TEXT_SNIPPETS_FILE), text.to_string()).unwrap();
        fs::write(tmp.path().join(PROJECT_FILE), project.to_string()).unwrap();
        for (stem, value) in automations {
            fs::write(tmp.path().join(automation_file(stem)), value.to_string()).unwrap();
        }
        let report = validate(&RawProject::load(tmp.path()).unwrap());
        (tmp, report)
    }

    fn snippet(id: &str, text: &str) -> Value {
        json!({"id": id, "title": id, "description": "", "text": text, "hotkey": "", "delivery": "fast-type"})
    }

    fn codes(issues: &[Issue]) -> Vec<&str> {
        issues.iter().map(|i| i.code.as_str()).collect()
    }

    #[test]
    fn new_project_is_valid() {
        let tmp = TempDir::new().unwrap();
        create_project(tmp.path(), "x", "").unwrap();
        assert_eq!(validate(&RawProject::load(tmp.path()).unwrap()), Report::default());
    }

    #[test]
    fn snippet_rules() {
        let mut paste = snippet("p", "{{image:logo.png}}");
        paste["delivery"] = "paste".into();
        let mut typo = snippet("t", "ok");
        typo["typoChance"] = 21.into();
        typo["hotkey"] = "Ctrl+A+B".into();
        let (_tmp, report) = project_with(
            json!([snippet("a", "{{var:who}} {{var:nope}}"), snippet("a", "x"), snippet("b", "{{date:bogus}}"), paste, typo, {"id": "broken"}]),
            json!({"name": "x", "description": "", "variables": [{"name": "who", "value": "Seth"}]}),
            &[],
        );
        let mut found = codes(&report.errors);
        found.sort();
        assert_eq!(
            found,
            ["duplicate-id", "invalid-entry", "invalid-hotkey", "invalid-token", "missing-image", "out-of-range", "paste-with-images", "undefined-variable"]
        );
        assert!(report.errors.iter().any(|i| i.key == "undefined-variable|text-snippets.json|a|text:nope"));
    }

    #[test]
    fn raw_snippets_skip_token_checks() {
        let mut raw = snippet("r", "{{var:nope}} {{date:bogus}}");
        raw["raw"] = true.into();
        let (_tmp, report) = project_with(json!([raw]), json!({"name": "x", "description": ""}), &[]);
        assert!(report.is_valid(), "{report:?}");
    }

    #[test]
    fn images_after_the_cursor_are_an_error() {
        let (_tmp, report) = project_with(
            json!([snippet("late", "{{cursor}}{{image:logo.png}}"), snippet("ok", "{{image:logo.png}}x{{cursor}}")]),
            json!({"name": "x", "description": ""}),
            &[],
        );
        let late: Vec<_> = report.errors.iter().filter(|i| i.code == "image-after-cursor").collect();
        assert_eq!(late.len(), 1, "{report:?}");
        assert!(late[0].key.contains("|late|"));
    }

    #[test]
    fn variable_errors_are_keyed_to_the_bad_variable() {
        let (_tmp, report) = project_with(
            json!([]),
            json!({"name": "x", "description": "", "variables": [{"name": "good", "value": ""}, {"name": "Bad", "value": ""}]}),
            &[],
        );
        let keys: Vec<_> = report.errors.iter().map(|i| i.key.as_str()).collect();
        assert_eq!(keys, ["invalid-variable|project.json|Bad|variables"]);
    }

    #[test]
    fn network_launch_paths_are_never_probed() {
        let automation = json!({
            "id": "net", "title": "Net", "description": "",
            "contributionGroups": [{"id": "g", "title": "Step 1", "contributions": [
                {"kind": "launchApp", "id": "a1", "path": "\\\\snipsy-unreachable.invalid\\share\\tool.exe", "workingDir": "//snipsy-unreachable.invalid/share"}
            ]}]
        });
        let (_tmp, report) = project_with(json!([]), json!({"name": "x", "description": ""}), &[("net", automation)]);
        assert!(report.is_valid(), "{report:?}");
        assert!(report.warnings.is_empty(), "UNC paths must not be looked up: {report:?}");
    }

    #[test]
    fn automation_rules() {
        let good = json!({
            "id": "setup", "title": "Setup", "description": "",
            "contributionGroups": [{"id": "g", "title": "Step 1", "contributions": [
                {"kind": "openSite", "id": "a1", "url": "{{var:site}}/path"},
                {"kind": "waitFor", "id": "a2", "target": "port", "port": 5173, "timeoutMs": 5},
                {"kind": "launchApp", "id": "a3", "path": "code", "args": ["."]}
            ]}]
        });
        let bad = json!({
            "id": "other", "title": "Bad", "description": "", "hotkey": "Ctrl+Shift+1",
            "contributionGroups": [{"id": "g", "title": "Step 1", "contributions": [
                {"kind": "openSite", "id": "a1", "url": "ftp://x"},
                {"kind": "openSite", "id": "a1", "url": "https://x/{{clipboard}}"},
                {"kind": "waitFor", "id": "a3", "target": "port"},
                {"kind": "launchApp", "id": "a4", "path": " "}
            ]}]
        });
        let (_tmp, report) = project_with(
            json!([{"id": "s", "title": "S", "description": "", "text": "x", "hotkey": "CmdOrControl+Shift+1", "delivery": "paste"}]),
            json!({"name": "x", "description": "", "variables": [{"name": "site", "value": "https://example.test"}]}),
            &[("setup", good), ("misnamed", bad)],
        );
        let mut found = codes(&report.errors);
        found.sort();
        assert_eq!(
            found,
            ["duplicate-id", "id-mismatch", "invalid-launch", "invalid-token", "invalid-url", "invalid-wait"]
        );
        let warnings = codes(&report.warnings);
        assert!(warnings.contains(&"timeout-clamped"));
        if cfg!(not(target_os = "macos")) {
            assert!(warnings.contains(&"duplicate-hotkey"), "{warnings:?}");
        }
    }

    #[test]
    fn new_errors_ignores_existing_ones() {
        let (_tmp, before) = project_with(json!([snippet("a", "{{var:x}}")]), json!({"name": "x", "description": ""}), &[]);
        let (_tmp2, after) = project_with(
            json!([snippet("a", "{{var:x}}"), snippet("b", "{{var:y}}")]),
            json!({"name": "x", "description": ""}),
            &[],
        );
        let added = after.new_errors(&before);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].key, "undefined-variable|text-snippets.json|b|text:y");
    }

    #[test]
    fn unreadable_files_are_errors() {
        let tmp = TempDir::new().unwrap();
        create_project(tmp.path(), "x", "").unwrap();
        fs::write(tmp.path().join(VIDEO_SNIPPETS_FILE), "nope").unwrap();
        fs::write(tmp.path().join(automation_file("a")), "{").unwrap();
        let report = validate(&RawProject::load(tmp.path()).unwrap());
        assert_eq!(codes(&report.errors), ["unreadable-file", "unreadable-file"]);
    }
}
