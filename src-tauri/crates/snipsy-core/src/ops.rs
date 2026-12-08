//! Edits a project the way an agent asks for them. Every edit runs under the
//! project lock: load, validate, apply in memory, validate again, and only
//! write if the edit added no new errors. Existing problems elsewhere don't
//! block unrelated edits.

use std::path::Path;

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::models::{
    AutomationContribution, DeliveryMethod, Script, WaitForTarget,
};
use crate::rules;
use crate::snippet_text::is_variable_name;
use crate::store::{ProjectLock, RawProject, StoreError};
use crate::validate::{self, Issue, Report};

#[derive(Debug, Clone, PartialEq)]
pub enum OpError {
    /// Input that can't be applied: bad ID, bad hotkey, duplicate.
    Invalid(String),
    /// The edit would add these validation errors.
    Rejected(Vec<Issue>),
    NotFound(String),
    /// A file this edit needs can't be read or parsed.
    Broken(String),
    Store(StoreError),
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) | Self::NotFound(m) | Self::Broken(m) => f.write_str(m),
            Self::Rejected(issues) => write!(
                f,
                "The edit would make the project invalid: {}",
                issues
                    .iter()
                    .map(|i| i.message.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            Self::Store(error) => write!(f, "{error}"),
        }
    }
}

impl From<StoreError> for OpError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

pub type OpResult<T> = Result<T, OpError>;

/// What a successful edit did.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome<T: Serialize> {
    pub result: T,
    /// Files written or deleted, relative to the project folder.
    pub files: Vec<String>,
    /// Warnings the project has after the edit.
    pub warnings: Vec<Issue>,
}

/// Runs `edit` against the project in `dir` with the lock held, then writes
/// the result if it didn't add errors.
pub fn mutate<T: Serialize>(
    dir: &Path,
    edit: impl FnOnce(&mut RawProject) -> OpResult<T>,
) -> OpResult<Outcome<T>> {
    mutate_with(dir, true, |raw, _| edit(raw))
}

/// [`mutate`], but `edit` also sees the report from before the edit, and
/// nothing is written unless `commit` is set (a dry run still reports the
/// files it would touch).
pub fn mutate_with<T: Serialize>(
    dir: &Path,
    commit: bool,
    edit: impl FnOnce(&mut RawProject, &Report) -> OpResult<T>,
) -> OpResult<Outcome<T>> {
    let _lock = ProjectLock::acquire(dir)?;
    let mut raw = RawProject::load(dir)?;
    let before = validate::validate(&raw);
    let result = edit(&mut raw, &before)?;
    let after = validate::validate(&raw);
    let added = after.new_errors(&before);
    if !added.is_empty() {
        return Err(OpError::Rejected(added));
    }
    let files = raw.touched_files();
    if commit {
        raw.commit()?;
    }
    Ok(Outcome {
        result,
        files,
        warnings: after.warnings,
    })
}

/// Loads and validates without changing anything.
pub fn check(dir: &Path) -> OpResult<Report> {
    Ok(validate::validate(&RawProject::load(dir)?))
}

fn broken(error: String) -> OpError {
    OpError::Broken(error)
}

/// A caller-chosen ID, or a fresh UUID v4 like the app makes.
fn choose_id(requested: Option<&str>, taken: &[String], what: &str) -> OpResult<String> {
    let Some(id) = requested else {
        return Ok(uuid::Uuid::new_v4().to_string());
    };
    rules::check_new_id(id).map_err(OpError::Invalid)?;
    if taken.iter().any(|t| t.eq_ignore_ascii_case(id)) {
        return Err(OpError::Invalid(format!("A {what} with ID \"{id}\" already exists.")));
    }
    Ok(id.to_string())
}

fn ids_of(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter_map(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
        .collect()
}

fn checked_hotkey(hotkey: &str) -> OpResult<String> {
    let hotkey = hotkey.trim();
    if hotkey.is_empty() {
        return Ok(String::new());
    }
    rules::parse_hotkey(hotkey).map_err(OpError::Invalid)?;
    Ok(hotkey.to_string())
}

fn set_or_remove(fields: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            fields.insert(key.into(), value);
        }
        None => {
            fields.remove(key);
        }
    }
}

