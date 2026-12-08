//! `snipsy-cli`: create and edit Snipsy projects from scripts and AI agents.
//!
//! Never prompts, never runs anything, never touches the network or the
//! launch trust store. Exit codes: 0 ok, 2 usage, 3 invalid, 4 runtime.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{json, Value};
use snipsy_core::models::DeliveryMethod;
use snipsy_core::ops::{self, ActionInput, HotkeyOwnerKind, OpError, SnippetFields};
use snipsy_core::store::{self, RawProject, StoreError};
use snipsy_core::validate::Issue;
use snipsy_core::schema;

const EXIT_USAGE: u8 = 2;
const EXIT_INVALID: u8 = 3;
const EXIT_RUNTIME: u8 = 4;

/// The agent skill, embedded so an installed CLI can onboard an agent by itself.
const SKILL: &str = include_str!("../../../../skills/snipsy-authoring/SKILL.md");

#[derive(Parser)]
#[command(
    name = "snipsy-cli",
    version,
    about = "Create and edit Snipsy demo projects. Never prompts and never runs anything.",
    after_help = "Exit codes: 0 ok, 2 usage, 3 invalid input or project, 4 runtime error (not found, busy, I/O)."
)]
struct Cli {
    /// Project folder (the one with project.json). Defaults to the current folder.
    #[arg(long, global = true, value_name = "DIR")]
    project: Option<PathBuf>,
    /// Print one JSON object: {"ok":true,"data":...} or {"ok":false,"error":{...}}.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create, show, edit and validate the project.
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Text snippets.
    #[command(subcommand)]
    Snippet(SnippetCmd),
    /// Automations, their steps and actions.
    #[command(subcommand)]
    Automation(AutomationCmd),
    /// Project variables, used as {{var:name}} in snippets and action fields.
    #[command(subcommand)]
    Var(VarCmd),
    /// Hotkeys of snippets and automations.
    #[command(subcommand)]
    Hotkey(HotkeyCmd),
    /// Print the JSON Schema of a project file (or all of them).
    Schema {
        #[arg(value_parser = clap::builder::PossibleValuesParser::new(schema::SCHEMA_NAMES))]
        name: Option<String>,
    },
    /// Print the snipsy-authoring agent skill (SKILL.md) that explains how to use this CLI.
    Skill,
}

#[derive(Subcommand)]
enum ProjectCmd {
    /// Create an empty project. DIR defaults to --project, then the current folder.
    New {
        dir: Option<PathBuf>,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "")]
        description: String,
    },
    /// Print project.json.
    Show,
    /// Change the project's name or description.
    Set {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
    },
    /// Check the whole project. Exits 3 when it has errors.
    Validate,
}

#[derive(Clone, Copy, ValueEnum)]
enum Delivery {
    FastType,
    Paste,
}

impl From<Delivery> for DeliveryMethod {
    fn from(d: Delivery) -> Self {
        match d {
            Delivery::FastType => DeliveryMethod::FastType,
            Delivery::Paste => DeliveryMethod::Paste,
        }
    }
}

#[derive(Args)]
struct SnippetArgs {
    #[arg(long)]
    title: Option<String>,
    /// Snippet text. Supports {{var:name}}, {{cursor}}, {{date:...}} and other tokens.
    #[arg(long, conflicts_with = "text_file")]
    text: Option<String>,
    /// Read the text from a file, or from stdin with "-".
    #[arg(long, value_name = "PATH")]
    text_file: Option<PathBuf>,
    #[arg(long)]
    description: Option<String>,
    /// Accelerator, e.g. CmdOrControl+Shift+1.
    #[arg(long)]
    hotkey: Option<String>,
    #[arg(long, value_enum)]
    delivery: Option<Delivery>,
    /// Milliseconds between keystrokes (fast-type).
    #[arg(long)]
    type_delay: Option<u32>,
    /// Percent chance of a typo per character, 0-20.
    #[arg(long)]
    typo_chance: Option<u32>,
    /// Percent variation of the typing delay, 0-100.
    #[arg(long)]
    type_variation: Option<u32>,
    /// Type newlines as Shift+Enter. "--shift-enter false" turns it off.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    shift_enter: Option<bool>,
    /// Treat the text literally (no tokens). "--raw false" turns it off.
    #[arg(long, num_args = 0..=1, default_missing_value = "true")]
    raw: Option<bool>,
}

