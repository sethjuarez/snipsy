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

/// A valid 1x1 PNG.
const PNG: [u8; 67] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00,
    0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D,
    0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn demo_spec() -> Value {
    json!({
        "specVersion": 1,
        "project": { "name": "Spec demo", "description": "From a spec" },
        "variables": [{ "name": "site", "value": "https://example.com" }],
        "textSnippets": [
            { "id": "hello", "title": "Hello", "text": "Visit {{var:site}}{{cursor}}!", "hotkey": "CmdOrControl+Shift+1" },
            { "id": "logo", "title": "Logo", "text": "Logo: {{image:logo.png}}" }
        ],
        "automations": [{
            "id": "setup", "title": "Setup", "hotkey": "CmdOrControl+Shift+9",
            "contributionGroups": [{ "id": "open", "title": "Open", "contributions": [
                { "kind": "openSite", "id": "site", "url": "{{var:site}}" }
            ]}]
        }],
        "images": [{ "key": "logo.png", "source": "assets/logo.png" }]
    })
}

fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in std::fs::read_dir(&next).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                files.push((rel, std::fs::read(&path).unwrap()));
            }
        }
    }
    files.sort();
    files
}

fn spec_folder() -> (TempDir, std::path::PathBuf) {
    let tmp = TempDir::new().unwrap();
    std::fs::create_dir_all(tmp.path().join("assets")).unwrap();
    std::fs::write(tmp.path().join("assets/logo.png"), PNG).unwrap();
    let spec = tmp.path().join("demo.snipsy.json");
    write(tmp.path(), "demo.snipsy.json", &demo_spec());
    (tmp, spec)
}

