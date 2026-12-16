//! `snipsy-cli`: create and edit Snipsy projects from scripts and AI agents.
//!
//! Never prompts and never touches the launch trust store. Only `open` starts
//! anything (the Snipsy app), and only `project check --live` uses the network
//! (it probes waitFor targets). Exit codes: 0 ok, 2 usage, 3 invalid, 4 runtime.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{json, Value};
use snipsy_core::models::DeliveryMethod;
use snipsy_core::ops::{self, ActionInput, HotkeyOwnerKind, OpError, SnippetFields};
use snipsy_core::snippet_text::{parse_snippet, Segment};
use snipsy_core::spec::{self, ApplyOptions};
use snipsy_core::store::{self, ProjectLock, RawProject, StoreError};
use snipsy_core::validate::{Issue, Report};
use snipsy_core::{check, images, preview, schema};

const EXIT_USAGE: u8 = 2;
const EXIT_INVALID: u8 = 3;
const EXIT_RUNTIME: u8 = 4;

/// The agent skill, embedded so an installed CLI can onboard an agent by itself.
const SKILL: &str = include_str!("../../../../skills/snipsy-authoring/SKILL.md");

#[derive(Parser)]
#[command(
    name = "snipsy-cli",
    version,
    about = "Create and edit Snipsy demo projects. Never prompts; only `open` starts anything.",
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
    /// Images pasted by {{image:<key>}} in text snippets.
    #[command(subcommand)]
    Image(ImageCmd),
    /// Create or update the project from a spec file. Re-applying an applied spec changes nothing.
    Apply {
        /// Spec file (see `snipsy-cli schema spec`). Relative asset sources resolve from its folder.
        spec: PathBuf,
        /// Print the plan without writing anything.
        #[arg(long)]
        dry_run: bool,
        /// Also remove what the spec doesn't list (an omitted list counts as empty).
        #[arg(long)]
        prune: bool,
    },
    /// Write the project as a spec that `apply` turns back into the same project.
    Export {
        /// Write to this file instead of stdout. Asset sources are relative to its folder.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Make the running Snipsy app open (or reload) the project, starting it if needed.
    Open,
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
    /// Pre-demo check: validation, plus with --live whether launchApp programs exist
    /// on this machine and waitFor targets answer. Never launches anything.
    Check {
        #[arg(long)]
        live: bool,
    },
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
    /// Print the text a snippet delivers, tokens resolved. Never types or reads the clipboard.
    Preview {
        id: String,
        /// Preview from a spec file instead of a project.
        #[arg(long, value_name = "FILE")]
        spec: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ImageCmd {
    /// Copy a PNG or JPEG into the project's images/ folder. Prints its key.
    Add { file: PathBuf },
    /// List the project's images.
    List,
    /// Delete an image no snippet uses.
    Remove { key: String },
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
        ProjectCmd::Validate => reported(ops::check(dir)?),
        ProjectCmd::Check { live } => reported(check::check(dir, live)?),
    }
}

fn reported(report: Report) -> CmdResult {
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
            ..Failure::new("validation_failed", EXIT_INVALID, format!("Project has {count} error(s)."))
        })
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
        SnippetCmd::Preview { id, spec: spec_file } => {
            let shown = match spec_file {
                Some(path) => preview::preview_in_spec(&spec::load_spec(&path)?.0, &id),
                None => preview::preview_in_project(dir, &id),
            }
            .map_err(|e| Failure::new("invalid", EXIT_INVALID, e))?;
            for note in &shown.notes {
                eprintln!("note: {note}");
            }
            Ok(Done { message: shown.text.clone(), data: to_value(&shown), warnings: Vec::new() })
        }
    }
}

fn runtime(error: String) -> Failure {
    Failure::new("io", EXIT_RUNTIME, error)
}

fn image_users(dir: &Path, key: &str) -> Result<Vec<String>, Failure> {
    let data = store::load_project_data(dir).map_err(|e| Failure::new("broken", EXIT_RUNTIME, e))?;
    Ok(data
        .text_snippets
        .iter()
        .filter(|s| {
            parse_snippet(&s.text, s.raw.unwrap_or(false))
                .map(|segments| segments.iter().any(|seg| matches!(seg, Segment::Image(k) if k == key)))
                .unwrap_or(false)
        })
        .map(|s| s.id.clone())
        .collect())
}

fn run_image(dir: &Path, cmd: ImageCmd) -> CmdResult {
    match cmd {
        ImageCmd::Add { file } => {
            let _lock = ProjectLock::acquire(dir)?;
            let image = images::import_image_file(dir, &file).map_err(|e| Failure::new("invalid", EXIT_INVALID, e))?;
            Ok(Done { message: image.key.clone(), data: to_value(&image), warnings: Vec::new() })
        }
        ImageCmd::List => {
            let list = images::list_images(dir).map_err(runtime)?;
            let rows = list.iter().map(|i| format!("{}\t{}x{}\t{} bytes", i.key, i.width, i.height, i.bytes)).collect();
            Ok(table(to_value(&list), rows, "No images."))
        }
        ImageCmd::Remove { key } => {
            let _lock = ProjectLock::acquire(dir)?;
            let users = image_users(dir, &key)?;
            if !users.is_empty() {
                return Err(Failure::new(
                    "in_use",
                    EXIT_INVALID,
                    format!("Image \"{key}\" is used by: {}. Remove it from those snippets first.", users.join(", ")),
                ));
            }
            images::delete_image(dir, &key).map_err(|e| Failure::new("not_found", EXIT_RUNTIME, e))?;
            Ok(Done { message: format!("Removed {key}."), data: json!({ "key": key }), warnings: Vec::new() })
        }
    }
}