#[derive(Subcommand)]
enum SnippetCmd {
    /// Add a text snippet. Prints its ID.
    Add {
        /// ID to use instead of a fresh UUID.
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        fields: SnippetArgs,
    },
    /// List text snippets.
    List,
    /// Print one text snippet.
    Show { id: String },
    /// Change fields of a text snippet. Unset flags stay as they are.
    Update {
        id: String,
        /// Clear the hotkey.
        #[arg(long, conflicts_with = "hotkey")]
        no_hotkey: bool,
        #[command(flatten)]
        fields: SnippetArgs,
    },
    /// Remove a text snippet.
    Remove { id: String },
}

#[derive(Subcommand)]
enum AutomationCmd {
    /// Add an empty automation. Prints its ID (also its file name).
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long, default_value = "")]
        description: String,
        /// Fires the automation during a demo.
        #[arg(long)]
        hotkey: Option<String>,
    },
    /// List automations with their step and action counts.
    List,
    /// Print one automation.
    Show { id: String },
    /// Change an automation's title, description or hotkey.
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, conflicts_with = "no_hotkey")]
        hotkey: Option<String>,
        #[arg(long)]
        no_hotkey: bool,
    },
    /// Delete an automation file.
    Remove { id: String },
    /// Ordered steps of an automation.
    #[command(subcommand)]
    Step(StepCmd),
    /// Actions inside a step.
    #[command(subcommand)]
    Action(ActionCmd),
}

#[derive(Subcommand)]
enum StepCmd {
    /// Append a step. Prints its ID.
    Add {
        automation: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        id: Option<String>,
    },
    /// Remove a step and its actions.
    Remove { automation: String, step: String },
}

#[derive(Args)]
struct ActionCommon {
    /// Step to append to. Defaults to the last step ("Step 1" is made if none).
    #[arg(long)]
    step: Option<String>,
    #[arg(long)]
    id: Option<String>,
    #[arg(long)]
    title: Option<String>,
}

#[derive(Subcommand)]
enum ActionKind {
    /// Open an http(s) URL in the default browser.
    OpenSite {
        #[arg(long)]
        url: String,
        #[command(flatten)]
        common: ActionCommon,
    },
    /// Start a program. The app asks for a one-time trust review before the first run.
    LaunchApp {
        #[arg(long)]
        path: String,
        /// One argument; repeat for more.
        #[arg(long = "arg", allow_hyphen_values = true)]
        args: Vec<String>,
        #[arg(long)]
        working_dir: Option<String>,
        /// Don't start it again when it's already running.
        #[arg(long)]
        skip_if_running: bool,
        #[command(flatten)]
        common: ActionCommon,
    },
    /// Wait until a URL answers or a TCP port accepts connections.
    WaitFor {
        #[arg(long, conflicts_with_all = ["port", "host"], required_unless_present = "port")]
        url: Option<String>,
        #[arg(long)]
        port: Option<u16>,
        /// Host for --port. Defaults to localhost.
        #[arg(long, requires = "port")]
        host: Option<String>,
        #[arg(long)]
        timeout_ms: Option<u64>,
        #[command(flatten)]
        common: ActionCommon,
    },
}

#[derive(Subcommand)]
enum ActionCmd {
    /// Append an action. Prints the step and action IDs.
    Add {
        automation: String,
        #[command(subcommand)]
        kind: ActionKind,
    },
    /// Remove an action.
    Remove { automation: String, action: String },
}

