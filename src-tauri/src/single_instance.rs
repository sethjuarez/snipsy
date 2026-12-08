//! Keeps one Snipsy live per desktop session. `tauri-plugin-single-instance`
//! does the real work; this module covers the two Windows gaps it leaves:
//! an elevated relaunch racing its own parent, and a normal launch that cannot
//! open the lock held by an elevated instance.

/// Must match `identifier` in tauri.conf.json; the plugin names its lock after it.
#[cfg(any(target_os = "windows", test))]
const APP_IDENTIFIER: &str = "dev.snipsy.app";

/// Argument that tells an elevated relaunch which process to wait for.
pub const ELEVATED_FROM_ARG: &str = "--elevated-from=";

/// Called when a second Snipsy launches; the second process has already exited.
pub fn focus_existing_instance(app: &tauri::AppHandle) {
    tracing::info!("Another Snipsy launch was blocked; focusing the running instance");
    if let Err(e) = crate::tray::restore_main_window(app) {
        tracing::warn!(error = %e, "Failed to focus the running Snipsy");
    }
}

/// Runs before Tauri starts. Exits the process if another Snipsy already owns the lock
/// in a way the plugin cannot see.
pub fn guard_before_start() {
    if let Some(pid) = elevated_parent_pid(std::env::args()) {
        wait_for_process_exit(pid);
    }
    #[cfg(target_os = "windows")]
    if lock_held_by_inaccessible_instance() {
        eprintln!("Another Snipsy is already running (elevated); exiting.");
        std::process::exit(0);
    }
}

fn elevated_parent_pid<I: IntoIterator<Item = String>>(args: I) -> Option<u32> {
    args.into_iter()
        .find_map(|arg| arg.strip_prefix(ELEVATED_FROM_ARG)?.parse().ok())
}

#[cfg(target_os = "windows")]
fn wait_for_process_exit(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(handle, 10_000);
            let _ = CloseHandle(handle);
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn wait_for_process_exit(_pid: u32) {}

/// An elevated Snipsy creates the plugin's mutex with an admin-only DACL, so a normal
/// launch gets ACCESS_DENIED instead of ALREADY_EXISTS and the plugin would let it run.
#[cfg(target_os = "windows")]
fn lock_held_by_inaccessible_instance() -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND};
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};

    let name = HSTRING::from(format!("{APP_IDENTIFIER}-sim"));
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name) {
            Ok(handle) => {
                let _ = CloseHandle(handle);
                false
            }
            Err(_) => GetLastError() != ERROR_FILE_NOT_FOUND,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn reads_elevated_parent_pid() {
        assert_eq!(
            elevated_parent_pid(args(&["snipsy.exe", "--elevated", "--elevated-from=4242"])),
            Some(4242)
        );
        assert_eq!(elevated_parent_pid(args(&["snipsy.exe", "--elevated"])), None);
        assert_eq!(elevated_parent_pid(args(&["snipsy.exe", "--elevated-from=abc"])), None);
    }

    #[test]
    fn identifier_matches_tauri_config() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["identifier"], APP_IDENTIFIER);
    }

    // The plugin must be registered first so a losing instance exits before any other
    // plugin or the setup hook binds the Stream Deck pipe or writes discovery files.
    #[test]
    fn single_instance_plugin_is_registered_first() {
        let source = include_str!("lib.rs");
        let first_plugin = source.find(".plugin(").expect("lib.rs registers plugins");
        assert!(source[first_plugin..].starts_with(".plugin(tauri_plugin_single_instance::init"));
    }
}
