use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri_plugin_auditaur::IpcTraceContext;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// A snippet hotkey registration for demo mode
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetHotkey {
    pub id: String,
    pub hotkey: String,
    pub snippet_type: String,
    // Text snippet delivery data
    pub text: Option<String>,
    pub delivery: Option<String>,
    pub type_delay: Option<u32>,
    pub typo_chance: Option<u32>,
    pub type_variation: Option<u32>,
    pub shift_enter: Option<bool>,
    /// Deliver the text literally, without resolving tokens.
    #[serde(default)]
    pub raw: Option<bool>,
    // Video snippet playback data
    pub project_path: Option<String>,
    pub video_file: Option<String>,
    pub start_time: Option<f64>,
    pub end_time: Option<f64>,
    pub speed: Option<f64>,
    pub transition_actions: Option<Vec<crate::models::TransitionAction>>,
    pub target_monitor: Option<String>,
    pub end_behavior: Option<String>,
    pub hide_cursor: Option<bool>,
    pub background_color: Option<String>,
    pub click_to_play: Option<bool>,
    pub muted: Option<bool>,
    pub pause_stops: Option<Vec<crate::models::PauseStop>>,
    pub script_id: Option<String>,
}

/// A hotkey that demo mode could not arm, reported back so the UI can warn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyIssue {
    pub snippet_id: String,
    pub hotkey: String,
    /// `duplicate` (another snippet kept the combo) or `failed` (could not register).
    pub kind: String,
    pub detail: String,
}

/// State tracking for demo mode
pub struct DemoState {
    pub active: bool,
    pub registered_hotkeys: Vec<SnippetHotkey>,
}

impl Default for DemoState {
    fn default() -> Self {
        Self {
            active: false,
            registered_hotkeys: Vec::new(),
        }
    }
}

/// Managed app state
pub struct AppState {
    pub demo: Mutex<DemoState>,
}

pub fn is_demo_active(state: &AppState) -> bool {
    state
        .demo
        .lock()
        .map(|demo| demo.active)
        .unwrap_or_else(|poisoned| poisoned.into_inner().active)
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            demo: Mutex::new(DemoState::default()),
        }
    }
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(app, state))]
pub fn enter_demo_mode(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    hotkeys: Vec<SnippetHotkey>,
    keep_awake: Option<bool>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Vec<HotkeyIssue>, String> {
    let mut demo = state.demo.lock().map_err(|e| format!("Lock error: {e}"))?;

    if keep_awake.unwrap_or(false) {
        crate::keep_awake::start();
    } else {
        crate::keep_awake::stop();
    }

    // Clean up any stale registrations from a previous session
    let gs = app.global_shortcut();
    for hk in &demo.registered_hotkeys {
        let _ = gs.unregister(hk.hotkey.as_str());
    }
    crate::keyboard_hook::clear_all_hooks();

    if !demo.active {
        crate::tokens::start_demo_session();
    }
    demo.active = true;
    demo.registered_hotkeys = hotkeys.clone();

    let (unique, duplicates) = partition_duplicate_hotkeys(&hotkeys);
    let mut issues = Vec::new();
    for (dup, kept) in &duplicates {
        // Registering our own combo twice fails as "already registered", which
        // would wrongly route the duplicate to the low-level hook and hijack the
        // first snippet. The first snippet keeps the hotkey.
        tracing::warn!(
            hotkey = %dup.hotkey,
            snippet_id = %dup.id,
            kept_snippet_id = %kept.id,
            "Duplicate hotkey in project; skipping"
        );
        issues.push(HotkeyIssue {
            snippet_id: dup.id.clone(),
            hotkey: dup.hotkey.clone(),
            kind: "duplicate".into(),
            detail: kept.id.clone(),
        });
    }

    let mut registered = 0usize;
    for hk in unique {
        let result = match hotkey_action(&app, hk) {
            Some(action) => register_hotkey(&app, hk, action),
            None => Err(format!("Unknown snippet type '{}'", hk.snippet_type)),
        };
        match result {
            Ok(()) => registered += 1,
            Err(e) => {
                tracing::error!(hotkey = %hk.hotkey, snippet_id = %hk.id, error = %e, "Hotkey registration failed");
                issues.push(HotkeyIssue {
                    snippet_id: hk.id.clone(),
                    hotkey: hk.hotkey.clone(),
                    kind: "failed".into(),
                    detail: e,
                });
            }
        }
    }
    tracing::info!(
        registered,
        failed = issues.len() - duplicates.len(),
        duplicates = duplicates.len(),
        "Demo hotkeys registered"
    );

    Ok(issues)
}

/// Identity of the physical key combo, so `Ctrl+Shift+1` and
/// `CmdOrControl+Shift+1` count as the same hotkey.
fn hotkey_identity(hotkey: &str) -> String {
    hotkey
        .parse::<tauri_plugin_global_shortcut::Shortcut>()
        .map(|shortcut| shortcut.id().to_string())
        .unwrap_or_else(|_| hotkey.trim().to_lowercase())
}

/// Split hotkeys into the first owner of each combo and the later duplicates
/// (paired with the snippet that kept the combo). Empty hotkeys are dropped.
fn partition_duplicate_hotkeys(
    hotkeys: &[SnippetHotkey],
) -> (Vec<&SnippetHotkey>, Vec<(&SnippetHotkey, &SnippetHotkey)>) {
    let mut owners: std::collections::HashMap<String, &SnippetHotkey> =
        std::collections::HashMap::new();
    let mut unique = Vec::new();
    let mut duplicates = Vec::new();
    for hk in hotkeys.iter().filter(|hk| !hk.hotkey.trim().is_empty()) {
        match owners.entry(hotkey_identity(&hk.hotkey)) {
            std::collections::hash_map::Entry::Occupied(kept) => duplicates.push((hk, *kept.get())),
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(hk);
                unique.push(hk);
            }
        }
    }
    (unique, duplicates)
}