// ---------------------------------------------------------------- project

pub fn set_project(raw: &mut RawProject, name: Option<&str>, description: Option<&str>) -> OpResult<()> {
    let fields = raw.project_fields().map_err(broken)?;
    if let Some(name) = name {
        let name = name.trim();
        if name.is_empty() {
            return Err(OpError::Invalid("Project name cannot be empty.".into()));
        }
        fields.insert("name".into(), name.into());
    }
    if let Some(description) = description {
        fields.insert("description".into(), description.trim().into());
    }
    Ok(())
}

// -------------------------------------------------------------- variables

pub fn set_variable(raw: &mut RawProject, name: &str, value: &str, description: Option<&str>) -> OpResult<()> {
    let name = name.trim();
    if !is_variable_name(name) {
        return Err(OpError::Invalid(format!(
            "Invalid variable name \"{name}\": use a-z, 0-9, - and _, starting with a letter or digit."
        )));
    }
    let fields = raw.project_fields().map_err(broken)?;
    let variables = fields
        .entry("variables")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| broken("project.json variables must be a list.".into()))?;
    let description = description.map(str::trim).filter(|d| !d.is_empty());
    match variables
        .iter_mut()
        .find(|v| v.get("name").and_then(Value::as_str) == Some(name))
    {
        Some(Value::Object(existing)) => {
            existing.insert("value".into(), value.into());
            if let Some(description) = description {
                existing.insert("description".into(), description.into());
            }
        }
        _ => {
            let mut entry = json!({ "name": name, "value": value });
            if let Some(description) = description {
                entry["description"] = description.into();
            }
            variables.push(entry);
        }
    }
    Ok(())
}

pub fn remove_variable(raw: &mut RawProject, name: &str) -> OpResult<()> {
    let fields = raw.project_fields().map_err(broken)?;
    let variables = fields
        .get_mut("variables")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| OpError::NotFound(format!("Variable \"{name}\" doesn't exist.")))?;
    let before = variables.len();
    variables.retain(|v| v.get("name").and_then(Value::as_str) != Some(name));
    if variables.len() == before {
        return Err(OpError::NotFound(format!("Variable \"{name}\" doesn't exist.")));
    }
    if variables.is_empty() {
        fields.remove("variables");
    }
    Ok(())
}

// ---------------------------------------------------------- text snippets

/// Fields for a text snippet. `None` leaves a field as it is (or at its
/// default when adding).
#[derive(Debug, Clone, Default)]
pub struct SnippetFields {
    pub title: Option<String>,
    pub description: Option<String>,
    pub text: Option<String>,
    /// Empty string clears the hotkey.
    pub hotkey: Option<String>,
    pub delivery: Option<DeliveryMethod>,
    pub type_delay: Option<u32>,
    pub typo_chance: Option<u32>,
    pub type_variation: Option<u32>,
    pub shift_enter: Option<bool>,
    pub raw: Option<bool>,
}

fn apply_snippet_fields(entry: &mut Map<String, Value>, fields: SnippetFields) -> OpResult<()> {
    if let Some(title) = fields.title {
        entry.insert("title".into(), title.into());
    }
    if let Some(description) = fields.description {
        entry.insert("description".into(), description.into());
    }
    if let Some(text) = fields.text {
        entry.insert("text".into(), text.into());
    }
    if let Some(hotkey) = fields.hotkey {
        entry.insert("hotkey".into(), checked_hotkey(&hotkey)?.into());
    }
    if let Some(delivery) = fields.delivery {
        entry.insert("delivery".into(), serde_json::to_value(delivery).expect("delivery"));
    }
    if let Some(delay) = fields.type_delay {
        entry.insert("typeDelay".into(), delay.into());
    }
    if let Some(chance) = fields.typo_chance {
        entry.insert("typoChance".into(), chance.into());
    }
    if let Some(variation) = fields.type_variation {
        entry.insert("typeVariation".into(), variation.into());
    }
    if let Some(shift_enter) = fields.shift_enter {
        set_or_remove(entry, "shiftEnter", shift_enter.then_some(true.into()));
    }
    if let Some(raw) = fields.raw {
        set_or_remove(entry, "raw", raw.then_some(true.into()));
    }
    Ok(())
}

