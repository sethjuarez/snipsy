use std::path::PathBuf;
use std::process::Command;

use crate::models::{AutomationContribution, ProjectVariable, Script};
use crate::snippet_text::{self, Segment};
use crate::tokens;

fn automation_file(project_path: &str, script_id: &str) -> PathBuf {
    PathBuf::from(project_path)
        .join("automations")
        .join(format!("{}.json", script_id))
}

pub fn load_automation(project_path: &str, script_id: &str) -> Result<Script, String> {
    let script_file = automation_file(project_path, script_id);
    let content = std::fs::read_to_string(&script_file)
        .map_err(|e| format!("Failed to read automation: {}", e))?;
    serde_json::from_str(&content).map_err(|e| format!("Failed to parse automation: {}", e))
}

/// Dedupes sites within one run; called on resolved URLs, so a templated and a
/// literal URL that land on the same page open once. Other actions always run.
pub fn idempotency_key(contribution: &AutomationContribution) -> Option<String> {
    match contribution {
        AutomationContribution::OpenSite { id, url, .. } => {
            let url = url.trim();
            Some(if url.is_empty() {
                id.clone()
            } else {
                format!("openSite:{url}")
            })
        }
        AutomationContribution::LaunchApp { .. } | AutomationContribution::WaitFor { .. } => None,
    }
}

pub fn contribution_label(contribution: &AutomationContribution) -> String {
    if let Some(title) = contribution
        .title()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return title.to_string();
    }
    match contribution {
        AutomationContribution::OpenSite { url, .. } => url.trim().to_string(),
        AutomationContribution::LaunchApp { path, .. } => {
            let name = std::path::Path::new(path.trim())
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.trim().to_string());
            format!("Launch {name}")
        }
        AutomationContribution::WaitFor {
            target,
            url,
            host,
            port,
            ..
        } => match target {
            crate::models::WaitForTarget::Url => {
                format!("Wait for {}", url.as_deref().unwrap_or("").trim())
            }
            crate::models::WaitForTarget::Port => format!(
                "Wait for port {}:{}",
                host.as_deref()
                    .map(str::trim)
                    .filter(|h| !h.is_empty())
                    .unwrap_or("localhost"),
                port.map(|p| p.to_string()).unwrap_or_default()
            ),
        },
    }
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

pub fn open_site(url: &str) -> Result<(), String> {
    validate_site_url(url)?;
    let url = url.trim();
    #[cfg(target_os = "windows")]
    open_site_windows(url)?;
    #[cfg(target_os = "macos")]
    Command::new("open")
        .arg(url)
        .spawn()
        .map_err(|e| format!("open site error: {}", e))?;
    #[cfg(target_os = "linux")]
    Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map_err(|e| format!("open site error: {}", e))?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn open_site_windows(url: &str) -> Result<(), String> {
    match default_browser_command(url) {
        Ok((program, args)) => {
            Command::new(&program)
                .args(&args)
                .spawn()
                .map_err(|e| format!("open site error: failed to launch default browser: {}", e))?;
            tracing::info!(
                url,
                browser = %program,
                "Launched open site URL in default browser"
            );
            Ok(())
        }
        Err(error) => {
            tracing::warn!(
                url,
                error = %error,
                "Falling back to Windows shell for open site URL"
            );
            shell_execute_url(url)
        }
    }
}

#[cfg(target_os = "windows")]
fn shell_execute_url(url: &str) -> Result<(), String> {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let target = HSTRING::from(url);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    if result.0 as isize <= 32 {
        return Err(format!(
            "open site error: ShellExecuteW failed with code {:?}",
            result.0
        ));
    }

    tracing::info!(url, shell_result = ?result.0, "Windows shell accepted open site URL");
    Ok(())
}

#[cfg(target_os = "windows")]
fn default_browser_command(url: &str) -> Result<(String, Vec<String>), String> {
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let user_choice = hkcu
        .open_subkey(
            r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        )
        .map_err(|e| format!("failed to read default HTTPS association: {}", e))?;
    let prog_id: String = user_choice
        .get_value("ProgId")
        .map_err(|e| format!("failed to read default HTTPS ProgId: {}", e))?;

    let classes_root = RegKey::predef(HKEY_CLASSES_ROOT);
    let command_key = classes_root
        .open_subkey(format!(r"{}\shell\open\command", prog_id))
        .map_err(|e| format!("failed to read browser command for {}: {}", prog_id, e))?;
    let command_template: String = command_key.get_value("").map_err(|e| {
        format!(
            "failed to read browser command value for {}: {}",
            prog_id, e
        )
    })?;

    command_from_template(&command_template, url)
}

#[cfg(target_os = "windows")]
fn command_from_template(
    command_template: &str,
    url: &str,
) -> Result<(String, Vec<String>), String> {
    let mut parts = split_windows_command_line(command_template);
    if parts.is_empty() {
        return Err("default browser command is empty".into());
    }

    let program = parts.remove(0);
    let mut replaced_url = false;
    let mut args = Vec::new();
    for arg in parts {
        let mut replaced = arg;
        for placeholder in ["%1", "%L", "%l", "%u", "%U"] {
            if replaced.contains(placeholder) {
                replaced = replaced.replace(placeholder, url);
                replaced_url = true;
            }
        }

        if !replaced.trim().is_empty() {
            args.push(replaced);
        }
    }

    if !replaced_url {
        args.push(url.to_string());
    }

    Ok((program, args))
}

#[cfg(target_os = "windows")]
fn split_windows_command_line(command: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in command.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ch if ch.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }

    if !current.is_empty() {
        parts.push(current);
    }

    parts
}