type HotkeyAction = crate::keyboard_hook::HookCallback;

/// Build the work a hotkey performs. Actions may block (fast-type), so callers
/// must run them off the main and hook threads.
fn hotkey_action(app: &tauri::AppHandle, hk: &SnippetHotkey) -> Option<HotkeyAction> {
    match hk.snippet_type.as_str() {
        "text" => {
            let text = hk.text.clone().unwrap_or_default();
            let delivery = hk
                .delivery
                .clone()
                .unwrap_or_else(|| "fast-type".to_string());
            let project_path = hk.project_path.clone();
            let (type_delay, typo_chance, type_variation, shift_enter, raw) = (
                hk.type_delay,
                hk.typo_chance,
                hk.type_variation,
                hk.shift_enter,
                hk.raw,
            );
            Some(std::sync::Arc::new(move || {
                // The shared delivery gate rejects presses while another
                // delivery runs, so keystrokes never interleave.
                if let Err(e) = crate::delivery::deliver_text(
                    text.clone(),
                    delivery.clone(),
                    type_delay,
                    typo_chance,
                    type_variation,
                    shift_enter,
                    project_path.clone(),
                    raw,
                    None,
                ) {
                    tracing::error!(error = %e, "Text hotkey delivery failed");
                }
            }))
        }
        "video" => {
            let app = app.clone();
            let hk = hk.clone();
            Some(std::sync::Arc::new(move || {
                let app = app.clone();
                let hk = hk.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::playback::play_video(
                        app,
                        hk.project_path,
                        hk.video_file.unwrap_or_default(),
                        hk.start_time.unwrap_or(0.0),
                        hk.end_time.unwrap_or(0.0),
                        hk.speed.unwrap_or(1.0),
                        hk.transition_actions,
                        hk.target_monitor,
                        hk.end_behavior,
                        hk.hide_cursor,
                        hk.background_color,
                        hk.click_to_play,
                        hk.muted,
                        hk.pause_stops,
                        None,
                    )
                    .await
                    {
                        tracing::error!(error = %e, "Video playback hotkey action failed");
                    }
                });
            }))
        }
        "automation" => {
            let project_path = hk.project_path.clone().unwrap_or_default();
            let script_id = hk.script_id.clone().unwrap_or_else(|| hk.id.clone());
            let title = format!("Automation hotkey {}", hk.hotkey);
            let app = app.clone();
            Some(std::sync::Arc::new(move || {
                let app = app.clone();
                let project_path = project_path.clone();
                let script_id = script_id.clone();
                let title = title.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    use crate::automation_runner::{report_refused, BackgroundRun, RunSource};
                    match BackgroundRun::admit(
                        &app,
                        &project_path,
                        &script_id,
                        RunSource::Hotkey,
                        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    ) {
                        Ok(run) => {
                            run.run();
                        }
                        Err(error) => {
                            tracing::error!(error = %error, "Automation hotkey action failed");
                            report_refused(&app, RunSource::Hotkey, &title, error);
                        }
                    }
                });
            }))
        }
        _ => None,
    }
}