fn label(value: impl Serialize) -> String {
    to_value(value).as_str().unwrap_or_default().to_string()
}

fn run_apply(dir: &Path, spec_file: &Path, options: ApplyOptions) -> CmdResult {
    let (project_spec, base) = spec::load_spec(spec_file)?;
    let applied = spec::apply(dir, &project_spec, &base, options)?;
    let mut lines: Vec<String> = applied
        .changes
        .iter()
        .map(|c| format!("{} {} {}", label(c.action), label(c.kind), c.id))
        .collect();
    let verb = if applied.dry_run { "Would change" } else { "Changed" };
    lines.push(if applied.changes.is_empty() && applied.files.is_empty() {
        "Up to date; nothing to change.".to_string()
    } else {
        format!("{verb} {} item(s) in {} file(s){}.", applied.changes.len(), applied.files.len(), if applied.created { " (new project)" } else { "" })
    });
    Ok(Done { message: lines.join("\n"), warnings: applied.warnings.clone(), data: to_value(&applied) })
}

fn run_export(dir: &Path, out: Option<PathBuf>) -> CmdResult {
    let spec_dir = match &out {
        Some(path) => std::path::absolute(path)
            .map_err(|e| runtime(e.to_string()))?
            .parent()
            .map(Path::to_path_buf),
        None => std::env::current_dir().ok(),
    };
    let exported = spec::export(dir, spec_dir.as_deref()).map_err(|e| Failure::new("broken", EXIT_RUNTIME, e))?;
    let data = to_value(&exported);
    let text = serde_json::to_string_pretty(&data).expect("JSON");
    match out {
        Some(path) => {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| runtime(format!("Failed to create {}: {e}", parent.display())))?;
            }
            store::write_atomic(&path, format!("{text}\n").as_bytes())
                .map_err(|e| runtime(format!("Failed to write {}: {e}", path.display())))?;
            Ok(Done { message: format!("Wrote {}", path.display()), data: json!({ "out": path, "spec": data }), warnings: Vec::new() })
        }
        None => Ok(Done { message: text, data, warnings: Vec::new() }),
    }
}

/// Where the Snipsy app is: $SNIPSY_APP, next to this CLI (installed builds),
/// then the default per-user and per-machine install folders.
fn find_app() -> Result<PathBuf, Failure> {
    if let Some(path) = std::env::var_os("SNIPSY_APP").filter(|p| !p.is_empty()) {
        let path = PathBuf::from(path);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(Failure::new("app_not_found", EXIT_RUNTIME, format!("SNIPSY_APP points to {}, which doesn't exist.", path.display())))
        };
    }
    let exe = if cfg!(windows) { "snipsy.exe" } else { "snipsy" };
    let mut candidates = Vec::new();
    if let Some(here) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        candidates.push(here.join(exe));
    }
    for var in ["LOCALAPPDATA", "ProgramFiles"] {
        if let Some(root) = std::env::var_os(var) {
            candidates.push(PathBuf::from(root).join("Snipsy").join(exe));
        }
    }
    if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from("/Applications/Snipsy.app/Contents/MacOS/snipsy"));
    }
    candidates.into_iter().find(|p| p.is_file()).ok_or_else(|| {
        Failure::new("app_not_found", EXIT_RUNTIME, "Couldn't find the Snipsy app. Set SNIPSY_APP to its path.")
    })
}

fn run_open(dir: &Path) -> CmdResult {
    let dir = std::path::absolute(dir).map_err(|e| runtime(e.to_string()))?;
    if !dir.join("project.json").is_file() {
        return Err(StoreError::NotAProject(dir.display().to_string()).into());
    }
    let app = find_app()?;
    let mut command = std::process::Command::new(&app);
    command
        .arg(OPEN_PROJECT_ARG)
        .arg(&dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    command
        .spawn()
        .map_err(|e| runtime(format!("Failed to start {}: {e}", app.display())))?;
    Ok(Done {
        message: format!("Asked Snipsy to open {}", dir.display()),
        data: json!({ "dir": dir, "app": app }),
        warnings: Vec::new(),
    })
}

/// The app argument that opens a project; a running app receives it through
/// its single-instance handler.
const OPEN_PROJECT_ARG: &str = "--open-project";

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
        Command::Image(cmd) => run_image(&dir, cmd),
        Command::Apply { spec, dry_run, prune } => run_apply(&dir, &spec, ApplyOptions { prune, dry_run }),
        Command::Export { out } => run_export(&dir, out),
        Command::Open => run_open(&dir),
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
