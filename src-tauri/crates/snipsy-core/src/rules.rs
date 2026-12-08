//! Rules the app and the CLI both enforce. Keep messages user-facing: the app
//! shows them in toasts and run errors, the CLI prints them.

use std::collections::HashSet;
use std::str::FromStr;

use crate::models::{ProjectVariable, WaitForTarget};

const MAX_IMAGE_KEY_LEN: usize = 128;
const MAX_ENTITY_ID_LEN: usize = 128;

pub const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;
pub const MIN_WAIT_TIMEOUT_MS: u64 = 1_000;
pub const MAX_WAIT_TIMEOUT_MS: u64 = 600_000;

/// Whether `key` is a valid image file name: `[a-z0-9][a-z0-9-]*` followed by
/// `.png`, `.jpg`, or `.jpeg`, and not a reserved Windows device name.
pub fn is_image_key(key: &str) -> bool {
    if key.len() > MAX_IMAGE_KEY_LEN {
        return false;
    }
    let Some((stem, extension)) = key.rsplit_once('.') else {
        return false;
    };
    matches!(extension, "png" | "jpg" | "jpeg")
        && stem
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !is_reserved_windows_name(stem)
}

/// Device names Windows won't use as file names, compared on a lowercase stem.
pub fn is_reserved_windows_name(stem: &str) -> bool {
    matches!(stem, "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Automation IDs name files in `automations/`, so they can't hold path parts.
pub fn is_safe_automation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ENTITY_ID_LEN
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Checks an ID a caller chose for a new snippet, automation, step or action.
/// Stricter than what loads: it must also be safe as a file name everywhere.
pub fn check_new_id(id: &str) -> Result<(), String> {
    if !is_safe_automation_id(id) {
        return Err(format!(
            "Invalid ID \"{id}\": use 1-128 letters, digits, - and _."
        ));
    }
    if is_reserved_windows_name(&id.to_ascii_lowercase()) {
        return Err(format!("\"{id}\" is reserved on Windows; pick another ID."));
    }
    Ok(())
}

pub fn validate_variables(variables: &[ProjectVariable]) -> Result<(), String> {
    match variable_problems(variables).into_iter().next() {
        Some((_, problem)) => Err(problem),
        None => Ok(()),
    }
}

/// Every problem with a variable list, in order, with the name it is about.
pub fn variable_problems(variables: &[ProjectVariable]) -> Vec<(String, String)> {
    let mut problems = Vec::new();
    let mut seen = HashSet::new();
    for variable in variables {
        if !crate::snippet_text::is_variable_name(&variable.name) {
            problems.push((
                variable.name.clone(),
                format!(
                    "Invalid variable name \"{}\": use a-z, 0-9, - and _, starting with a letter or digit.",
                    variable.name
                ),
            ));
        } else if !seen.insert(variable.name.as_str()) {
            problems.push((variable.name.clone(), format!("Variable \"{}\" is defined twice.", variable.name)));
        }
    }
    problems
}

pub fn validate_site_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Open site contributions require an http:// or https:// URL.".into());
    }
    if trimmed.chars().any(char::is_control) || trimmed.contains('"') {
        return Err("Open site URL contains unsupported characters.".into());
    }
    Ok(())
}

/// A checked wait target, before any timeout is applied.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CheckedWaitTarget {
    Url { url: String },
    Port { host: String, port: u16 },
}

impl std::fmt::Display for CheckedWaitTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Url { url } => write!(f, "{url}"),
            Self::Port { host, port } => write!(f, "port {host}:{port}"),
        }
    }
}

/// Checks a Wait for action's resolved fields. The host defaults to localhost.
pub fn check_wait_target(
    target: WaitForTarget,
    url: Option<&str>,
    host: Option<&str>,
    port: Option<u16>,
) -> Result<CheckedWaitTarget, String> {
    match target {
        WaitForTarget::Url => {
            let url = url.unwrap_or("").trim();
            let parsed_ok = url::Url::parse(url)
                .map(|parsed| {
                    matches!(parsed.scheme(), "http" | "https")
                        && parsed.host_str().is_some_and(|host| !host.is_empty())
                })
                .unwrap_or(false);
            if !(url.starts_with("http://") || url.starts_with("https://"))
                || url.chars().any(char::is_control)
                || !parsed_ok
            {
                return Err("Wait for URL needs an http:// or https:// address.".into());
            }
            Ok(CheckedWaitTarget::Url { url: url.into() })
        }
        WaitForTarget::Port => {
            let host = host
                .map(str::trim)
                .filter(|h| !h.is_empty())
                .unwrap_or("localhost");
            if host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '/')
            {
                return Err(format!("\"{host}\" isn't a host name."));
            }
            let port = port
                .filter(|port| *port != 0)
                .ok_or("Wait for port needs a port number from 1 to 65535.")?;
            Ok(CheckedWaitTarget::Port {
                host: host.into(),
                port,
            })
        }
    }
}

