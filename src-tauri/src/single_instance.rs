//! Keeps one Snipsy live per desktop session. `tauri-plugin-single-instance`
//! does the real work; this module covers the two Windows gaps it leaves:
//! an elevated relaunch racing its own parent, and a normal launch that cannot
//! open the lock held by an elevated instance.

/// Must match `identifier` in tauri.conf.json; the plugin names its lock after it.
#[cfg(any(target_os = "windows", test))]
const APP_IDENTIFIER: &str = "dev.snipsy.app";

/// Argument that tells an elevated relaunch which process to wait for.
pub const ELEVATED_FROM_ARG: &str = "--elevated-from=";

/// Argument that asks Snipsy to open (or reload) a project folder, e.g. from
/// `snipsy-cli open`. Works on first launch and when forwarded to a running app.
pub const OPEN_PROJECT_ARG: &str = "--open-project";

/// Emitted when a forwarded launch asks to open a project; the frontend then
/// calls `take_pending_open_project`.
pub const OPEN_PROJECT_EVENT: &str = "open-project-requested";

/// The latest project folder another process asked this app to open, until
/// the frontend takes it.
#[derive(Default)]
pub struct PendingOpenProject(std::sync::Mutex<Option<String>>);

impl PendingOpenProject {
    pub fn new(path: Option<String>) -> Self {
        Self(std::sync::Mutex::new(path))
    }

    fn set(&self, path: String) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(path);
    }

    fn take(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[tauri::command]
pub fn take_pending_open_project(state: tauri::State<'_, PendingOpenProject>) -> Option<String> {
    state.take()
}

/// The folder in `--open-project <dir>` (or `--open-project=<dir>`), made
/// absolute against `cwd`, the launching process's folder.
pub fn open_project_arg<I: IntoIterator<Item = String>>(args: I, cwd: &std::path::Path) -> Option<String> {
    let mut args = args.into_iter().skip(1);
    let mut found = None;
    while let Some(arg) = args.next() {
        if arg == OPEN_PROJECT_ARG {
            found = args.next();
        } else if let Some(value) = arg.strip_prefix(OPEN_PROJECT_ARG).and_then(|v| v.strip_prefix('=')) {
            found = Some(value.to_string());
        }
    }
    let path = std::path::PathBuf::from(found.filter(|p| !p.trim().is_empty())?);
    Some(cwd.join(path).to_string_lossy().into_owned())
}

/// Called when a second Snipsy launches; the second process has already exited.
pub fn focus_existing_instance(app: &tauri::AppHandle, args: Vec<String>, cwd: String) {
    use tauri::{Emitter, Manager};
    tracing::info!("Another Snipsy launch was blocked; focusing the running instance");
    if let Some(path) = open_project_arg(args, std::path::Path::new(&cwd)) {
        tracing::info!(project = %path, "Forwarded launch asked to open a project");
        app.state::<PendingOpenProject>().set(path);
        if let Err(e) = app.emit(OPEN_PROJECT_EVENT, ()) {
            tracing::warn!(error = %e, "Failed to announce the project to open");
        }
    }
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
    fn reads_the_project_to_open() {
        let cwd = std::path::Path::new("/work");
        assert_eq!(open_project_arg(args(&["snipsy.exe"]), cwd), None);
        assert_eq!(open_project_arg(args(&["snipsy.exe", "--open-project"]), cwd), None);
        assert_eq!(
            open_project_arg(args(&["snipsy.exe", "--open-project", "demo"]), cwd),
            Some(cwd.join("demo").to_string_lossy().into_owned())
        );
        let absolute = std::env::temp_dir().join("demo").to_string_lossy().into_owned();
        assert_eq!(
            open_project_arg(args(&["snipsy.exe", &format!("--open-project={absolute}")]), cwd),
            Some(absolute.clone())
        );
        // The first argument is the program, never the flag.
        assert_eq!(open_project_arg(args(&["--open-project", "--open-project", &absolute]), cwd), Some(absolute));
    }

    #[test]
    fn pending_project_is_taken_once() {
        let pending = PendingOpenProject::new(Some("a".into()));
        pending.set("b".into());
        assert_eq!(pending.take().as_deref(), Some("b"));
        assert_eq!(pending.take(), None);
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
