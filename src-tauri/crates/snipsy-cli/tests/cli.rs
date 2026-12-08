//! Runs the real `snipsy-cli` binary against temp project folders.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_snipsy-cli");

struct Run {
    code: i32,
    json: Value,
    stdout: String,
}

fn cli_in(dir: &Path, args: &[&str], stdin: Option<&str>) -> Run {
    let mut child = Command::new(BIN)
        .arg("--project")
        .arg(dir)
        .arg("--json")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn snipsy-cli");
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    } else {
        drop(child.stdin.take());
    }
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let json = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    Run { code: out.status.code().unwrap(), json, stdout }
}

fn cli(dir: &Path, args: &[&str]) -> Run {
    cli_in(dir, args, None)
}

fn ok(dir: &Path, args: &[&str]) -> Value {
    let run = cli(dir, args);
    assert_eq!(run.code, 0, "{args:?} failed: {}", run.stdout);
    assert_eq!(run.json["ok"], true);
    run.json["data"].clone()
}

fn new_project() -> (TempDir, std::path::PathBuf) {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path().join("demo");
    ok(&dir, &["project", "new", "--name", "Demo"]);
    (tmp, dir)
}

fn read(dir: &Path, name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join(name)).unwrap()).unwrap()
}

fn write(dir: &Path, name: &str, value: &Value) {
    std::fs::write(dir.join(name), serde_json::to_string_pretty(value).unwrap()).unwrap();
}

#[test]
fn exit_codes_and_envelopes() {
    let (_tmp, dir) = new_project();

    let usage = cli(&dir, &["snippet", "frobnicate"]);
    assert_eq!(usage.code, 2);
    assert_eq!(usage.json["error"]["code"], "usage");

    let invalid = cli(&dir, &["snippet", "add", "--title", "X", "--hotkey", "Shift"]);
    assert_eq!(invalid.code, 3);
    assert_eq!(invalid.json["error"]["code"], "invalid");

    let rejected = cli(&dir, &["snippet", "add", "--title", "X", "--text", "{{var:missing}}"]);
    assert_eq!(rejected.code, 3);
    assert_eq!(rejected.json["error"]["code"], "rejected");
    assert_eq!(rejected.json["error"]["issues"][0]["code"], "undefined-variable");
    assert_eq!(read(&dir, "text-snippets.json"), json!([]), "rejected edits write nothing");

    let missing = cli(&dir, &["automation", "show", "nope"]);
    assert_eq!(missing.code, 4);
    assert_eq!(missing.json["error"]["code"], "not_found");

    let tmp = TempDir::new().unwrap();
    let not_project = cli(tmp.path(), &["snippet", "list"]);
    assert_eq!(not_project.code, 4);
    assert_eq!(not_project.json["error"]["code"], "not_a_project");

    let again = cli(&dir, &["project", "new", "--name", "Again"]);
    assert_eq!(again.code, 3);
    assert_eq!(again.json["error"]["code"], "already_a_project");
}

#[test]
fn validate_exits_3_on_a_hand_broken_project() {
    let (_tmp, dir) = new_project();
    assert_eq!(ok(&dir, &["project", "validate"])["valid"], true);
    write(
        &dir,
        "text-snippets.json",
        &json!([{ "id": "a", "title": "A", "description": "", "text": "{{var:ghost}}", "hotkey": "", "delivery": "fast-type" }]),
    );
    let run = cli(&dir, &["project", "validate"]);
    assert_eq!(run.code, 3);
    assert_eq!(run.json["ok"], false);
    assert_eq!(run.json["error"]["code"], "validation_failed");
    assert_eq!(run.json["data"]["valid"], false);
    assert_eq!(run.json["error"]["issues"][0]["code"], "undefined-variable");
}