#[derive(Subcommand)]
enum VarCmd {
    /// Add or change a variable.
    Set {
        name: String,
        value: String,
        #[arg(long)]
        description: Option<String>,
    },
    /// List variables.
    List,
    /// Remove a variable.
    Remove { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum OwnerKind {
    Text,
    Video,
    Automation,
}

impl From<OwnerKind> for HotkeyOwnerKind {
    fn from(k: OwnerKind) -> Self {
        match k {
            OwnerKind::Text => HotkeyOwnerKind::Text,
            OwnerKind::Video => HotkeyOwnerKind::Video,
            OwnerKind::Automation => HotkeyOwnerKind::Automation,
        }
    }
}

#[derive(Subcommand)]
enum HotkeyCmd {
    /// List every hotkey in the project.
    List,
    /// Set the hotkey of a snippet or automation.
    Set {
        kind: OwnerKind,
        id: String,
        hotkey: String,
    },
    /// Clear the hotkey of a snippet or automation.
    Clear { kind: OwnerKind, id: String },
}

// ------------------------------------------------------------------ output

struct Done {
    data: Value,
    message: String,
    warnings: Vec<Issue>,
}

struct Failure {
    code: &'static str,
    message: String,
    issues: Vec<Issue>,
    exit: u8,
    data: Option<Value>,
}

impl Failure {
    fn new(code: &'static str, exit: u8, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), issues: Vec::new(), exit, data: None }
    }
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        let code = match error {
            StoreError::NotAProject(_) => "not_a_project",
            StoreError::AlreadyAProject(_) => "already_a_project",
            StoreError::Busy(_) => "busy",
            StoreError::Io(_) => "io",
        };
        let exit = if code == "already_a_project" { EXIT_INVALID } else { EXIT_RUNTIME };
        Failure::new(code, exit, error.to_string())
    }
}

impl From<OpError> for Failure {
    fn from(error: OpError) -> Self {
        let message = error.to_string();
        match error {
            OpError::Invalid(_) => Failure::new("invalid", EXIT_INVALID, message),
            OpError::Rejected(issues) => Failure {
                issues,
                ..Failure::new("rejected", EXIT_INVALID, message)
            },
            OpError::NotFound(_) => Failure::new("not_found", EXIT_RUNTIME, message),
            OpError::Broken(_) => Failure::new("broken", EXIT_RUNTIME, message),
            OpError::Store(error) => error.into(),
        }
    }
}

type CmdResult = Result<Done, Failure>;

fn to_value(value: impl Serialize) -> Value {
    serde_json::to_value(value).expect("serializable")
}

fn issue_line(issue: &Issue) -> String {
    if issue.path.is_empty() {
        format!("{}: {}", issue.file, issue.message)
    } else {
        format!("{}: {}", issue.path, issue.message)
    }
}

fn emit(json_mode: bool, result: CmdResult) -> ExitCode {
    match result {
        Ok(done) => {
            if json_mode {
                println!("{}", json!({ "ok": true, "data": done.data }));
            } else {
                if !done.message.is_empty() {
                    println!("{}", done.message);
                }
                for warning in &done.warnings {
                    eprintln!("warning: {}", issue_line(warning));
                }
            }
            ExitCode::SUCCESS
        }
        Err(failure) => {
            if json_mode {
                let mut out = json!({
                    "ok": false,
                    "error": { "code": failure.code, "message": failure.message, "issues": failure.issues },
                });
                if let Some(data) = failure.data {
                    out["data"] = data;
                }
                println!("{out}");
            } else {
                eprintln!("error: {}", failure.message);
                for issue in &failure.issues {
                    eprintln!("  - {}", issue_line(issue));
                }
            }
            ExitCode::from(failure.exit)
        }
    }
}

// ---------------------------------------------------------------- commands

fn edited<T: Serialize>(
    dir: &Path,
    message: impl FnOnce(&T) -> String,
    edit: impl FnOnce(&mut RawProject) -> ops::OpResult<T>,
) -> CmdResult {
    let outcome = ops::mutate(dir, edit)?;
    Ok(Done {
        message: message(&outcome.result),
        warnings: outcome.warnings.clone(),
        data: to_value(outcome),
    })
}

fn read(dir: &Path) -> Result<RawProject, Failure> {
    Ok(RawProject::load(dir)?)
}

fn file(value: &store::RawFile) -> Result<&Value, Failure> {
    value
        .as_ref()
        .map_err(|e| Failure::new("broken", EXIT_RUNTIME, e.clone()))
}

fn list(value: &store::RawFile) -> Result<&Vec<Value>, Failure> {
    file(value)?
        .as_array()
        .ok_or_else(|| Failure::new("broken", EXIT_RUNTIME, "Expected a list of snippets."))
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn shown(data: Value) -> Done {
    Done {
        message: serde_json::to_string_pretty(&data).expect("JSON"),
        data,
        warnings: Vec::new(),
    }
}

fn table(data: Value, rows: Vec<String>, empty: &str) -> Done {
    Done {
        message: if rows.is_empty() { empty.to_string() } else { rows.join("\n") },
        data,
        warnings: Vec::new(),
    }
}

fn read_text(fields: &SnippetArgs) -> Result<Option<String>, Failure> {
    match (&fields.text, &fields.text_file) {
        (Some(text), _) => Ok(Some(text.clone())),
        (None, Some(path)) if path.as_os_str() == "-" => {
            let mut text = String::new();
            std::io::stdin()
                .read_to_string(&mut text)
                .map_err(|e| Failure::new("io", EXIT_RUNTIME, format!("Failed to read stdin: {e}")))?;
            Ok(Some(text))
        }
        (None, Some(path)) => std::fs::read_to_string(path).map(Some).map_err(|e| {
            Failure::new("io", EXIT_RUNTIME, format!("Failed to read {}: {e}", path.display()))
        }),
        (None, None) => Ok(None),
    }
}

fn snippet_fields(args: &SnippetArgs) -> Result<SnippetFields, Failure> {
    Ok(SnippetFields {
        title: args.title.clone(),
        description: args.description.clone(),
        text: read_text(args)?,
        hotkey: args.hotkey.clone(),
        delivery: args.delivery.map(Into::into),
        type_delay: args.type_delay,
        typo_chance: args.typo_chance,
        type_variation: args.type_variation,
        shift_enter: args.shift_enter,
        raw: args.raw,
    })
}

fn run_project(dir: &Path, cmd: ProjectCmd) -> CmdResult {
    match cmd {
        ProjectCmd::New { dir: target, name, description } => {
            let target = target.unwrap_or_else(|| dir.to_path_buf());
            if name.trim().is_empty() {
                return Err(Failure::new("invalid", EXIT_INVALID, "Project name cannot be empty."));
            }
            let data = store::create_project(&target, name.trim(), description.trim())?;
            Ok(Done {
                message: format!("Created project \"{}\" in {}", data.project.name, target.display()),
                data: json!({ "dir": target, "project": data.project }),
                warnings: Vec::new(),
            })
        }
        ProjectCmd::Show => Ok(shown(file(&read(dir)?.project)?.clone())),
        ProjectCmd::Set { name, description } => edited(
            dir,
            |_| "Updated project.".into(),
            |raw| ops::set_project(raw, name.as_deref(), description.as_deref()),
        ),
        ProjectCmd::Validate => {
            let report = ops::check(dir)?;
            let mut lines: Vec<String> = report.errors.iter().map(|i| format!("error: {}", issue_line(i))).collect();
            lines.extend(report.warnings.iter().map(|i| format!("warning: {}", issue_line(i))));
            let data = json!({ "valid": report.is_valid(), "errors": report.errors, "warnings": report.warnings });
            if report.is_valid() {
                lines.push(format!("Project is valid ({} warning(s)).", report.warnings.len()));
                Ok(Done { message: lines.join("\n"), data, warnings: Vec::new() })
            } else {
                let count = report.errors.len();
                for line in &lines {
                    eprintln!("{line}");
                }
                Err(Failure {
                    issues: report.errors,
                    data: Some(data),
                    ..Failure::new(
                        "validation_failed",
                        EXIT_INVALID,
                        format!("Project has {count} error(s)."),
                    )
                })
            }
        }
    }
}

fn run_snippet(dir: &Path, cmd: SnippetCmd) -> CmdResult {
    match cmd {
        SnippetCmd::Add { id, fields } => {
            let fields = snippet_fields(&fields)?;
            edited(dir, |id: &String| id.clone(), |raw| ops::add_snippet(raw, id.as_deref(), fields))
        }
        SnippetCmd::List => {
            let raw = read(dir)?;
            let items = list(&raw.text_snippets)?;
            let rows = items
                .iter()
                .map(|s| format!("{}\t{}\t{}", str_of(s, "id"), str_of(s, "title"), str_of(s, "hotkey")))
                .collect();
            Ok(table(Value::Array(items.clone()), rows, "No text snippets."))
        }
        SnippetCmd::Show { id } => {
            let raw = read(dir)?;
            let item = list(&raw.text_snippets)?
                .iter()
                .find(|s| str_of(s, "id") == id)
                .ok_or_else(|| Failure::new("not_found", EXIT_RUNTIME, format!("Text snippet \"{id}\" doesn't exist.")))?;
            Ok(shown(item.clone()))
        }
        SnippetCmd::Update { id, no_hotkey, fields } => {
            let mut fields = snippet_fields(&fields)?;
            if no_hotkey {
                fields.hotkey = Some(String::new());
            }
            edited(dir, |_| format!("Updated {id}."), |raw| ops::update_snippet(raw, &id, fields))
        }
        SnippetCmd::Remove { id } => edited(dir, |_| format!("Removed {id}."), |raw| ops::remove_snippet(raw, &id)),
    }
}

fn count_actions(automation: &Value) -> (usize, usize) {
    let steps = automation
        .get("contributionGroups")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let actions = steps
        .iter()
        .filter_map(|s| s.get("contributions").and_then(Value::as_array))
        .map(Vec::len)
        .sum();
    (steps.len(), actions)
}

fn run_automation(dir: &Path, cmd: AutomationCmd) -> CmdResult {
    match cmd {
        AutomationCmd::Add { title, id, description, hotkey } => edited(
            dir,
            |id: &String| id.clone(),
            |raw| ops::add_automation(raw, id.as_deref(), &title, &description, hotkey.as_deref()),
        ),
        AutomationCmd::List => {
            let raw = read(dir)?;
            let mut items = Vec::new();
            let mut rows = Vec::new();
            for (stem, value) in &raw.automations {
                match value {
                    Ok(value) => {
                        let (steps, actions) = count_actions(value);
                        let title = str_of(value, "title");
                        let hotkey = str_of(value, "hotkey");
                        rows.push(format!("{stem}\t{title}\t{hotkey}\t{steps} steps, {actions} actions"));
                        items.push(json!({ "id": stem, "title": title, "hotkey": hotkey, "steps": steps, "actions": actions }));
                    }
                    Err(error) => {
                        rows.push(format!("{stem}\t(unreadable: {error})"));
                        items.push(json!({ "id": stem, "error": error }));
                    }
                }
            }
            Ok(table(Value::Array(items), rows, "No automations."))
        }
        AutomationCmd::Show { id } => {
            let raw = read(dir)?;
            let value = raw
                .automation(&id)
                .ok_or_else(|| Failure::new("not_found", EXIT_RUNTIME, format!("Automation \"{id}\" doesn't exist.")))?;
            Ok(shown(file(value)?.clone()))
        }
        AutomationCmd::Update { id, title, description, hotkey, no_hotkey } => edited(
            dir,
            |_| format!("Updated {id}."),
            |raw| {
                ops::update_automation(raw, &id, title.as_deref(), description.as_deref())?;
                if no_hotkey {
                    ops::set_hotkey(raw, HotkeyOwnerKind::Automation, &id, "")?;
                } else if let Some(hotkey) = &hotkey {
                    ops::set_hotkey(raw, HotkeyOwnerKind::Automation, &id, hotkey)?;
                }
                Ok(())
            },
        ),
        AutomationCmd::Remove { id } => edited(dir, |_| format!("Removed {id}."), |raw| ops::remove_automation(raw, &id)),
        AutomationCmd::Step(StepCmd::Add { automation, title, id }) => edited(
            dir,
            |id: &String| id.clone(),
            |raw| ops::add_step(raw, &automation, &title, id.as_deref()),
        ),
        AutomationCmd::Step(StepCmd::Remove { automation, step }) => edited(
            dir,
            |_| format!("Removed step {step}."),
            |raw| ops::remove_step(raw, &automation, &step),
        ),
        AutomationCmd::Action(ActionCmd::Add { automation, kind }) => {
            let (common, input) = match kind {
                ActionKind::OpenSite { url, common } => {
                    let title = common.title.clone();
                    (common, ActionInput::OpenSite { title, url })
                }
                ActionKind::LaunchApp { path, args, working_dir, skip_if_running, common } => {
                    let title = common.title.clone();
                    (common, ActionInput::LaunchApp { title, path, args, working_dir, skip_if_running })
                }
                ActionKind::WaitFor { url, port, host, timeout_ms, common } => {
                    let title = common.title.clone();
                    (common, ActionInput::WaitFor { title, url, host, port, timeout_ms })
                }
            };
            edited(
                dir,
                |added: &ops::AddedAction| format!("{}\t{}", added.step_id, added.action_id),
                |raw| ops::add_action(raw, &automation, common.step.as_deref(), common.id.as_deref(), input),
            )
        }
        AutomationCmd::Action(ActionCmd::Remove { automation, action }) => edited(
            dir,
            |_| format!("Removed action {action}."),
            |raw| ops::remove_action(raw, &automation, &action),
        ),
    }
}

fn run_var(dir: &Path, cmd: VarCmd) -> CmdResult {
    match cmd {
        VarCmd::Set { name, value, description } => edited(
            dir,
            |_| format!("Set {name}."),
            |raw| ops::set_variable(raw, &name, &value, description.as_deref()),
        ),
        VarCmd::List => {
            let raw = read(dir)?;
            let variables = file(&raw.project)?
                .get("variables")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let rows = variables
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|v| format!("{}\t{}", str_of(v, "name"), str_of(v, "value")))
                .collect();
            Ok(table(variables, rows, "No variables."))
        }
        VarCmd::Remove { name } => edited(dir, |_| format!("Removed {name}."), |raw| ops::remove_variable(raw, &name)),
    }
}

fn run_hotkey(dir: &Path, cmd: HotkeyCmd) -> CmdResult {
    match cmd {
        HotkeyCmd::List => {
            let raw = read(dir)?;
            let mut items = Vec::new();
            let mut push = |kind: &str, value: &Value, id: &str| {
                let hotkey = str_of(value, "hotkey");
                if !hotkey.is_empty() {
                    items.push(json!({ "kind": kind, "id": id, "title": str_of(value, "title"), "hotkey": hotkey }));
                }
            };
            for (kind, file) in [("text", &raw.text_snippets), ("video", &raw.video_snippets)] {
                if let Ok(Value::Array(values)) = file {
                    for value in values {
                        push(kind, value, str_of(value, "id"));
                    }
                }
            }
            for (stem, value) in &raw.automations {
                if let Ok(value) = value {
                    push("automation", value, stem);
                }
            }
            let rows = items
                .iter()
                .map(|i| format!("{}\t{}\t{}\t{}", str_of(i, "hotkey"), str_of(i, "kind"), str_of(i, "id"), str_of(i, "title")))
                .collect();
            Ok(table(Value::Array(items), rows, "No hotkeys."))
        }
        HotkeyCmd::Set { kind, id, hotkey } => edited(
            dir,
            |_| format!("Set hotkey of {id}."),
            |raw| ops::set_hotkey(raw, kind.into(), &id, &hotkey),
        ),
        HotkeyCmd::Clear { kind, id } => edited(
            dir,
            |_| format!("Cleared hotkey of {id}."),
            |raw| ops::set_hotkey(raw, kind.into(), &id, ""),
        ),
    }
}

fn run(cli: Cli) -> CmdResult {
    let dir = cli.project.unwrap_or_else(|| PathBuf::from("."));
    match cli.command {
        Command::Project(cmd) => run_project(&dir, cmd),
        Command::Snippet(cmd) => run_snippet(&dir, cmd),
        Command::Automation(cmd) => run_automation(&dir, cmd),
        Command::Var(cmd) => run_var(&dir, cmd),
        Command::Hotkey(cmd) => run_hotkey(&dir, cmd),
        Command::Schema { name } => {
            let data = match name {
                Some(name) => schema::schema(&name).expect("known schema name"),
                None => schema::all_schemas(),
            };
            Ok(shown(data))
        }
        Command::Skill => Ok(Done {
            message: SKILL.trim_end().to_string(),
            data: json!({ "name": "snipsy-authoring", "markdown": SKILL }),
            warnings: Vec::new(),
        }),
    }
}

fn main() -> ExitCode {
    let json_mode = std::env::args_os().any(|a| a == "--json");
    match Cli::try_parse() {
        Ok(cli) => emit(json_mode, run(cli)),
        Err(error) => {
            use clap::error::ErrorKind;
            if matches!(error.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand)
                && !(json_mode && error.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand)
            {
                let _ = error.print();
                return if error.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand {
                    ExitCode::from(EXIT_USAGE)
                } else {
                    ExitCode::SUCCESS
                };
            }
            if json_mode {
                let message = error.render().to_string();
                let message = message.trim().trim_start_matches("error: ").lines().next().unwrap_or_default().to_string();
                println!("{}", json!({ "ok": false, "error": { "code": "usage", "message": message, "issues": [] } }));
            } else {
                let _ = error.print();
            }
            ExitCode::from(EXIT_USAGE)
        }
    }
}
