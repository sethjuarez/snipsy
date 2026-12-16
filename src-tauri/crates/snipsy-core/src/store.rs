//! Reads and writes a project folder. Edits go through raw JSON so fields this
//! build doesn't know about survive at every level; each changed file is
//! replaced atomically (temp file, flush, rename).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

use crate::models::{Project, ProjectData, Script, TextSnippet, VideoSnippet, TOKEN_GRAMMAR};

pub const PROJECT_FILE: &str = "project.json";
pub const TEXT_SNIPPETS_FILE: &str = "text-snippets.json";
pub const VIDEO_SNIPPETS_FILE: &str = "video-snippets.json";
pub const AUTOMATIONS_DIR: &str = "automations";

/// Why a store operation failed. `NotAProject` and `Busy` get their own exit
/// codes in the CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    NotAProject(String),
    AlreadyAProject(String),
    Busy(String),
    Io(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAProject(m) | Self::AlreadyAProject(m) | Self::Busy(m) | Self::Io(m) => {
                f.write_str(m)
            }
        }
    }
}

impl From<StoreError> for String {
    fn from(error: StoreError) -> Self {
        error.to_string()
    }
}

/// A pending change to a binary file in the project (an image or a video),
/// written by [`RawProject::commit`] alongside the JSON files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetChange {
    /// Copy this file into place.
    Write(PathBuf),
    Remove,
}

/// A JSON file as read: its value, or why it couldn't be read or parsed.
pub type RawFile = Result<Value, String>;

/// Every JSON file of a project, untyped. Loading never fails on a bad file;
/// the validator reports it instead.
#[derive(Debug, Clone)]
pub struct RawProject {
    pub dir: PathBuf,
    pub project: RawFile,
    pub text_snippets: RawFile,
    pub video_snippets: RawFile,
    /// `(file stem, contents)`, sorted by stem.
    pub automations: Vec<(String, RawFile)>,
    changed: BTreeSet<String>,
    removed: BTreeSet<String>,
    /// Pending binary file changes, by path relative to the project folder.
    assets: BTreeMap<String, AssetChange>,
}