/// The timeout a Wait for action runs with; out-of-range values are clamped.
pub fn wait_timeout_ms(timeout_ms: Option<u64>) -> u64 {
    timeout_ms
        .unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)
        .clamp(MIN_WAIT_TIMEOUT_MS, MAX_WAIT_TIMEOUT_MS)
}

/// Checks a Launch app action's fields that don't depend on this machine.
pub fn check_launch_fields(path: &str, args: &[String]) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("Launch app needs a program.".into());
    }
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("Arguments can't contain NUL characters.".into());
    }
    Ok(())
}

// Modifier names accepted by the hotkey parser, as in `src/utils/hotkeys.ts`.
const MODIFIER_NAMES: [&str; 13] = [
    "cmdorcontrol",
    "commandorcontrol",
    "cmdorctrl",
    "commandorctrl",
    "control",
    "ctrl",
    "command",
    "cmd",
    "meta",
    "super",
    "shift",
    "alt",
    "option",
];

fn is_modifier_name(part: &str) -> bool {
    MODIFIER_NAMES.contains(&part.to_ascii_lowercase().as_str())
}

/// The shape the hotkey capture widget enforces: at least one modifier and
/// exactly one key. Mirrors `validateHotkey` in `src/utils/hotkeys.ts`; both
/// are checked against `tests/fixtures/hotkeys.json`.
pub fn hotkey_shape_ok(hotkey: &str) -> bool {
    let parts: Vec<&str> = hotkey
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    let has_modifier = parts.iter().any(|part| is_modifier_name(part));
    let keys = parts.iter().filter(|part| !is_modifier_name(part)).count();
    has_modifier && keys == 1
}

/// Parses a non-empty hotkey the way demo mode registers it.
pub fn parse_hotkey(hotkey: &str) -> Result<global_hotkey::hotkey::HotKey, String> {
    let invalid = || {
        format!(
            "Invalid hotkey \"{hotkey}\": use at least one modifier plus exactly one key, like CmdOrControl+Shift+1."
        )
    };
    if !hotkey_shape_ok(hotkey) {
        return Err(invalid());
    }
    global_hotkey::hotkey::HotKey::from_str(hotkey).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct HotkeyCase {
        hotkey: String,
        valid: bool,
    }

    #[test]
    fn hotkey_shape_matches_shared_fixture() {
        let cases: Vec<HotkeyCase> =
            serde_json::from_str(include_str!("../../../../tests/fixtures/hotkeys.json")).unwrap();
        assert!(cases.len() > 5);
        for case in cases {
            assert_eq!(hotkey_shape_ok(&case.hotkey), case.valid, "{}", case.hotkey);
            assert_eq!(parse_hotkey(&case.hotkey).is_ok(), case.valid, "{}", case.hotkey);
        }
    }

    #[test]
    fn equivalent_hotkeys_parse_equal() {
        assert_eq!(
            parse_hotkey("Ctrl+Shift+1").unwrap(),
            parse_hotkey("shift+control+1").unwrap()
        );
    }

    #[test]
    fn new_ids_must_be_file_safe_and_not_reserved() {
        assert!(check_new_id("setup-demo_1").is_ok());
        assert!(check_new_id("../x").is_err());
        assert!(check_new_id("").is_err());
        assert!(check_new_id("CON").unwrap_err().contains("reserved"));
        assert!(check_new_id("com1").is_err());
    }

    #[test]
    fn wait_targets_match_runner_rules() {
        assert_eq!(
            check_wait_target(WaitForTarget::Port, None, Some(" "), Some(5432)).unwrap(),
            CheckedWaitTarget::Port {
                host: "localhost".into(),
                port: 5432
            }
        );
        assert!(check_wait_target(WaitForTarget::Port, None, Some("a b"), Some(1)).is_err());
        assert!(check_wait_target(WaitForTarget::Port, None, None, Some(0)).is_err());
        assert!(check_wait_target(WaitForTarget::Url, Some("ftp://x"), None, None).is_err());
        assert!(check_wait_target(WaitForTarget::Url, Some("http://"), None, None).is_err());
        assert!(
            check_wait_target(WaitForTarget::Url, Some("http://localhost:5173"), None, None)
                .is_ok()
        );
        assert_eq!(wait_timeout_ms(Some(1)), MIN_WAIT_TIMEOUT_MS);
        assert_eq!(wait_timeout_ms(None), DEFAULT_WAIT_TIMEOUT_MS);
    }

    #[test]
    fn variable_problems_lists_each_problem() {
        let var = |name: &str| ProjectVariable {
            name: name.into(),
            value: String::new(),
            description: None,
        };
        let problems = variable_problems(&[var("ok"), var("Bad"), var("ok")]);
        assert_eq!(problems.len(), 2);
        assert_eq!(problems[0].0, "Bad");
        assert!(problems[0].1.contains("Invalid variable name"));
        assert_eq!(problems[1].0, "ok");
        assert!(problems[1].1.contains("defined twice"));
    }
}