#[test]
fn a_project_built_by_the_cli_loads_in_the_app_unchanged() {
    let (_tmp, dir) = new_project();
    ok(&dir, &["var", "set", "repo", "snipsy", "--description", "Repo name"]);
    let snippet = ok(&dir, &[
        "snippet", "add", "--title", "Clone", "--text", "git clone {{var:repo}}{{cursor}}",
        "--hotkey", "CmdOrControl+Shift+1", "--delivery", "paste",
    ])["result"]
    .as_str()
    .unwrap()
    .to_string();
    ok(&dir, &["snippet", "update", &snippet, "--type-delay", "20", "--shift-enter"]);
    ok(&dir, &["automation", "add", "--title", "Start", "--id", "start", "--hotkey", "CmdOrControl+Alt+S"]);
    ok(&dir, &["automation", "step", "add", "start", "--title", "Open", "--id", "open"]);
    ok(&dir, &["automation", "step", "add", "start", "--title", "Wait", "--id", "wait"]);
    ok(&dir, &["automation", "action", "add", "start", "open-site", "--url", "https://github.com/{{var:repo}}", "--step", "open"]);
    ok(&dir, &["automation", "action", "add", "start", "launch-app", "--path", "C:\\Tools\\code.exe", "--arg", "--new-window", "--skip-if-running", "--step", "open"]);
    ok(&dir, &["automation", "action", "add", "start", "wait-for", "--port", "5173", "--timeout-ms", "5000", "--id", "port"]);

    // The app's loaders (commands.rs delegates to these).
    let data = snipsy_core::store::load_project_data(&dir).expect("app loads project");
    let automations = snipsy_core::store::load_automations(&dir).expect("app loads automations");
    assert_eq!(data.project.variables[0].name, "repo");
    assert_eq!(data.text_snippets[0].text, "git clone {{var:repo}}{{cursor}}");
    assert_eq!(data.text_snippets[0].type_delay, Some(20));
    assert_eq!(automations.len(), 1);
    let steps: Vec<_> = automations[0].contribution_groups.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(steps, ["open", "wait"], "steps keep their order");
    assert_eq!(automations[0].contribution_groups[1].contributions.len(), 1, "actions go to the last step by default");

    // Unchanged: re-serializing what the app loaded gives back the same files.
    assert_eq!(serde_json::to_value(&data.project).unwrap(), read(&dir, "project.json"));
    assert_eq!(serde_json::to_value(&data.text_snippets).unwrap(), read(&dir, "text-snippets.json"));
    assert_eq!(serde_json::to_value(&automations[0]).unwrap(), read(&dir, "automations/start.json"));
    assert_eq!(ok(&dir, &["project", "validate"])["errors"], json!([]));
}

#[test]
fn edits_keep_fields_the_cli_does_not_know() {
    let (_tmp, dir) = new_project();
    ok(&dir, &["var", "set", "who", "Seth"]);
    ok(&dir, &["snippet", "add", "--title", "Hi", "--id", "hi"]);
    ok(&dir, &["automation", "add", "--title", "A", "--id", "a"]);
    ok(&dir, &["automation", "action", "add", "a", "open-site", "--url", "https://example.com", "--id", "site"]);

    let mut project = read(&dir, "project.json");
    project["futureProject"] = json!(1);
    project["variables"][0]["futureVar"] = json!(2);
    write(&dir, "project.json", &project);
    let mut snippets = read(&dir, "text-snippets.json");
    snippets[0]["futureSnippet"] = json!(3);
    write(&dir, "text-snippets.json", &snippets);
    let mut automation = read(&dir, "automations/a.json");
    automation["futureAutomation"] = json!(4);
    automation["contributionGroups"][0]["futureStep"] = json!(5);
    automation["contributionGroups"][0]["contributions"][0]["futureAction"] = json!(6);
    write(&dir, "automations/a.json", &automation);

    ok(&dir, &["var", "set", "who", "Ana"]);
    ok(&dir, &["snippet", "update", "hi", "--text", "Hi {{var:who}}"]);
    ok(&dir, &["automation", "action", "add", "a", "wait-for", "--url", "http://localhost:3000"]);

    let project = read(&dir, "project.json");
    assert_eq!(project["futureProject"], 1);
    assert_eq!(project["variables"][0]["futureVar"], 2);
    assert_eq!(project["variables"][0]["value"], "Ana");
    assert_eq!(read(&dir, "text-snippets.json")[0]["futureSnippet"], 3);
    let automation = read(&dir, "automations/a.json");
    assert_eq!(automation["futureAutomation"], 4);
    assert_eq!(automation["contributionGroups"][0]["futureStep"], 5);
    assert_eq!(automation["contributionGroups"][0]["contributions"][0]["futureAction"], 6);
}