fn read_json(path: &Path, name: &str) -> RawFile {
    let text = fs::read_to_string(path).map_err(|e| format!("Failed to read {name}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("Failed to parse {name}: {e}"))
}

pub fn automation_file(stem: &str) -> String {
    format!("{AUTOMATIONS_DIR}/{stem}.json")
}

impl RawProject {
    pub fn load(dir: &Path) -> Result<Self, StoreError> {
        if !dir.join(PROJECT_FILE).is_file() {
            return Err(StoreError::NotAProject(format!(
                "No Snipsy project found in {} (missing {PROJECT_FILE}).",
                dir.display()
            )));
        }
        let mut automations = Vec::new();
        let automations_dir = dir.join(AUTOMATIONS_DIR);
        if automations_dir.is_dir() {
            let entries = fs::read_dir(&automations_dir)
                .map_err(|e| StoreError::Io(format!("Failed to read automations: {e}")))?;
            for entry in entries {
                let path = entry
                    .map_err(|e| StoreError::Io(format!("Failed to read automations: {e}")))?
                    .path();
                if path.extension().is_some_and(|ext| ext == "json") {
                    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    let name = automation_file(stem);
                    automations.push((stem.to_string(), read_json(&path, &name)));
                }
            }
        }
        automations.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(Self {
            project: read_json(&dir.join(PROJECT_FILE), PROJECT_FILE),
            text_snippets: read_json(&dir.join(TEXT_SNIPPETS_FILE), TEXT_SNIPPETS_FILE),
            video_snippets: read_json(&dir.join(VIDEO_SNIPPETS_FILE), VIDEO_SNIPPETS_FILE),
            dir: dir.to_path_buf(),
            automations,
            changed: BTreeSet::new(),
            removed: BTreeSet::new(),
            assets: BTreeMap::new(),
        })
    }

    /// A project that doesn't exist on disk yet, as [`create_project`] would
    /// start it, so a whole project can be built and validated in memory.
    pub fn empty(dir: &Path) -> Self {
        let project = Project {
            token_grammar: Some(TOKEN_GRAMMAR),
            ..Project::default()
        };
        Self {
            dir: dir.to_path_buf(),
            project: Ok(serde_json::to_value(project).expect("project")),
            text_snippets: Ok(Value::Array(Vec::new())),
            video_snippets: Ok(Value::Array(Vec::new())),
            automations: Vec::new(),
            changed: BTreeSet::new(),
            removed: BTreeSet::new(),
            assets: BTreeMap::new(),
        }
    }

    /// Stages copying `source` to `relative` (e.g. `images/logo.png`) on commit.
    pub fn put_asset(&mut self, relative: &str, source: PathBuf) {
        self.assets.insert(relative.into(), AssetChange::Write(source));
    }

    /// Stages deleting `relative` on commit.
    pub fn remove_asset(&mut self, relative: &str) {
        self.assets.insert(relative.into(), AssetChange::Remove);
    }

    pub fn asset_change(&self, relative: &str) -> Option<&AssetChange> {
        self.assets.get(relative)
    }

    /// Whether `relative` will be a file once pending changes are written.
    pub fn file_exists(&self, relative: &str) -> bool {
        match self.assets.get(relative) {
            Some(AssetChange::Write(_)) => true,
            Some(AssetChange::Remove) => false,
            None => self.dir.join(relative).is_file(),
        }
    }

    pub fn project_fields(&mut self) -> Result<&mut Map<String, Value>, String> {
        self.changed.insert(PROJECT_FILE.into());
        editable(&mut self.project, PROJECT_FILE)?
            .as_object_mut()
            .ok_or_else(|| format!("{PROJECT_FILE} must contain a JSON object."))
    }

    pub fn text_snippets_mut(&mut self) -> Result<&mut Vec<Value>, String> {
        self.changed.insert(TEXT_SNIPPETS_FILE.into());
        editable(&mut self.text_snippets, TEXT_SNIPPETS_FILE)?
            .as_array_mut()
            .ok_or_else(|| format!("{TEXT_SNIPPETS_FILE} must contain a JSON array."))
    }

    pub fn video_snippets_mut(&mut self) -> Result<&mut Vec<Value>, String> {
        self.changed.insert(VIDEO_SNIPPETS_FILE.into());
        editable(&mut self.video_snippets, VIDEO_SNIPPETS_FILE)?
            .as_array_mut()
            .ok_or_else(|| format!("{VIDEO_SNIPPETS_FILE} must contain a JSON array."))
    }

    pub fn has_automation(&self, stem: &str) -> bool {
        self.automations.iter().any(|(s, _)| s == stem)
    }

    /// Whether another automation file differs from `stem` only by case, which
    /// would collide on Windows and macOS.
    pub fn automation_case_clash(&self, stem: &str) -> Option<&str> {
        self.automations
            .iter()
            .map(|(s, _)| s.as_str())
            .find(|s| *s != stem && s.eq_ignore_ascii_case(stem))
    }

    pub fn automation(&self, stem: &str) -> Option<&RawFile> {
        self.automations
            .iter()
            .find(|(s, _)| s == stem)
            .map(|(_, file)| file)
    }

    pub fn automation_fields(&mut self, stem: &str) -> Result<&mut Map<String, Value>, String> {
        let name = automation_file(stem);
        let file = self
            .automations
            .iter_mut()
            .find(|(s, _)| s == stem)
            .map(|(_, file)| file)
            .ok_or_else(|| format!("Automation \"{stem}\" doesn't exist in this project."))?;
        self.changed.insert(name.clone());
        editable(file, &name)?
            .as_object_mut()
            .ok_or_else(|| format!("{name} must contain a JSON object."))
    }

    pub fn insert_automation(&mut self, stem: &str, value: Value) {
        let name = automation_file(stem);
        self.removed.remove(&name);
        self.changed.insert(name);
        match self.automations.iter_mut().find(|(s, _)| s == stem) {
            Some((_, file)) => *file = Ok(value),
            None => {
                self.automations.push((stem.to_string(), Ok(value)));
                self.automations.sort_by(|a, b| a.0.cmp(&b.0));
            }
        }
    }

    pub fn remove_automation(&mut self, stem: &str) -> bool {
        let before = self.automations.len();
        self.automations.retain(|(s, _)| s != stem);
        let name = automation_file(stem);
        self.changed.remove(&name);
        let removed = self.automations.len() != before;
        if removed {
            self.removed.insert(name);
        }
        removed
    }

    /// Files an edit touched, relative to the project folder.
    pub fn touched_files(&self) -> Vec<String> {
        let mut files: Vec<String> = self
            .changed
            .iter()
            .chain(&self.removed)
            .chain(self.assets.keys())
            .cloned()
            .collect();
        files.sort();
        files.dedup();
        files
    }

    /// Writes every changed file atomically and deletes removed files. Assets
    /// go first and `project.json` last, so a failure part way never leaves
    /// JSON pointing at a file that isn't there yet.
    pub fn commit(&mut self) -> Result<(), StoreError> {
        for (name, change) in &self.assets {
            let AssetChange::Write(source) = change else {
                continue;
            };
            let path = self.dir.join(name);
            if name.starts_with(&format!("{}/", crate::images::IMAGES_DIR)) {
                crate::images::ensure_images_dir(&self.dir).map_err(StoreError::Io)?;
            } else if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| StoreError::Io(format!("Failed to create {}: {e}", parent.display())))?;
            }
            copy_atomic(source, &path).map_err(|e| {
                StoreError::Io(format!("Failed to copy {} to {name}: {e}", source.display()))
            })?;
        }
        if self.changed.contains(PROJECT_FILE) {
            if let Ok(Value::Object(fields)) = &mut self.project {
                fields
                    .entry("tokenGrammar")
                    .or_insert_with(|| TOKEN_GRAMMAR.into());
            }
        }
        // project.json is what makes a folder a project, so it goes last.
        let ordered = self
            .changed
            .iter()
            .filter(|name| name.as_str() != PROJECT_FILE)
            .chain(self.changed.iter().filter(|name| name.as_str() == PROJECT_FILE));
        for name in ordered {
            let value = match name.as_str() {
                PROJECT_FILE => &self.project,
                TEXT_SNIPPETS_FILE => &self.text_snippets,
                VIDEO_SNIPPETS_FILE => &self.video_snippets,
                other => {
                    let stem = other
                        .strip_prefix(&format!("{AUTOMATIONS_DIR}/"))
                        .and_then(|s| s.strip_suffix(".json"))
                        .unwrap_or_default();
                    self.automation(stem)
                        .ok_or_else(|| StoreError::Io(format!("Lost track of {other}.")))?
                }
            };
            let value = value
                .as_ref()
                .map_err(|e| StoreError::Io(format!("Can't write {name}: {e}")))?;
            let json = serde_json::to_string_pretty(value)
                .map_err(|e| StoreError::Io(format!("Failed to serialize {name}: {e}")))?;
            let path = self.dir.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| StoreError::Io(format!("Failed to create {}: {e}", parent.display())))?;
            }
            write_atomic(&path, json.as_bytes())
                .map_err(|e| StoreError::Io(format!("Failed to write {name}: {e}")))?;
        }
        for name in &self.removed {
            let path = self.dir.join(name);
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| StoreError::Io(format!("Failed to delete {name}: {e}")))?;
            }
        }
        for (name, change) in &self.assets {
            if *change == AssetChange::Remove {
                let path = self.dir.join(name);
                if path.is_file() {
                    fs::remove_file(&path)
                        .map_err(|e| StoreError::Io(format!("Failed to delete {name}: {e}")))?;
                }
            }
        }
        self.changed.clear();
        self.removed.clear();
        self.assets.clear();
        Ok(())
    }
}