pub fn add_snippet(raw: &mut RawProject, id: Option<&str>, fields: SnippetFields) -> OpResult<String> {
    let snippets = raw.text_snippets_mut().map_err(broken)?;
    let id = choose_id(id, &ids_of(snippets), "text snippet")?;
    let title = fields
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| OpError::Invalid("A snippet needs a title.".into()))?
        .to_string();
    let mut entry = Map::new();
    entry.insert("id".into(), id.clone().into());
    entry.insert("title".into(), title.into());
    entry.insert("description".into(), "".into());
    entry.insert("text".into(), "".into());
    entry.insert("hotkey".into(), "".into());
    entry.insert("delivery".into(), "fast-type".into());
    apply_snippet_fields(&mut entry, SnippetFields { title: None, ..fields })?;
    snippets.push(Value::Object(entry));
    Ok(id)
}

fn find_by_id<'a>(items: &'a mut [Value], id: &str, what: &str) -> OpResult<&'a mut Map<String, Value>> {
    items
        .iter_mut()
        .find(|v| v.get("id").and_then(Value::as_str) == Some(id))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| OpError::NotFound(format!("{what} \"{id}\" doesn't exist.")))
}

pub fn update_snippet(raw: &mut RawProject, id: &str, fields: SnippetFields) -> OpResult<()> {
    if fields.title.as_deref().is_some_and(|t| t.trim().is_empty()) {
        return Err(OpError::Invalid("A snippet needs a title.".into()));
    }
    let snippets = raw.text_snippets_mut().map_err(broken)?;
    apply_snippet_fields(find_by_id(snippets, id, "Text snippet")?, fields)
}

pub fn remove_snippet(raw: &mut RawProject, id: &str) -> OpResult<()> {
    let snippets = raw.text_snippets_mut().map_err(broken)?;
    let before = snippets.len();
    snippets.retain(|v| v.get("id").and_then(Value::as_str) != Some(id));
    if snippets.len() == before {
        return Err(OpError::NotFound(format!("Text snippet \"{id}\" doesn't exist.")));
    }
    Ok(())
}

// ------------------------------------------------------------ automations

pub fn add_automation(
    raw: &mut RawProject,
    id: Option<&str>,
    title: &str,
    description: &str,
    hotkey: Option<&str>,
) -> OpResult<String> {
    let taken: Vec<String> = raw.automations.iter().map(|(s, _)| s.clone()).collect();
    let id = choose_id(id, &taken, "automation")?;
    let title = title.trim();
    if title.is_empty() {
        return Err(OpError::Invalid("An automation needs a title.".into()));
    }
    let hotkey = match hotkey {
        Some(h) => Some(checked_hotkey(h)?).filter(|h| !h.is_empty()),
        None => None,
    };
    let script = Script {
        id: id.clone(),
        title: title.into(),
        description: description.into(),
        hotkey,
        contribution_groups: Vec::new(),
        stream_deck_icon: None,
    };
    raw.insert_automation(&id, serde_json::to_value(script).expect("script"));
    Ok(id)
}

pub fn update_automation(
    raw: &mut RawProject,
    id: &str,
    title: Option<&str>,
    description: Option<&str>,
) -> OpResult<()> {
    let fields = automation(raw, id)?;
    if let Some(title) = title {
        let title = title.trim();
        if title.is_empty() {
            return Err(OpError::Invalid("An automation needs a title.".into()));
        }
        fields.insert("title".into(), title.into());
    }
    if let Some(description) = description {
        fields.insert("description".into(), description.into());
    }
    Ok(())
}