#[test]
fn a_broken_snippet_does_not_block_fixing_others() {
    let (_tmp, dir) = new_project();
    ok(&dir, &["snippet", "add", "--title", "Good", "--id", "good"]);
    let mut snippets = read(&dir, "text-snippets.json");
    snippets.as_array_mut().unwrap().push(json!({
        "id": "bad", "title": "Bad", "description": "", "text": "{{var:ghost}}", "hotkey": "", "delivery": "fast-type"
    }));
    write(&dir, "text-snippets.json", &snippets);

    ok(&dir, &["snippet", "remove", "good"]);
    ok(&dir, &["var", "set", "ghost", "boo"]);
    assert_eq!(ok(&dir, &["project", "validate"])["valid"], true);
}

#[test]
fn snippet_text_from_stdin_and_hotkey_duplicates_warn() {
    let (_tmp, dir) = new_project();
    let run = cli_in(&dir, &["snippet", "add", "--title", "Multi", "--text-file", "-", "--id", "m"], Some("line 1\nline 2\n"));
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert_eq!(read(&dir, "text-snippets.json")[0]["text"], "line 1\nline 2\n");

    ok(&dir, &["hotkey", "set", "text", "m", "CmdOrControl+Shift+9"]);
    ok(&dir, &["automation", "add", "--title", "A", "--id", "a"]);
    let data = ok(&dir, &["hotkey", "set", "automation", "a", "Control+Shift+9"]);
    let warnings = data["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w["code"] == "duplicate-hotkey") || cfg!(target_os = "macos"),
        "{warnings:?}"
    );
    let list = ok(&dir, &["hotkey", "list"]);
    assert_eq!(list.as_array().unwrap().len(), 2);
    ok(&dir, &["hotkey", "clear", "automation", "a"]);
    assert!(read(&dir, "automations/a.json").get("hotkey").is_none());
}

#[test]
fn launch_app_is_authored_but_never_run_or_trusted() {
    let (tmp, dir) = new_project();
    ok(&dir, &["automation", "add", "--title", "Launch", "--id", "l"]);
    let marker = tmp.path().join("ran.txt");
    let data = ok(&dir, &[
        "automation", "action", "add", "l", "launch-app", "--path", "cmd.exe",
        "--arg", "/c", "--arg", &format!("echo ran > {}", marker.display()),
    ]);
    assert_eq!(data["files"], json!(["automations/l.json"]), "only the automation file is written");
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!marker.exists(), "the CLI must never run what it authors");
    let action = &read(&dir, "automations/l.json")["contributionGroups"][0]["contributions"][0];
    assert_eq!(action["kind"], "launchApp");
    assert!(action.get("trusted").is_none());
}

#[test]
fn a_busy_project_fails_fast_with_exit_4() {
    let (_tmp, dir) = new_project();
    let _held = snipsy_core::store::ProjectLock::acquire(&dir).unwrap();
    let run = cli(&dir, &["var", "set", "x", "1"]);
    assert_eq!(run.code, 4);
    assert_eq!(run.json["error"]["code"], "busy");
}

#[test]
fn skill_prints_the_bundled_authoring_skill() {
    let skill = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/snipsy-authoring/SKILL.md"),
    )
    .unwrap();
    let tmp = TempDir::new().unwrap();
    let data = ok(tmp.path(), &["skill"]);
    assert_eq!(data["markdown"], skill.as_str());

    let out = Command::new(BIN).arg("skill").output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), skill.trim_end());
}

#[test]
fn schema_prints_json_schema_for_each_file() {
    let tmp = TempDir::new().unwrap();
    let all = ok(tmp.path(), &["schema"]);
    for name in ["project", "text-snippets", "video-snippets", "automation"] {
        assert!(all.get(name).is_some(), "missing {name}");
    }
    let automation = ok(tmp.path(), &["schema", "automation"]);
    assert!(automation.to_string().contains("contributionGroups"));
    assert!(!automation.to_string().contains("prepareAutomationIds"));
    assert_eq!(cli(tmp.path(), &["schema", "nope"]).code, 2);
}