fn editable<'a>(file: &'a mut RawFile, name: &str) -> Result<&'a mut Value, String> {
    file.as_mut()
        .map_err(|e| format!("Fix {name} before editing it: {e}"))
}

/// Replaces `path` with `bytes` so readers see the old file or the new one,
/// never half of either.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let temp = path.with_file_name(format!(
        "{file_name}.{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        rename_with_retry(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

/// Copies `source` over `path` the same way [`write_atomic`] writes bytes.
pub fn copy_atomic(source: &Path, path: &Path) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let temp = path.with_file_name(format!(
        "{file_name}.{}-c{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        fs::copy(source, &temp)?;
        fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
        rename_with_retry(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

// Windows refuses to replace a file another process has open without
// delete sharing (a reader mid-read); such holds are brief.
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < 10 && error.kind() == std::io::ErrorKind::PermissionDenied => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Exclusive hold on a project for one CLI edit, so two edits can't
/// interleave. Kept outside the project folder so it never lands in exports or
/// source control. The desktop app doesn't take it.
pub struct ProjectLock {
    _file: fs::File,
}

impl ProjectLock {
    pub fn acquire(dir: &Path) -> Result<Self, StoreError> {
        use std::hash::{Hash, Hasher};
        let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        canonical
            .to_string_lossy()
            .to_lowercase()
            .hash(&mut hasher);
        let locks = std::env::temp_dir().join("snipsy-locks");
        fs::create_dir_all(&locks)
            .map_err(|e| StoreError::Io(format!("Failed to create lock folder: {e}")))?;
        let path = locks.join(format!("{:016x}.lock", hasher.finish()));
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| StoreError::Io(format!("Failed to open lock file: {e}")))?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(fs::TryLockError::WouldBlock) => Err(StoreError::Busy(
                "Another snipsy-cli command is editing this project; try again.".into(),
            )),
            Err(fs::TryLockError::Error(e)) => {
                Err(StoreError::Io(format!("Failed to lock project: {e}")))
            }
        }
    }
}

/// Creates a new, empty project the same way the app's New Project does.
/// Holds the project lock, never overwrites existing snippet files, writes
/// `project.json` last, and removes what it created if any step fails, so a
/// failed create can simply be retried.
pub fn create_project(dir: &Path, name: &str, description: &str) -> Result<ProjectData, StoreError> {
    let io = |what: &str, e: std::io::Error| StoreError::Io(format!("Failed to {what}: {e}"));
    let dir_existed = dir.exists();
    fs::create_dir_all(dir).map_err(|e| io("create directory", e))?;
    let _lock = ProjectLock::acquire(dir)?;
    if dir.join(PROJECT_FILE).exists() {
        return Err(StoreError::AlreadyAProject(
            "This folder already has a Snipsy project. Use Open Project instead.".into(),
        ));
    }
    let project = Project {
        name: name.into(),
        description: description.into(),
        token_grammar: Some(TOKEN_GRAMMAR),
        ..Project::default()
    };

    let mut created_files: Vec<PathBuf> = Vec::new();
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<(), StoreError> {
        for name in [TEXT_SNIPPETS_FILE, VIDEO_SNIPPETS_FILE] {
            let path = dir.join(name);
            if path.exists() {
                continue;
            }
            write_atomic(&path, b"[]").map_err(|e| io(&format!("write {name}"), e))?;
            created_files.push(path);
        }
        for sub in ["videos", AUTOMATIONS_DIR] {
            let path = dir.join(sub);
            if path.is_dir() {
                continue;
            }
            fs::create_dir(&path).map_err(|e| io(&format!("create {sub} folder"), e))?;
            created_dirs.push(path);
        }
        let json = serde_json::to_string_pretty(&serde_json::to_value(&project).expect("project"))
            .expect("JSON value");
        write_atomic(&dir.join(PROJECT_FILE), json.as_bytes())
            .map_err(|e| io("write project.json", e))
    })();

    if let Err(error) = result {
        for path in &created_files {
            let _ = fs::remove_file(path);
        }
        for path in created_dirs.iter().rev() {
            let _ = fs::remove_dir(path);
        }
        if !dir_existed {
            let _ = fs::remove_dir(dir);
        }
        return Err(error);
    }
    Ok(ProjectData {
        project,
        text_snippets: Vec::new(),
        video_snippets: Vec::new(),
    })
}

