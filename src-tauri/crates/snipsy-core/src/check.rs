//! Pre-demo check: everything `validate` reports, plus opt-in live checks
//! that look at this machine (are launchApp programs installed, do waitFor
//! targets answer). Live checks only look; they never launch anything.

use std::path::Path;
use std::time::Duration;

use chrono::Local;

use crate::models::{AutomationContribution, ProjectVariable};
use crate::ops::{self, OpResult};
use crate::probe;
use crate::rules;
use crate::snippet_text::parse_field;
use crate::store::{self, automation_file};
use crate::tokens::{self, Values};
use crate::validate::{Issue, Report};

/// Longest a live check waits for one waitFor target. Addresses are tried in
/// turn, and Windows takes about 2 s to report a refused one (often `::1` for
/// `localhost`), so this leaves room to reach the next one.
pub const LIVE_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

pub fn check(dir: &Path, live: bool) -> OpResult<Report> {
    let mut report = ops::check(dir)?;
    if live {
        live_checks(dir, &mut report);
    }
    Ok(report)
}

fn resolve(text: &str, variables: &[ProjectVariable]) -> Option<String> {
    let segments = parse_field(text).ok()?;
    let values = Values { variables, now: Local::now(), clipboard: None };
    let mut rng = fastrand::Rng::new();
    let mut random = |length: u32| tokens::random_string(length, &mut rng);
    tokens::resolve(&segments, &values, &mut random).ok().map(|r| r.text())
}

fn issue(code: &str, automation: &str, action: &str, message: String) -> Issue {
    let file = automation_file(automation);
    Issue {
        code: code.into(),
        key: format!("{code}|{file}|{action}|"),
        path: format!("{file} {action}"),
        file,
        message,
    }
}

/// Problems only this machine can reveal. Files that don't load are already
/// reported by validation, so they're skipped here.
fn live_checks(dir: &Path, report: &mut Report) {
    let variables = store::load_project_data(dir).map(|d| d.project.variables).unwrap_or_default();
    let Ok(mut automations) = store::load_automations(dir) else {
        return;
    };
    automations.sort_by(|a, b| a.id.cmp(&b.id));
    for automation in &automations {
        for action in automation.contribution_groups.iter().flat_map(|g| &g.contributions) {
            match action {
                AutomationContribution::LaunchApp { id, path, .. } => {
                    let Some(path) = resolve(path, &variables) else { continue };
                    if probe::find_program(dir, &path).is_none() {
                        report.errors.push(issue(
                            "launch-not-found",
                            &automation.id,
                            id,
                            format!("\"{}\" launches {path}, which isn't on this machine.", automation.title),
                        ));
                    }
                }
                AutomationContribution::WaitFor { id, target, url, host, port, timeout_ms, .. } => {
                    let url = url.as_deref().and_then(|u| resolve(u, &variables));
                    let host = host.as_deref().and_then(|h| resolve(h, &variables));
                    let Ok(checked) = rules::check_wait_target(*target, url.as_deref(), host.as_deref(), *port) else {
                        continue;
                    };
                    let timeout = Duration::from_millis(rules::wait_timeout_ms(*timeout_ms)).min(LIVE_PROBE_TIMEOUT);
                    if let Err(reason) = probe::probe_target(&checked, timeout) {
                        report.warnings.push(issue(
                            "wait-not-ready",
                            &automation.id,
                            id,
                            format!(
                                "\"{}\" waits for {checked}, which isn't answering yet ({reason}). Start it before the demo.",
                                automation.title
                            ),
                        ));
                    }
                }
                AutomationContribution::OpenSite { .. } => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{add_automation, mutate};
    use serde_json::json;

    #[test]
    fn live_checks_find_missing_programs_and_silent_ports_without_launching() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        store::create_project(dir, "Demo", "").unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap().port();
        let closed = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        mutate(dir, |raw| {
            add_automation(raw, Some("setup"), "Setup", "", None)?;
            raw.automation_fields("setup").unwrap().insert(
                "contributionGroups".into(),
                json!([{"id": "g", "title": "G", "contributions": [
                    {"kind": "launchApp", "id": "missing", "path": "C:/nope/definitely-missing.exe"},
                    {"kind": "waitFor", "id": "up", "target": "port", "port": open},
                    {"kind": "waitFor", "id": "down", "target": "port", "port": closed, "timeoutMs": 60000}
                ]}]),
            );
            Ok(())
        })
        .unwrap();

        let offline = check(dir, false).unwrap();
        assert!(offline.errors.iter().all(|i| i.code != "launch-not-found"));
        let live = check(dir, true).unwrap();
        let codes: Vec<(&str, &str)> = live
            .errors
            .iter()
            .chain(&live.warnings)
            .map(|i| (i.code.as_str(), i.key.split('|').nth(2).unwrap()))
            .collect();
        assert!(codes.contains(&("launch-not-found", "missing")), "{codes:?}");
        assert!(codes.contains(&("wait-not-ready", "down")), "{codes:?}");
        assert!(!codes.contains(&("wait-not-ready", "up")), "{codes:?}");
        drop(listener);
    }
}