/// Fills in `{{var:...}}`, date, time and random tokens in every action's text
/// fields (titles, URLs, paths, arguments, folders, hosts), then checks each
/// resolved Open site URL, so a missing variable or a value that isn't an
/// http(s) URL fails the run before anything happens. Values go in literally;
/// they are never parsed again. Variables load once, and only when a field
/// uses one.
pub fn resolve_script(
    mut script: Script,
    load_variables: impl FnOnce() -> Result<Vec<ProjectVariable>, String>,
    now: chrono::DateTime<chrono::Local>,
    random: &mut impl FnMut(u32) -> String,
) -> Result<Script, String> {
    let mut parsed = Vec::new();
    for (group_index, group) in script.contribution_groups.iter_mut().enumerate() {
        for (index, contribution) in group.contributions.iter_mut().enumerate() {
            let place = format!("Step {} action {}", group_index + 1, index + 1);
            for (field, text) in contribution.text_fields_mut() {
                let segments = snippet_text::parse_field(text)
                    .map_err(|error| format!("{place} {field}: {error}"))?;
                parsed.push((format!("{place} {field}"), segments));
            }
        }
    }

    let uses_variables = parsed.iter().any(|(_, segments)| {
        segments
            .iter()
            .any(|segment| matches!(segment, Segment::Var(_)))
    });
    let variables = if uses_variables {
        load_variables()?
    } else {
        Vec::new()
    };
    let values = tokens::Values {
        variables: &variables,
        now,
        clipboard: None,
    };

    let mut parsed = parsed.into_iter();
    for (group_index, group) in script.contribution_groups.iter_mut().enumerate() {
        for (index, contribution) in group.contributions.iter_mut().enumerate() {
            for (_, text) in contribution.text_fields_mut() {
                let (place, segments) = parsed.next().expect("one parse per field");
                *text = tokens::resolve(&segments, &values, random)
                    .map_err(|error| format!("{place}: {error}"))?
                    .text();
            }
            if let AutomationContribution::OpenSite { url, .. } = contribution {
                validate_site_url(url).map_err(|error| {
                    format!("Step {} action {}: {error}", group_index + 1, index + 1)
                })?;
            }
        }
    }
    Ok(script)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str, title: Option<&str>) -> AutomationContribution {
        AutomationContribution::OpenSite {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.map(Into::into),
            url: url.into(),
        }
    }

    fn script_with(contributions: Vec<AutomationContribution>) -> Script {
        Script {
            id: "automation-1".into(),
            title: "Demo".into(),
            description: "".into(),
            hotkey: None,
            contribution_groups: vec![crate::models::AutomationContributionGroup {
                id: "group-1".into(),
                title: "Setup".into(),
                contributions,
            }],
            stream_deck_icon: None,
        }
    }

    fn variable(name: &str, value: &str) -> ProjectVariable {
        ProjectVariable {
            name: name.into(),
            value: value.into(),
            description: None,
        }
    }

    fn urls(script: &Script) -> Vec<String> {
        script.contribution_groups[0]
            .contributions
            .iter()
            .map(|c| match c {
                AutomationContribution::OpenSite { url, .. } => url.clone(),
                _ => unreachable!(),
            })
            .collect()
    }

    fn resolve_with(script: Script, variables: Vec<ProjectVariable>) -> Result<Script, String> {
        let mut random = |n: u32| "r".repeat(n as usize);
        resolve_script(script, || Ok(variables), chrono::Local::now(), &mut random)
    }

    #[test]
    fn resolves_variables_in_urls_and_titles_literally() {
        let script = script_with(vec![site(
            "https://{{var:host}}/?q={{var:query}}&id={{random:3}}",
            Some("Open {{var:host}}"),
        )]);
        let resolved = resolve_with(
            script,
            vec![
                variable("host", "contoso.example.com"),
                variable("query", "{{cursor}}"),
            ],
        )
        .unwrap();
        assert_eq!(
            urls(&resolved),
            ["https://contoso.example.com/?q={{cursor}}&id=rrr"]
        );
        assert_eq!(
            resolved.contribution_groups[0].contributions[0].title(),
            Some("Open contoso.example.com")
        );
    }

    #[test]
    fn variable_that_makes_a_non_http_url_fails_the_whole_run() {
        let script = script_with(vec![
            site("https://snipsy.dev", None),
            site("{{var:target}}", None),
        ]);
        assert_eq!(
            resolve_with(script, vec![variable("target", "file:///C:/secret.txt")]).unwrap_err(),
            "Step 1 action 2: Open site contributions require an http:// or https:// URL."
        );
    }

    #[test]
    fn missing_variable_fails_before_any_site_opens() {
        let script = script_with(vec![
            site("https://snipsy.dev", None),
            site("https://{{var:host}}/", None),
        ]);
        assert_eq!(
            resolve_with(script, vec![]).unwrap_err(),
            "Step 1 action 2 URL: Undefined variable: host. Add it in Setup → Variables."
        );
    }

    #[test]
    fn snippet_only_tokens_are_rejected_in_fields() {
        let script = script_with(vec![site("https://snipsy.dev", Some("{{clipboard}}"))]);
        assert_eq!(
            resolve_with(script, vec![]).unwrap_err(),
            "Step 1 action 1 title: {{clipboard}} only works in snippet text."
        );
    }

    #[test]
    fn literal_urls_never_read_variables() {
        let script = script_with(vec![site("https://snipsy.dev", None)]);
        let mut random = |_| String::new();
        let resolved = resolve_script(
            script,
            || Err("should not load".into()),
            chrono::Local::now(),
            &mut random,
        )
        .unwrap();
        assert_eq!(urls(&resolved), ["https://snipsy.dev"]);
    }

    #[test]
    fn resolved_urls_share_one_idempotency_key() {
        let script = script_with(vec![
            site("https://{{var:host}}/", None),
            site("https://contoso.example.com/", None),
        ]);
        let resolved = resolve_with(script, vec![variable("host", "contoso.example.com")]).unwrap();
        let keys: Vec<Option<String>> = resolved.contribution_groups[0]
            .contributions
            .iter()
            .map(idempotency_key)
            .collect();
        assert_eq!(keys[0], keys[1]);
        assert_eq!(
            keys[0].as_deref(),
            Some("openSite:https://contoso.example.com/")
        );
    }

    #[test]
    fn rejects_non_http_open_site_urls() {
        assert!(validate_site_url("file:///tmp/demo").is_err());
        assert!(validate_site_url("https://snipsy.dev").is_ok());
    }

    #[test]
    fn duplicate_contribution_keys_are_idempotent_per_run() {
        let script = Script {
            id: "automation-1".into(),
            title: "Demo".into(),
            description: "".into(),
            hotkey: None,
            contribution_groups: vec![crate::models::AutomationContributionGroup {
                id: "group-1".into(),
                title: "Setup".into(),
                contributions: vec![
                    AutomationContribution::OpenSite {
                        id: "site-1".into(),
                        title: None,
                        url: "https://snipsy.dev".into(),
                    },
                    AutomationContribution::OpenSite {
                        id: "site-2".into(),
                        title: None,
                        url: " https://snipsy.dev ".into(),
                    },
                    AutomationContribution::OpenSite {
                        id: "site-3".into(),
                        title: None,
                        url: "  ".into(),
                    },
                ],
            }],
            stream_deck_icon: None,
        };

        let keys = script.contribution_groups[0]
            .contributions
            .iter()
            .map(idempotency_key)
            .collect::<Vec<_>>();

        assert_eq!(
            keys,
            vec![
                Some("openSite:https://snipsy.dev".to_string()),
                Some("openSite:https://snipsy.dev".to_string()),
                Some("site-3".to_string())
            ]
        );
    }

    #[test]
    fn default_idempotency_key_preserves_url_case() {
        let first = AutomationContribution::OpenSite {
            id: "site-1".into(),
            title: None,
            url: "https://example.com/Path".into(),
        };
        let second = AutomationContribution::OpenSite {
            id: "site-2".into(),
            title: None,
            url: "https://example.com/path".into(),
        };

        assert_ne!(idempotency_key(&first), idempotency_key(&second));
    }

    #[test]
    fn resolves_tokens_in_launch_and_wait_fields() {
        let script = script_with(vec![
            AutomationContribution::LaunchApp {
                id: "l".into(),
                title: None,
                path: "{{var:tool}}".into(),
                args: vec!["--open".into(), "{{var:host}}".into()],
                working_dir: Some("{{var:dir}}".into()),
                skip_if_running: false,
            },
            AutomationContribution::WaitFor {
                id: "w".into(),
                title: None,
                target: crate::models::WaitForTarget::Url,
                url: Some("http://{{var:host}}/".into()),
                host: None,
                port: None,
                timeout_ms: None,
            },
        ]);
        let resolved = resolve_with(
            script,
            vec![
                variable("tool", "C:\\Tools\\app.exe"),
                variable("host", "localhost:5173"),
                variable("dir", "src"),
            ],
        )
        .unwrap();
        let contributions = &resolved.contribution_groups[0].contributions;
        assert!(matches!(
            &contributions[0],
            AutomationContribution::LaunchApp { path, args, working_dir: Some(dir), .. }
                if path == "C:\\Tools\\app.exe" && args[1] == "localhost:5173" && dir == "src"
        ));
        assert!(matches!(
            &contributions[1],
            AutomationContribution::WaitFor { url: Some(url), .. } if url == "http://localhost:5173/"
        ));
    }

    #[test]
    fn missing_variable_in_an_argument_names_the_argument() {
        let script = script_with(vec![AutomationContribution::LaunchApp {
            id: "l".into(),
            title: None,
            path: "app".into(),
            args: vec!["a".into(), "{{var:nope}}".into()],
            working_dir: None,
            skip_if_running: false,
        }]);
        assert_eq!(
            resolve_with(script, vec![]).unwrap_err(),
            "Step 1 action 1 argument 2: Undefined variable: nope. Add it in Setup → Variables."
        );
    }

    #[test]
    fn labels_fall_back_to_what_the_action_does() {
        let port = AutomationContribution::WaitFor {
            id: "w".into(),
            title: None,
            target: crate::models::WaitForTarget::Port,
            url: None,
            host: None,
            port: Some(5432),
            timeout_ms: None,
        };
        let launch = AutomationContribution::LaunchApp {
            id: "l".into(),
            title: Some("  ".into()),
            path: "tools/code".into(),
            args: vec![],
            working_dir: None,
            skip_if_running: false,
        };
        assert_eq!(contribution_label(&port), "Wait for port localhost:5432");
        assert_eq!(contribution_label(&launch), "Launch code");
        assert_eq!(idempotency_key(&port), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn default_browser_command_preserves_query_string_as_one_argument() {
        let url =
            "https://teams.microsoft.com/v2/l/chat/0/0?tenantId=tenant&users=contracts@caldova.com";
        let (program, args) = command_from_template(
            r#""C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe" --single-argument "%1""#,
            url,
        )
        .unwrap();

        assert_eq!(
            program,
            r#"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"#
        );
        assert_eq!(args, vec!["--single-argument", url]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn default_browser_command_appends_url_without_placeholder() {
        let (program, args) = command_from_template(
            r#""C:\Browser\browser.exe" --new-tab"#,
            "https://snipsy.dev",
        )
        .unwrap();

        assert_eq!(program, r#"C:\Browser\browser.exe"#);
        assert_eq!(args, vec!["--new-tab", "https://snipsy.dev"]);
    }
}