/// Reads and parses a project folder exactly as opening it in the app does.
pub fn load_project_data(project_dir: &Path) -> Result<ProjectData, String> {
    let read = |name: &str| {
        fs::read_to_string(project_dir.join(name)).map_err(|e| format!("Failed to read {name}: {e}"))
    };
    let project: Project = serde_json::from_str(&read(PROJECT_FILE)?)
        .map_err(|e| format!("Failed to parse {PROJECT_FILE}: {e}"))?;
    let text_snippets: Vec<TextSnippet> = serde_json::from_str(&read(TEXT_SNIPPETS_FILE)?)
        .map_err(|e| format!("Failed to parse {TEXT_SNIPPETS_FILE}: {e}"))?;
    let video_snippets: Vec<VideoSnippet> = serde_json::from_str(&read(VIDEO_SNIPPETS_FILE)?)
        .map_err(|e| format!("Failed to parse {VIDEO_SNIPPETS_FILE}: {e}"))?;
    Ok(ProjectData {
        project,
        text_snippets,
        video_snippets,
    })
}

/// Every automation in the project, as the app loads them. Fails on the first
/// file that can't be read or parsed.
pub fn load_automations(project_dir: &Path) -> Result<Vec<Script>, String> {
    let automations_dir = project_dir.join(AUTOMATIONS_DIR);
    if !automations_dir.exists() {
        return Ok(vec![]);
    }
    let mut automations = Vec::new();
    let entries = fs::read_dir(&automations_dir)
        .map_err(|e| format!("Failed to read automations directory: {e}"))?;
    for entry in entries {
        let path = entry
            .map_err(|e| format!("Failed to read directory entry: {e}"))?
            .path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let content = fs::read_to_string(&path)
                .map_err(|e| format!("Failed to read automation file: {e}"))?;
            let automation: Script = serde_json::from_str(&content)
                .map_err(|e| format!("Failed to parse automation file: {e}"))?;
            automations.push(automation);
        }
    }
    Ok(automations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    #[test]
    fn created_project_loads_in_the_app_loader() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("demo");
        let created = create_project(&dir, "Demo", "d").unwrap();
        assert_eq!(load_project_data(&dir).unwrap(), created);
        assert!(dir.join("videos").is_dir() && dir.join("automations").is_dir());
        assert!(matches!(
            create_project(&dir, "Again", ""),
            Err(StoreError::AlreadyAProject(_))
        ));
    }

    #[test]
    fn create_waits_for_the_lock_and_rolls_back_a_failed_create() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("demo");
        fs::create_dir(&dir).unwrap();
        {
            let _held = ProjectLock::acquire(&dir).unwrap();
            assert!(matches!(create_project(&dir, "Demo", ""), Err(StoreError::Busy(_))));
        }
        assert!(!dir.join(PROJECT_FILE).exists());

        // A folder where a file should go makes the create fail part way.
        fs::create_dir(dir.join("videos")).unwrap();
        fs::write(dir.join("automations"), "not a folder").unwrap();
        assert!(matches!(create_project(&dir, "Demo", ""), Err(StoreError::Io(_))));
        assert!(!dir.join(PROJECT_FILE).exists());
        assert!(!dir.join(TEXT_SNIPPETS_FILE).exists());
        assert!(dir.join("videos").is_dir(), "pre-existing folders are kept");

        fs::remove_file(dir.join("automations")).unwrap();
        create_project(&dir, "Demo", "").unwrap();
        assert!(dir.join(PROJECT_FILE).exists());
    }

    #[test]
    fn create_keeps_existing_snippet_files() {
        let tmp = TempDir::new().unwrap();
        let existing = r#"[{"id":"keep","title":"Keep","text":"hi"}]"#;
        fs::write(tmp.path().join(TEXT_SNIPPETS_FILE), existing).unwrap();
        create_project(tmp.path(), "Demo", "").unwrap();
        assert_eq!(fs::read_to_string(tmp.path().join(TEXT_SNIPPETS_FILE)).unwrap(), existing);
    }

    #[test]
    fn commit_keeps_unknown_fields_and_adds_token_grammar() {
        let tmp = TempDir::new().unwrap();
        fs::write(
            tmp.path().join(PROJECT_FILE),
            r#"{"name":"x","description":"","future":{"a":1}}"#,
        )
        .unwrap();
        fs::write(tmp.path().join(TEXT_SNIPPETS_FILE), "[]").unwrap();
        fs::write(tmp.path().join(VIDEO_SNIPPETS_FILE), "[]").unwrap();
        let mut raw = RawProject::load(tmp.path()).unwrap();
        raw.project_fields()
            .unwrap()
            .insert("name".into(), "y".into());
        raw.commit().unwrap();
        let saved: Value =
            serde_json::from_str(&fs::read_to_string(tmp.path().join(PROJECT_FILE)).unwrap())
                .unwrap();
        assert_eq!(
            saved,
            json!({"name":"y","description":"","future":{"a":1},"tokenGrammar":1})
        );
        let leftovers: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn broken_files_load_as_errors_and_refuse_edits() {
        let tmp = TempDir::new().unwrap();
        create_project(tmp.path(), "x", "").unwrap();
        fs::write(tmp.path().join(TEXT_SNIPPETS_FILE), "{not json").unwrap();
        let mut raw = RawProject::load(tmp.path()).unwrap();
        assert!(raw.text_snippets.is_err());
        assert!(raw.text_snippets_mut().unwrap_err().contains("Fix text-snippets.json"));
    }

    #[test]
    fn automations_insert_and_remove_on_disk() {
        let tmp = TempDir::new().unwrap();
        create_project(tmp.path(), "x", "").unwrap();
        let mut raw = RawProject::load(tmp.path()).unwrap();
        raw.insert_automation("setup", json!({"id":"setup","title":"Setup","description":""}));
        raw.commit().unwrap();
        assert_eq!(load_automations(tmp.path()).unwrap()[0].id, "setup");
        let mut raw = RawProject::load(tmp.path()).unwrap();
        assert!(raw.automation_case_clash("SETUP").is_some());
        assert!(raw.remove_automation("setup"));
        raw.commit().unwrap();
        assert!(load_automations(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn second_lock_on_a_project_is_busy() {
        let tmp = TempDir::new().unwrap();
        let _held = ProjectLock::acquire(tmp.path()).unwrap();
        assert!(matches!(
            ProjectLock::acquire(tmp.path()),
            Err(StoreError::Busy(_))
        ));
    }

    #[test]
    fn missing_project_is_reported() {
        let tmp = TempDir::new().unwrap();
        assert!(matches!(
            RawProject::load(tmp.path()),
            Err(StoreError::NotAProject(_))
        ));
    }
}