#[test]
fn apply_creates_then_converges_and_export_round_trips() {
    let (tmp, spec) = spec_folder();
    let spec = spec.to_str().unwrap();
    let dir = tmp.path().join("project");

    let plan = ok(&dir, &["apply", spec, "--dry-run"]);
    assert_eq!(plan["created"], true);
    assert!(!dir.exists(), "a dry run writes nothing");

    let applied = ok(&dir, &["apply", spec]);
    let kinds: Vec<&str> = applied["changes"].as_array().unwrap().iter().map(|c| c["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"image") && kinds.contains(&"automation"), "{kinds:?}");
    assert_eq!(read(&dir, "project.json")["name"], "Spec demo");
    assert_eq!(std::fs::read(dir.join("images/logo.png")).unwrap(), PNG);
    ok(&dir, &["project", "validate"]);

    let before = snapshot(&dir);
    let again = ok(&dir, &["apply", spec]);
    assert_eq!(again["changes"], json!([]));
    assert_eq!(again["files"], json!([]));
    assert_eq!(snapshot(&dir), before, "re-applying changes nothing");

    let out = tmp.path().join("exported/spec.json");
    ok(&dir, &["export", "--out", out.to_str().unwrap()]);
    let copy = tmp.path().join("copy");
    ok(&copy, &["apply", out.to_str().unwrap()]);
    assert_eq!(snapshot(&copy), before, "export then apply rebuilds the same project");

    let stdout = ok(&dir, &["export"]);
    assert_eq!(stdout["specVersion"], 1);
    assert_eq!(stdout["textSnippets"].as_array().unwrap().len(), 2);
}

#[test]
fn apply_updates_prunes_and_rejects_without_writing() {
    let (tmp, spec_path) = spec_folder();
    let spec = spec_path.to_str().unwrap();
    let dir = tmp.path().join("project");
    ok(&dir, &["apply", spec]);
    ok(&dir, &["snippet", "add", "--id", "extra", "--title", "Extra", "--text", "x"]);

    let mut changed = demo_spec();
    changed["textSnippets"][0]["title"] = json!("Hi");
    write(tmp.path(), "demo.snipsy.json", &changed);
    let plan = ok(&dir, &["apply", spec, "--dry-run"]);
    assert_eq!(plan["changes"], json!([{ "action": "update", "kind": "text-snippet", "id": "hello" }]));
    let pruned = ok(&dir, &["apply", spec, "--prune"]);
    assert!(pruned["changes"].as_array().unwrap().contains(&json!({ "action": "remove", "kind": "text-snippet", "id": "extra" })));
    let titles: Vec<Value> = read(&dir, "text-snippets.json").as_array().unwrap().iter().map(|s| s["title"].clone()).collect();
    assert_eq!(titles, vec![json!("Hi"), json!("Logo")]);

    let before = snapshot(&dir);
    let mut bad = changed.clone();
    bad["textSnippets"][0]["text"] = json!("{{var:missing}}");
    bad["textSnippets"][1]["title"] = json!("Changed too");
    write(tmp.path(), "demo.snipsy.json", &bad);
    let rejected = cli(&dir, &["apply", spec]);
    assert_eq!(rejected.code, 3, "{}", rejected.stdout);
    assert_eq!(rejected.json["error"]["code"], "rejected");
    assert_eq!(snapshot(&dir), before, "an invalid spec changes nothing");

    std::fs::write(&spec_path, "{ \"specVersion\": 1, \"surprise\": true }").unwrap();
    assert_eq!(cli(&dir, &["apply", spec]).code, 3);
    assert_eq!(snapshot(&dir), before);
}

#[test]
fn preview_resolves_tokens_from_projects_and_specs() {
    let (tmp, spec_path) = spec_folder();
    let dir = tmp.path().join("project");
    let from_spec = ok(&dir, &["snippet", "preview", "hello", "--spec", spec_path.to_str().unwrap()]);
    assert_eq!(from_spec["text"], "Visit https://example.com!");
    assert_eq!(from_spec["cursorBack"], 1);
    assert!(!dir.exists(), "previewing a spec needs no project");

    ok(&dir, &["apply", spec_path.to_str().unwrap()]);
    let image = ok(&dir, &["snippet", "preview", "logo"]);
    assert_eq!(image["text"], "Logo: [image:logo.png]");
    assert_eq!(image["images"], json!(["logo.png"]));

    ok(&dir, &["snippet", "add", "--id", "clip", "--title", "Clip", "--text", "Copied: {{clipboard}}"]);
    let clip = ok(&dir, &["snippet", "preview", "clip"]);
    assert_eq!(clip["text"], "Copied: \u{27e6}clipboard\u{27e7}");
    assert_eq!(clip["notes"].as_array().unwrap().len(), 1);

    assert_eq!(cli(&dir, &["snippet", "preview", "nope"]).code, 3);
}

#[test]
fn check_live_reports_machine_problems_without_launching() {
    let (_tmp, dir) = new_project();
    ok(&dir, &["automation", "add", "--id", "setup", "--title", "Setup"]);
    ok(&dir, &["automation", "action", "add", "setup", "launch-app", "--id", "app", "--path", "C:/nope/missing-demo-app.exe"]);
    let offline = ok(&dir, &["project", "check"]);
    assert_eq!(offline["valid"], true);
    let live = cli(&dir, &["project", "check", "--live"]);
    assert_eq!(live.code, 3, "{}", live.stdout);
    assert_eq!(live.json["error"]["issues"][0]["code"], "launch-not-found");
}

#[test]
fn images_add_list_and_refuse_to_remove_used_ones() {
    let (tmp, dir) = new_project();
    let png = tmp.path().join("Brand Logo.png");
    std::fs::write(&png, PNG).unwrap();
    let added = ok(&dir, &["image", "add", png.to_str().unwrap()]);
    let key = added["key"].as_str().unwrap().to_string();
    assert!(key.ends_with(".png"), "{key}");
    let listed = ok(&dir, &["image", "list"]);
    assert_eq!(listed[0]["key"], key.as_str());
    assert_eq!(listed[0]["width"], 1);

    let text = format!("{{{{image:{key}}}}}");
    ok(&dir, &["snippet", "add", "--id", "pic", "--title", "Pic", "--text", &text]);
    let refused = cli(&dir, &["image", "remove", &key]);
    assert_eq!(refused.code, 3);
    assert_eq!(refused.json["error"]["code"], "in_use");
    ok(&dir, &["snippet", "remove", "pic"]);
    ok(&dir, &["image", "remove", &key]);
    assert_eq!(ok(&dir, &["image", "list"]), json!([]));

    let not_image = tmp.path().join("notes.png");
    std::fs::write(&not_image, "hello").unwrap();
    assert_eq!(cli(&dir, &["image", "add", not_image.to_str().unwrap()]).code, 3);
}

#[test]
fn open_needs_a_project_and_an_app() {
    let tmp = TempDir::new().unwrap();
    let empty = cli(tmp.path(), &["open"]);
    assert_eq!(empty.code, 4);
    assert_eq!(empty.json["error"]["code"], "not_a_project");

    let (_tmp, dir) = new_project();
    let out = Command::new(BIN)
        .args(["--json", "--project"])
        .arg(&dir)
        .arg("open")
        .env("SNIPSY_APP", tmp.path().join("no-such-snipsy.exe"))
        .output()
        .unwrap();
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(json["error"]["code"], "app_not_found");
}