pub fn remove_automation(raw: &mut RawProject, id: &str) -> OpResult<()> {
    if !raw.remove_automation(id) {
        return Err(OpError::NotFound(format!("Automation \"{id}\" doesn't exist.")));
    }
    Ok(())
}

fn automation<'a>(raw: &'a mut RawProject, id: &str) -> OpResult<&'a mut Map<String, Value>> {
    if !raw.has_automation(id) {
        return Err(OpError::NotFound(format!("Automation \"{id}\" doesn't exist.")));
    }
    raw.automation_fields(id).map_err(broken)
}

fn steps(fields: &mut Map<String, Value>) -> OpResult<&mut Vec<Value>> {
    fields
        .entry("contributionGroups")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| broken("contributionGroups must be a list.".into()))
}

fn action_ids(steps: &[Value]) -> Vec<String> {
    steps
        .iter()
        .filter_map(|s| s.get("contributions").and_then(Value::as_array))
        .flat_map(|actions| ids_of(actions))
        .collect()
}

pub fn add_step(raw: &mut RawProject, automation_id: &str, title: &str, id: Option<&str>) -> OpResult<String> {
    let title = title.trim();
    if title.is_empty() {
        return Err(OpError::Invalid("A step needs a title.".into()));
    }
    let steps = steps(automation(raw, automation_id)?)?;
    let id = choose_id(id, &ids_of(steps), "step")?;
    steps.push(json!({ "id": id, "title": title, "contributions": [] }));
    Ok(id)
}

pub fn remove_step(raw: &mut RawProject, automation_id: &str, step_id: &str) -> OpResult<()> {
    let steps = steps(automation(raw, automation_id)?)?;
    let before = steps.len();
    steps.retain(|s| s.get("id").and_then(Value::as_str) != Some(step_id));
    if steps.len() == before {
        return Err(OpError::NotFound(format!("Step \"{step_id}\" doesn't exist in automation \"{automation_id}\".")));
    }
    Ok(())
}

/// An action to add. The wait target is a URL when `url` is set, else a port.
#[derive(Debug, Clone)]
pub enum ActionInput {
    OpenSite {
        title: Option<String>,
        url: String,
    },
    LaunchApp {
        title: Option<String>,
        path: String,
        args: Vec<String>,
        working_dir: Option<String>,
        skip_if_running: bool,
    },
    WaitFor {
        title: Option<String>,
        url: Option<String>,
        host: Option<String>,
        port: Option<u16>,
        timeout_ms: Option<u64>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedAction {
    pub step_id: String,
    pub action_id: String,
}

/// Appends an action to `step_id`, or to the last step when `None` (making
/// "Step 1" if the automation has none).
pub fn add_action(
    raw: &mut RawProject,
    automation_id: &str,
    step_id: Option<&str>,
    id: Option<&str>,
    input: ActionInput,
) -> OpResult<AddedAction> {
    let steps = steps(automation(raw, automation_id)?)?;
    let action_id = choose_id(id, &action_ids(steps), "action")?;
    let title = |t: Option<String>| t.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let action = match input {
        ActionInput::OpenSite { title: t, url } => AutomationContribution::OpenSite {
            id: action_id.clone(),
            title: title(t),
            url: url.trim().into(),
        },
        ActionInput::LaunchApp { title: t, path, args, working_dir, skip_if_running } => {
            AutomationContribution::LaunchApp {
                id: action_id.clone(),
                title: title(t),
                path: path.trim().into(),
                args,
                working_dir: working_dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
                skip_if_running,
            }
        }
        ActionInput::WaitFor { title: t, url, host, port, timeout_ms } => {
            let url = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
            if url.is_some() && (host.is_some() || port.is_some()) {
                return Err(OpError::Invalid("Wait for takes a URL or a port, not both.".into()));
            }
            if url.is_none() && port.is_none() {
                return Err(OpError::Invalid("Wait for needs a URL or a port.".into()));
            }
            AutomationContribution::WaitFor {
                id: action_id.clone(),
                title: title(t),
                target: if url.is_some() { WaitForTarget::Url } else { WaitForTarget::Port },
                url,
                host: host.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()),
                port,
                timeout_ms,
            }
        }
    };
    let step = match step_id {
        Some(step_id) => find_by_id(steps, step_id, "Step")?,
        None => {
            if steps.is_empty() {
                let new_id = uuid::Uuid::new_v4().to_string();
                steps.push(json!({ "id": new_id, "title": "Step 1", "contributions": [] }));
            }
            steps
                .last_mut()
                .and_then(Value::as_object_mut)
                .ok_or_else(|| broken("Steps must be objects.".into()))?
        }
    };
    let step_id = step
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    step.entry("contributions")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| broken("A step's contributions must be a list.".into()))?
        .push(serde_json::to_value(action).expect("action"));
    Ok(AddedAction { step_id, action_id })
}