/// Register via RegisterHotKey, falling back to the low-level hook when the
/// combo is already owned by another app.
fn register_hotkey(
    app: &tauri::AppHandle,
    hk: &SnippetHotkey,
    action: HotkeyAction,
) -> Result<(), String> {
    // Only fall back to the hook when the OS rejects a valid shortcut. The hook's
    // parser is more permissive, so a malformed value could otherwise hijack a
    // combo another snippet already owns.
    let shortcut = hk
        .hotkey
        .parse::<tauri_plugin_global_shortcut::Shortcut>()
        .map_err(|e| format!("Invalid hotkey '{}': {e}", hk.hotkey))?;
    let plugin_action = action.clone();
    let hotkey = hk.hotkey.clone();
    let result = app
        .global_shortcut()
        .on_shortcut(shortcut, move |_app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                tracing::info!(hotkey = %hotkey, "Hotkey fired");
                // The plugin calls us on the main thread while holding its own lock;
                // never block it with delivery work.
                let action = plugin_action.clone();
                std::thread::spawn(move || action());
            }
        });

    match result {
        Ok(()) => {
            tracing::info!(hotkey = %hk.hotkey, snippet_type = %hk.snippet_type, "Registered hotkey");
            Ok(())
        }
        Err(e) => {
            tracing::warn!(
                hotkey = %hk.hotkey,
                error = %e,
                "RegisterHotKey failed; falling back to low-level hook"
            );
            crate::keyboard_hook::register_hook_fallback(&hk.hotkey, action)
                .map_err(|fallback| format!("{e}; fallback: {fallback}"))
        }
    }
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(app, state))]
pub fn exit_demo_mode(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    let mut demo = state.demo.lock().map_err(|e| format!("Lock error: {e}"))?;
    demo.active = false;
    crate::tokens::end_demo_session();

    let gs = app.global_shortcut();
    for hk in &demo.registered_hotkeys {
        let _ = gs.unregister(hk.hotkey.as_str());
    }
    demo.registered_hotkeys.clear();

    crate::keyboard_hook::clear_all_hooks();
    crate::keep_awake::stop();

    Ok(())
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(state))]
pub fn is_demo_mode(
    state: tauri::State<AppState>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<bool, String> {
    let demo = state.demo.lock().map_err(|e| format!("Lock error: {e}"))?;
    Ok(demo.active)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_state_default() {
        let state = DemoState::default();
        assert!(!state.active);
        assert!(state.registered_hotkeys.is_empty());
    }

    fn automation(id: &str, hotkey: &str) -> SnippetHotkey {
        SnippetHotkey {
            id: id.into(),
            hotkey: hotkey.into(),
            snippet_type: "automation".into(),
            text: None,
            delivery: None,
            type_delay: None,
            typo_chance: None,
            type_variation: None,
            shift_enter: None,
            raw: None,
            project_path: None,
            video_file: None,
            start_time: None,
            end_time: None,
            speed: None,
            transition_actions: None,
            target_monitor: None,
            end_behavior: None,
            hide_cursor: None,
            background_color: None,
            click_to_play: None,
            muted: None,
            pause_stops: None,
            script_id: None,
        }
    }

    #[test]
    fn hotkey_issue_serializes_for_frontend() {
        let issue = HotkeyIssue {
            snippet_id: "b".into(),
            hotkey: "Ctrl+1".into(),
            kind: "duplicate".into(),
            detail: "a".into(),
        };
        assert_eq!(
            serde_json::to_value(&issue).unwrap(),
            serde_json::json!({"snippetId": "b", "hotkey": "Ctrl+1", "kind": "duplicate", "detail": "a"})
        );
    }

    #[test]
    fn duplicate_hotkeys_keep_first_owner() {
        let hotkeys = vec![
            automation("a", "CmdOrControl+Shift+1"),
            automation("b", "CmdOrControl+Shift+2"),
            automation("c", "cmdorcontrol+shift+1"),
            automation("d", ""),
        ];
        let (unique, duplicates) = partition_duplicate_hotkeys(&hotkeys);
        let ids: Vec<_> = unique.iter().map(|hk| hk.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(duplicates.len(), 1);
        assert_eq!(
            (duplicates[0].0.id.as_str(), duplicates[0].1.id.as_str()),
            ("c", "a")
        );
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn ctrl_alias_is_the_same_hotkey() {
        assert_eq!(
            hotkey_identity("Ctrl+Shift+1"),
            hotkey_identity("CmdOrControl+Shift+1")
        );
        assert_ne!(
            hotkey_identity("Ctrl+Shift+1"),
            hotkey_identity("Ctrl+Shift+2")
        );
    }

    #[test]
    fn snippet_hotkey_serialization() {
        let hotkey = SnippetHotkey {
            id: "ts-1".into(),
            hotkey: "CmdOrControl+Shift+1".into(),
            snippet_type: "text".into(),
            text: Some("hello world".into()),
            delivery: Some("fast-type".into()),
            type_delay: Some(30),
            typo_chance: Some(3),
            type_variation: Some(40),
            shift_enter: None,
            raw: None,
            project_path: None,
            video_file: None,
            start_time: None,
            end_time: None,
            speed: None,
            transition_actions: None,
            target_monitor: None,
            end_behavior: None,
            hide_cursor: None,
            background_color: None,
            click_to_play: None,
            muted: None,
            pause_stops: None,
            script_id: None,
        };
        let json = serde_json::to_string(&hotkey).unwrap();
        let deserialized: SnippetHotkey = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.id, "ts-1");
        assert_eq!(deserialized.snippet_type, "text");
        assert_eq!(deserialized.text.unwrap(), "hello world");
        assert_eq!(deserialized.typo_chance, Some(3));
        assert_eq!(deserialized.type_variation, Some(40));
    }

    #[test]
    fn text_hotkey_reads_frontend_typing_fields() {
        let hotkey: SnippetHotkey = serde_json::from_value(serde_json::json!({
            "id": "ts-1",
            "hotkey": "CmdOrControl+Shift+1",
            "snippetType": "text",
            "text": "hello",
            "delivery": "fast-type",
            "typeDelay": 20,
            "typoChance": 5,
            "typeVariation": 60,
            "shiftEnter": true
        }))
        .unwrap();
        assert_eq!(hotkey.type_delay, Some(20));
        assert_eq!(hotkey.typo_chance, Some(5));
        assert_eq!(hotkey.type_variation, Some(60));
        assert_eq!(hotkey.shift_enter, Some(true));

        let legacy: SnippetHotkey = serde_json::from_value(serde_json::json!({
            "id": "ts-2",
            "hotkey": "CmdOrControl+Shift+2",
            "snippetType": "text"
        }))
        .unwrap();
        assert_eq!((legacy.typo_chance, legacy.type_variation), (None, None));
    }

    #[test]
    fn video_hotkey_serialization() {
        let hotkey = SnippetHotkey {
            id: "vs-1".into(),
            hotkey: "CmdOrControl+Shift+2".into(),
            snippet_type: "video".into(),
            text: None,
            delivery: None,
            type_delay: None,
            typo_chance: None,
            type_variation: None,
            shift_enter: None,
            raw: None,
            project_path: Some("/path/to/project".into()),
            video_file: Some("videos/demo.mp4".into()),
            start_time: Some(5.0),
            end_time: Some(30.0),
            speed: Some(2.0),
            transition_actions: None,
            target_monitor: Some("Primary Monitor".into()),
            end_behavior: Some("freeze".into()),
            hide_cursor: Some(true),
            background_color: Some("#1e1e1e".into()),
            click_to_play: Some(false),
            muted: Some(true),
            pause_stops: Some(vec![crate::models::PauseStop {
                time: 12.5,
                label: Some("Explain output".into()),
                spotlight: None,
                zoom: None,
            }]),
            script_id: None,
        };
        let json = serde_json::to_string(&hotkey).unwrap();
        let deserialized: SnippetHotkey = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.id, "vs-1");
        assert_eq!(deserialized.snippet_type, "video");
        assert_eq!(deserialized.video_file.unwrap(), "videos/demo.mp4");
        assert_eq!(deserialized.speed.unwrap(), 2.0);
        assert_eq!(deserialized.end_behavior.unwrap(), "freeze");
        let pause_stops = deserialized.pause_stops.unwrap();
        assert_eq!(pause_stops.len(), 1);
        assert_eq!(pause_stops[0].time, 12.5);
    }
}
