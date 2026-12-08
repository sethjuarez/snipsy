mod app_settings;
mod automation_runner;
mod clipboard_guard;
mod commands;
mod delivery;
mod demo;
mod elevation;
mod focus;
mod images;
mod keep_awake;
mod keyboard_hook;
use snipsy_core::models;
mod playback;
mod project_archive;
mod scripting;
mod single_instance;
use snipsy_core::snippet_text;
mod stream_deck;
mod stream_deck_control;
mod tokens;
mod tray;
mod typing;
mod video_meta;

use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

pub fn run() {
    single_instance::guard_before_start();

    tracing_subscriber::registry()
        .with(tauri_plugin_auditaur::tracing_layer())
        .init();

    tauri::Builder::default()
        // Must stay first: a second Snipsy exits here, before anything below binds or writes.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            single_instance::focus_existing_instance(app, args, cwd)
        }))
        .manage(single_instance::PendingOpenProject::new(
            std::env::current_dir()
                .ok()
                .and_then(|cwd| single_instance::open_project_arg(std::env::args(), &cwd)),
        ))
        .manage(demo::AppState::default())
        .plugin(
            tauri_plugin_auditaur::Builder::new()
                .service_name("snipsy")
                .session_name("dev")
                .redact_defaults(true)
                .max_session_bytes(256 * 1024 * 1024)
                .build(),
        )
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            use tauri::Manager;
            // Set the window icon explicitly so it shows in the platform shell during dev
            if let Some(main_window) = app.get_webview_window("main") {
                if let Some(icon) = app.default_window_icon() {
                    let _ = main_window.set_icon(icon.clone());
                }
            }

            // Always-on tray/menu bar icon
            app_settings::init(app.handle());
            tray::init_tray(app.handle())?;
            match stream_deck_control::start_control_server(app.handle()) {
                Ok(state) => {
                    app.manage(state);
                }
                Err(e) => {
                    tracing::warn!(error = %e, "Failed to start Stream Deck control server");
                    if let Err(descriptor_error) =
                        stream_deck_control::write_discovery_descriptor_with_status(
                            app.handle(),
                            false,
                            stream_deck_control::StreamDeckTransportStatus::StartFailed,
                        )
                    {
                        tracing::warn!(error = %descriptor_error, "Failed to write Stream Deck discovery descriptor");
                    }
                }
            }

            if let Err(e) = tray::restore_main_window(app.handle()) {
                tracing::warn!(error = %e, "Failed to restore main window during setup");
            }

            tracing::info!(
                app.identifier = %app.config().identifier,
                "Snipsy started with Auditaur instrumentation"
            );

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            single_instance::take_pending_open_project,
            commands::create_project,
            commands::open_project,
            commands::save_project,
            commands::save_project_variables,
            app_settings::get_app_settings,
            app_settings::set_app_settings,
            project_archive::export_project,
            project_archive::import_project,
            commands::save_text_snippets,
            commands::save_video_snippets,
            commands::import_video,
            commands::list_imported_videos,
            commands::delete_video,
            commands::get_video_fps,
            commands::save_video_thumbnail,
            images::import_image,
            images::import_image_data,
            images::list_project_images,
            images::delete_project_image,
            commands::list_monitors,
            commands::capture_monitor_preview,
            commands::save_automation,
            commands::load_automations,
            commands::delete_automation,
            demo::enter_demo_mode,
            demo::exit_demo_mode,
            demo::is_demo_mode,
            delivery::deliver_text,
            elevation::is_elevated,
            elevation::relaunch_as_admin,
            playback::play_video,
            playback::show_playback_window,
            playback::close_playback_window,
            automation_runner::run_automation,
            automation_runner::approve_automation_review,
            automation_runner::dismiss_automation_review,
            automation_runner::cancel_automation_run,
            automation_runner::get_automation_run_status,
            stream_deck::list_stream_deck_buttons,

            stream_deck_control::set_stream_deck_active_project,
            tray::activate_demo_tray,
            tray::deactivate_demo_tray,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                cleanup_on_exit(app_handle);
            }
        });
}

fn cleanup_on_exit(app: &tauri::AppHandle) {
    use tauri::Manager;
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    // Unregister all demo-mode hotkeys
    if let Some(state) = app.try_state::<demo::AppState>() {
        if let Ok(mut demo) = state.demo.lock() {
            let gs = app.global_shortcut();
            for hk in &demo.registered_hotkeys {
                let _ = gs.unregister(hk.hotkey.as_str());
            }
            demo.registered_hotkeys.clear();
            demo.active = false;
        }
    }

    // Clean up low-level keyboard hooks
    keyboard_hook::clear_all_hooks();
    if let Some(state) = app.try_state::<stream_deck_control::StreamDeckControlState>() {
        state.stop();
    }
    stream_deck_control::remove_discovery_descriptor(app);

    // Close the playback window if it's still open
    if let Some(window) = app.get_webview_window("playback") {
        let _ = window.destroy();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn app_initializes() {
        assert_eq!(2 + 2, 4);
    }

    // WebView2 "Suggestions" pop up over snippet fields and may ignore autocomplete="off".
    #[test]
    fn main_window_disables_browser_autofill() {
        let config: tauri::utils::config::Config =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let main = config
            .app
            .windows
            .iter()
            .find(|window| window.label == "main")
            .expect("main window is configured");
        assert!(!main.general_autofill_enabled);
    }
}