pub fn remove_action(raw: &mut RawProject, automation_id: &str, action_id: &str) -> OpResult<()> {
    let steps = steps(automation(raw, automation_id)?)?;
    for step in steps.iter_mut() {
        if let Some(actions) = step.get_mut("contributions").and_then(Value::as_array_mut) {
            let before = actions.len();
            actions.retain(|a| a.get("id").and_then(Value::as_str) != Some(action_id));
            if actions.len() != before {
                return Ok(());
            }
        }
    }
    Err(OpError::NotFound(format!("Action \"{action_id}\" doesn't exist in automation \"{automation_id}\".")))
}

// ---------------------------------------------------------------- hotkeys

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HotkeyOwnerKind {
    Text,
    Video,
    Automation,
}

/// Sets (or, with an empty `hotkey`, clears) the hotkey of one item.
pub fn set_hotkey(raw: &mut RawProject, kind: HotkeyOwnerKind, id: &str, hotkey: &str) -> OpResult<()> {
    let hotkey = checked_hotkey(hotkey)?;
    match kind {
        HotkeyOwnerKind::Text => {
            let items = raw.text_snippets_mut().map_err(broken)?;
            find_by_id(items, id, "Text snippet")?.insert("hotkey".into(), hotkey.into());
        }
        HotkeyOwnerKind::Video => {
            let items = raw.video_snippets_mut().map_err(broken)?;
            find_by_id(items, id, "Video snippet")?.insert("hotkey".into(), hotkey.into());
        }
        HotkeyOwnerKind::Automation => {
            let fields = automation(raw, id)?;
            set_or_remove(fields, "hotkey", (!hotkey.is_empty()).then(|| hotkey.into()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{create_project, load_automations, load_project_data};
    use tempfile::TempDir;

    fn new_project() -> TempDir {
        let tmp = TempDir::new().unwrap();
        create_project(tmp.path(), "Demo", "").unwrap();
        tmp
    }

    #[test]
    fn builds_a_project_the_app_loads() {
        let tmp = new_project();
        let dir = tmp.path();
        mutate(dir, |raw| set_variable(raw, "who", "Seth", Some("Presenter"))).unwrap();
        let added = mutate(dir, |raw| {
            add_snippet(raw, Some("hello"), SnippetFields {
                title: Some("Hello".into()),
                text: Some("Hi {{var:who}}".into()),
                hotkey: Some("CmdOrControl+Shift+1".into()),
                ..Default::default()
            })
        })
        .unwrap();
        assert_eq!(added.result, "hello");
        assert_eq!(added.files, ["text-snippets.json"]);
        mutate(dir, |raw| add_automation(raw, Some("setup"), "Set up", "", None)).unwrap();
        let first = mutate(dir, |raw| {
            add_action(raw, "setup", None, None, ActionInput::WaitFor {
                title: None, url: None, host: None, port: Some(5173), timeout_ms: Some(5000),
            })
        })
        .unwrap();
        mutate(dir, |raw| add_step(raw, "setup", "Open", Some("open"))).unwrap();
        mutate(dir, |raw| {
            add_action(raw, "setup", Some("open"), Some("site"), ActionInput::OpenSite {
                title: Some("Docs".into()), url: "http://localhost:5173".into(),
            })
        })
        .unwrap();

        let data = load_project_data(dir).unwrap();
        assert_eq!(data.text_snippets[0].text, "Hi {{var:who}}");
        assert_eq!(data.project.variables[0].description.as_deref(), Some("Presenter"));
        let scripts = load_automations(dir).unwrap();
        let groups = &scripts[0].contribution_groups;
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].id, first.result.step_id);
        assert_eq!(groups[0].title, "Step 1");
        assert!(matches!(groups[1].contributions[0], AutomationContribution::OpenSite { .. }));
        assert!(check(dir).unwrap().is_valid());
    }

    #[test]
    fn edits_that_add_errors_are_refused_and_not_written() {
        let tmp = new_project();
        let error = mutate(tmp.path(), |raw| {
            add_snippet(raw, None, SnippetFields {
                title: Some("x".into()),
                text: Some("{{var:missing}}".into()),
                ..Default::default()
            })
        })
        .unwrap_err();
        let OpError::Rejected(issues) = error else { panic!("{error:?}") };
        assert_eq!(issues[0].code, "undefined-variable");
        assert!(load_project_data(tmp.path()).unwrap().text_snippets.is_empty());
    }

    #[test]
    fn existing_errors_dont_block_unrelated_edits() {
        let tmp = new_project();
        std::fs::write(
            tmp.path().join("text-snippets.json"),
            r#"[{"id":"bad","title":"B","description":"","text":"{{var:nope}}","hotkey":"","delivery":"fast-type"}]"#,
        )
        .unwrap();
        mutate(tmp.path(), |raw| set_variable(raw, "ok", "1", None)).unwrap();
        mutate(tmp.path(), |raw| remove_snippet(raw, "bad")).unwrap();
        assert!(check(tmp.path()).unwrap().is_valid());
    }

    #[test]
    fn input_errors() {
        let tmp = new_project();
        let dir = tmp.path();
        let invalid = |r: OpResult<Outcome<String>>| matches!(r, Err(OpError::Invalid(_)));
        assert!(invalid(mutate(dir, |raw| add_automation(raw, Some("../x"), "t", "", None))));
        assert!(invalid(mutate(dir, |raw| add_automation(raw, None, "t", "", Some("Ctrl")))));
        mutate(dir, |raw| add_automation(raw, Some("a"), "t", "", None)).unwrap();
        assert!(invalid(mutate(dir, |raw| add_automation(raw, Some("A"), "t", "", None))));
        assert!(matches!(
            mutate(dir, |raw| remove_step(raw, "a", "nope")),
            Err(OpError::NotFound(_))
        ));
        assert!(matches!(
            mutate(dir, |raw| set_variable(raw, "Bad", "", None)),
            Err(OpError::Invalid(_))
        ));
        assert!(matches!(
            mutate(dir, |raw| add_action(raw, "a", None, None, ActionInput::WaitFor {
                title: None, url: Some("http://x".into()), host: None, port: Some(1), timeout_ms: None
            })),
            Err(OpError::Invalid(_))
        ));
    }

    #[test]
    fn hotkeys_set_and_clear() {
        let tmp = new_project();
        let dir = tmp.path();
        mutate(dir, |raw| add_automation(raw, Some("a"), "t", "", None)).unwrap();
        mutate(dir, |raw| set_hotkey(raw, HotkeyOwnerKind::Automation, "a", "Alt+F9")).unwrap();
        assert_eq!(load_automations(dir).unwrap()[0].hotkey.as_deref(), Some("Alt+F9"));
        mutate(dir, |raw| set_hotkey(raw, HotkeyOwnerKind::Automation, "a", "")).unwrap();
        assert_eq!(load_automations(dir).unwrap()[0].hotkey, None);
    }
}
