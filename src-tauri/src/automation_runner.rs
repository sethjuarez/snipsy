//! Runs automations and Prepare, one at a time, whatever starts them: the app,
//! a demo hotkey, or a Stream Deck key.
//!
//! A run is loaded, resolved and validated into a [`RunPlan`] before anything
//! happens. Plans that launch programs need the user's review (Run once or
//! Trust on this machine) and only the app can give it; hotkeys and Stream
//! Deck keys refuse untrusted plans. Execution stops at the first failure,
//! keeps per-step results, reports cancellation as cancellation, and checks
//! for cancel while it waits.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::{AutomationContribution, Script, WaitForTarget};

pub const PROGRESS_EVENT: &str = "automation-run-progress";
pub const FINISHED_EVENT: &str = "automation-run-finished";
const OPEN_SITE_SETTLE: Duration = Duration::from_millis(500);
pub const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;
const MIN_WAIT_TIMEOUT_MS: u64 = 1_000;
const MAX_WAIT_TIMEOUT_MS: u64 = 600_000;
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const CANCEL_CHECK: Duration = Duration::from_millis(25);
const REVIEW_LIFETIME: Duration = Duration::from_secs(10 * 60);
const TRUST_FILE: &str = "automation-trust.json";

// ---------------------------------------------------------------------------
// Plans

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunKind {
    Automation,
    Prepare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunSource {
    App,
    Hotkey,
    StreamDeck,
}

/// A program launch exactly as it will run, after tokens and paths resolve.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub working_dir: String,
    pub skip_if_running: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WaitTarget {
    Url { url: String },
    Port { host: String, port: u16 },
}

impl std::fmt::Display for WaitTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Url { url } => write!(f, "{url}"),
            Self::Port { host, port } => write!(f, "port {host}:{port}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlanAction {
    OpenSite {
        url: String,
    },
    LaunchApp(LaunchSpec),
    WaitFor {
        target: WaitTarget,
        timeout: Duration,
    },
}

impl PlanAction {
    fn kind(&self) -> &'static str {
        match self {
            Self::OpenSite { .. } => "openSite",
            Self::LaunchApp(_) => "launchApp",
            Self::WaitFor { .. } => "waitFor",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlanStep {
    pub automation_id: String,
    pub automation_title: String,
    pub automation_index: usize,
    pub label: String,
    pub action: PlanAction,
    pub dedupe_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunPlan {
    pub kind: RunKind,
    pub title: String,
    /// Canonical project folder; trust is recorded per project.
    pub project_identity: String,
    pub automation_count: usize,
    pub steps: Vec<PlanStep>,
}

impl RunPlan {
    fn launches(&self) -> Vec<&LaunchSpec> {
        self.steps
            .iter()
            .filter_map(|step| match &step.action {
                PlanAction::LaunchApp(spec) => Some(spec),
                _ => None,
            })
            .collect()
    }
}

/// What to run: one automation, or the project's Prepare list.
pub enum PlanRequest<'a> {
    Automation(&'a str),
    Prepare,
}

/// Reads, resolves and validates everything a run needs. Nothing runs here.
pub fn load_plan(project_path: &str, request: &PlanRequest) -> Result<RunPlan, String> {
    let project_dir = Path::new(project_path);
    let now = chrono::Local::now();
    let mut random = crate::tokens::random_for_delivery();
    let resolve = |script: Script, random: &mut dyn FnMut(u32) -> String| {
        let title = script.title.clone();
        crate::scripting::resolve_script(
            script,
            || crate::commands::load_project_variables(project_dir),
            now,
            &mut |n| random(n),
        )
        .map_err(|error| (title, error))
    };
    match request {
        PlanRequest::Automation(id) => {
            let script = crate::scripting::load_automation(project_path, id)?;
            let script = resolve(script, &mut random).map_err(|(_, error)| error)?;
            let title = script.title.clone();
            plan_from_scripts(RunKind::Automation, title, project_dir, vec![script])
        }
        PlanRequest::Prepare => {
            let project = crate::commands::load_project_data(project_dir)?.project;
            let ids = &project.prepare_automation_ids;
            validate_prepare_ids(ids, |id| {
                project_dir
                    .join("automations")
                    .join(format!("{id}.json"))
                    .is_file()
            })?;
            let mut scripts = Vec::new();
            for id in ids {
                let script = crate::scripting::load_automation(project_path, id)?;
                scripts.push(
                    resolve(script, &mut random)
                        .map_err(|(title, error)| format!("{title}: {error}"))?,
                );
            }
            plan_from_scripts(RunKind::Prepare, "Prepare".into(), project_dir, scripts)
        }
    }
}

pub fn validate_prepare_ids(ids: &[String], exists: impl Fn(&str) -> bool) -> Result<(), String> {
    if ids.is_empty() {
        return Err("Prepare has no automations yet. Turn on \u{201c}Include in Prepare\u{201d} for an automation in Setup \u{2192} Automations.".into());
    }
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id.as_str()) {
            return Err(format!("Prepare lists automation \"{id}\" twice."));
        }
        if !crate::commands::is_safe_automation_id(id) || !exists(id) {
            return Err(format!(
                "Prepare lists an automation that no longer exists ({id}). Remove it from the Prepare order in Setup \u{2192} Automations."
            ));
        }
    }
    Ok(())
}

/// Turns resolved automations into plan steps, checking programs, folders and
/// wait targets now so a bad step fails before the first one runs.
pub fn plan_from_scripts(
    kind: RunKind,
    title: String,
    project_dir: &Path,
    scripts: Vec<Script>,
) -> Result<RunPlan, String> {
    let prefix_errors = kind == RunKind::Prepare;
    let mut steps = Vec::new();
    for (automation_index, script) in scripts.iter().enumerate() {
        for (group_index, group) in script.contribution_groups.iter().enumerate() {
            for (index, contribution) in group.contributions.iter().enumerate() {
                let place = format!("Step {} action {}", group_index + 1, index + 1);
                let action = plan_action(project_dir, contribution).map_err(|error| {
                    if prefix_errors {
                        format!("{}: {place}: {error}", script.title)
                    } else {
                        format!("{place}: {error}")
                    }
                })?;
                steps.push(PlanStep {
                    automation_id: script.id.clone(),
                    automation_title: script.title.clone(),
                    automation_index,
                    label: crate::scripting::contribution_label(contribution),
                    action,
                    dedupe_key: crate::scripting::idempotency_key(contribution),
                });
            }
        }
    }
    Ok(RunPlan {
        kind,
        title,
        project_identity: project_identity(project_dir),
        automation_count: scripts.len(),
        steps,
    })
}

fn plan_action(
    project_dir: &Path,
    contribution: &AutomationContribution,
) -> Result<PlanAction, String> {
    Ok(match contribution {
        AutomationContribution::OpenSite { url, .. } => {
            crate::scripting::validate_site_url(url)?;
            PlanAction::OpenSite {
                url: url.trim().to_string(),
            }
        }
        AutomationContribution::LaunchApp {
            path,
            args,
            working_dir,
            skip_if_running,
            ..
        } => PlanAction::LaunchApp(resolve_launch(
            project_dir,
            path,
            args,
            working_dir.as_deref(),
            *skip_if_running,
        )?),
        AutomationContribution::WaitFor {
            target,
            url,
            host,
            port,
            timeout_ms,
            ..
        } => {
            let (target, timeout) =
                resolve_wait(*target, url.as_deref(), host.as_deref(), *port, *timeout_ms)?;
            PlanAction::WaitFor { target, timeout }
        }
    })
}

pub fn resolve_launch(
    project_dir: &Path,
    path: &str,
    args: &[String],
    working_dir: Option<&str>,
    skip_if_running: bool,
) -> Result<LaunchSpec, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("Launch app needs a program.".into());
    }
    let program =
        find_program(project_dir, path).ok_or_else(|| format!("Program not found: {path}"))?;
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("Arguments can't contain NUL characters.".into());
    }
    let working_dir = match working_dir.map(str::trim).filter(|dir| !dir.is_empty()) {
        Some(dir) => {
            let resolved = absolutize(project_dir, dir);
            if !resolved.is_dir() {
                return Err(format!("Working folder not found: {dir}"));
            }
            canonical_display(&resolved)
        }
        None => canonical_display(project_dir),
    };
    Ok(LaunchSpec {
        program: canonical_display(&program),
        args: args.to_vec(),
        working_dir,
        skip_if_running,
    })
}

pub fn resolve_wait(
    target: WaitForTarget,
    url: Option<&str>,
    host: Option<&str>,
    port: Option<u16>,
    timeout_ms: Option<u64>,
) -> Result<(WaitTarget, Duration), String> {
    let timeout = Duration::from_millis(
        timeout_ms
            .unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)
            .clamp(MIN_WAIT_TIMEOUT_MS, MAX_WAIT_TIMEOUT_MS),
    );
    let target = match target {
        WaitForTarget::Url => {
            let url = url.unwrap_or("").trim();
            let parsed_ok = reqwest::Url::parse(url)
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
            WaitTarget::Url { url: url.into() }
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
            WaitTarget::Port {
                host: host.into(),
                port,
            }
        }
    };
    Ok((target, timeout))
}

fn absolutize(project_dir: &Path, path: &str) -> PathBuf {
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        project_dir.join(candidate)
    }
}

fn is_launchable(path: &Path) -> bool {
    if path.is_file() {
        return true;
    }
    cfg!(target_os = "macos")
        && path.is_dir()
        && path.extension().map(|ext| ext == "app").unwrap_or(false)
}

/// A path, or a bare program name looked up in the project folder and then on PATH.
fn find_program(project_dir: &Path, path: &str) -> Option<PathBuf> {
    let direct = absolutize(project_dir, path);
    if is_launchable(&direct) {
        return Some(direct);
    }
    let bare = !path.contains('/') && !path.contains('\\');
    if !bare {
        return None;
    }
    let search = std::env::var_os("PATH")?;
    let extensions: Vec<String> =
        if cfg!(target_os = "windows") && Path::new(path).extension().is_none() {
            std::env::var("PATHEXT")
                .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
                .split(';')
                .filter(|ext| !ext.is_empty())
                .map(str::to_string)
                .collect()
        } else {
            vec![String::new()]
        };
    for dir in std::env::split_paths(&search) {
        for ext in &extensions {
            let candidate = dir.join(format!("{path}{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn strip_verbatim(path: String) -> String {
    match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => path
            .strip_prefix(r"\\?\")
            .map(str::to_string)
            .unwrap_or(path),
    }
}

fn canonical_display(path: &Path) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim(canonical.to_string_lossy().to_string())
}

/// Compares executable paths the way the OS does: case-insensitively on Windows.
fn executable_key(path: &str) -> String {
    let display = canonical_display(Path::new(path));
    if cfg!(target_os = "windows") {
        display.to_lowercase()
    } else {
        display
    }
}

pub fn project_identity(project_dir: &Path) -> String {
    executable_key(&project_dir.to_string_lossy())
}

/// Hash of every launch in order, so changing a program, argument, folder or
/// the skip policy needs a fresh review. `None` when the plan launches nothing.
pub fn plan_hash(plan: &RunPlan) -> Option<String> {
    let launches = plan.launches();
    if launches.is_empty() {
        return None;
    }
    let bytes = serde_json::to_vec(&launches).expect("launch specs serialize");
    let digest = Sha256::digest(&bytes);
    Some(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

// ---------------------------------------------------------------------------
// Results and progress

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Pending,
    Running,
    Succeeded,
    Skipped,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Succeeded,
    Failed,
    Cancelled,
    ReviewRequired,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub automation_id: String,
    pub automation_title: String,
    pub label: String,
    pub kind: &'static str,
    pub status: StepStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLaunch {
    pub automation_title: String,
    pub label: String,
    #[serde(flatten)]
    pub spec: LaunchSpec,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRequest {
    pub review_id: String,
    pub kind: RunKind,
    pub title: String,
    pub launches: Vec<ReviewLaunch>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    pub kind: RunKind,
    pub title: String,
    pub source: RunSource,
    pub status: RunStatus,
    pub message: String,
    pub steps: Vec<StepResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewRequest>,
}

impl RunResult {
    fn rejected(
        kind: RunKind,
        title: String,
        source: RunSource,
        status: RunStatus,
        message: String,
    ) -> Self {
        Self {
            run_id: None,
            kind,
            title,
            source,
            status,
            message,
            steps: Vec::new(),
            review: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunProgress {
    pub run_id: String,
    pub kind: RunKind,
    pub title: String,
    pub step_index: usize,
    pub step_count: usize,
    pub automation_index: usize,
    pub automation_count: usize,
    pub step: StepResult,
}

// ---------------------------------------------------------------------------
// Execution

/// Everything a run touches outside its own memory, so tests can fake it.
pub trait RunEnv: Send + Sync {
    fn open_site(&self, url: &str) -> Result<(), String>;
    fn launch(&self, spec: &LaunchSpec) -> Result<(), String>;
    /// Whether this exact executable is running. Errors mean "don't know".
    fn is_running(&self, program: &str) -> Result<bool, String>;
    fn probe(&self, target: &WaitTarget, timeout: Duration) -> Result<(), String>;
    fn now(&self) -> Instant;
    fn sleep(&self, duration: Duration);
    fn progress(&self, event: &RunProgress);
    fn finished(&self, result: &RunResult);
}

enum StepOutcome {
    Done(Option<String>),
    Skipped(String),
    Cancelled,
}

fn sleep_cancellable(env: &dyn RunEnv, duration: Duration, cancel: &AtomicBool) -> bool {
    let mut remaining = duration;
    while !remaining.is_zero() {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        let chunk = remaining.min(CANCEL_CHECK);
        env.sleep(chunk);
        remaining -= chunk;
    }
    !cancel.load(Ordering::SeqCst)
}

fn wait_for(
    env: &dyn RunEnv,
    target: &WaitTarget,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<StepOutcome, String> {
    let start = env.now();
    let deadline = start + timeout;
    let mut last_error = String::from("no answer yet");
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(StepOutcome::Cancelled);
        }
        let now = env.now();
        if now >= deadline {
            break;
        }
        match env.probe(target, PROBE_TIMEOUT.min(deadline - now)) {
            Ok(()) => {
                let waited = env.now().saturating_duration_since(start);
                return Ok(StepOutcome::Done(Some(format!(
                    "Ready after {:.1}s",
                    waited.as_secs_f64()
                ))));
            }
            Err(error) => last_error = error,
        }
        let now = env.now();
        if now >= deadline {
            break;
        }
        if !sleep_cancellable(env, POLL_INTERVAL.min(deadline - now), cancel) {
            return Ok(StepOutcome::Cancelled);
        }
    }
    Err(format!(
        "Timed out after {}s waiting for {target}. Last error: {last_error}",
        timeout.as_secs()
    ))
}

fn run_step(env: &dyn RunEnv, step: &PlanStep, cancel: &AtomicBool) -> Result<StepOutcome, String> {
    match &step.action {
        PlanAction::OpenSite { url } => env.open_site(url).map(|_| StepOutcome::Done(None)),
        PlanAction::LaunchApp(spec) => {
            if spec.skip_if_running {
                match env.is_running(&spec.program) {
                    Ok(true) => return Ok(StepOutcome::Skipped("Already running.".into())),
                    Ok(false) => {}
                    Err(error) => {
                        // Not knowing never counts as running; launch anyway.
                        tracing::warn!(error = %error, program = %spec.program, "Couldn't check whether the program is running");
                    }
                }
            }
            if cancel.load(Ordering::SeqCst) {
                return Ok(StepOutcome::Cancelled);
            }
            env.launch(spec).map(|_| StepOutcome::Done(None))
        }
        PlanAction::WaitFor { target, timeout } => wait_for(env, target, *timeout, cancel),
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn success_message(steps: &[StepResult]) -> String {
    let count = |kind: &str| {
        steps
            .iter()
            .filter(|step| step.kind == kind && step.status == StepStatus::Succeeded)
            .count()
    };
    let mut parts = Vec::new();
    let sites = count("openSite");
    if sites > 0 {
        parts.push(format!("opened {}", plural(sites, "site", "sites")));
    }
    let apps = count("launchApp");
    if apps > 0 {
        parts.push(format!("launched {}", plural(apps, "app", "apps")));
    }
    let waits = count("waitFor");
    if waits > 0 {
        parts.push(format!("waited for {}", plural(waits, "target", "targets")));
    }
    let skipped = steps
        .iter()
        .filter(|step| step.status == StepStatus::Skipped)
        .count();
    if skipped > 0 {
        parts.push(format!("skipped {}", skipped));
    }
    if parts.is_empty() {
        return "Nothing to run.".into();
    }
    let mut message = parts.join(", ");
    message.replace_range(0..1, &message[0..1].to_uppercase());
    message.push('.');
    message
}

/// Runs a validated plan to the end, the first failure, or cancel.
pub fn execute_plan(
    plan: &RunPlan,
    run_id: &str,
    source: RunSource,
    env: &dyn RunEnv,
    cancel: &AtomicBool,
) -> RunResult {
    let mut steps: Vec<StepResult> = plan
        .steps
        .iter()
        .map(|step| StepResult {
            automation_id: step.automation_id.clone(),
            automation_title: step.automation_title.clone(),
            label: step.label.clone(),
            kind: step.action.kind(),
            status: StepStatus::Pending,
            detail: None,
        })
        .collect();
    let emit = |steps: &[StepResult], index: usize| {
        env.progress(&RunProgress {
            run_id: run_id.into(),
            kind: plan.kind,
            title: plan.title.clone(),
            step_index: index,
            step_count: plan.steps.len(),
            automation_index: plan.steps[index].automation_index,
            automation_count: plan.automation_count,
            step: steps[index].clone(),
        });
    };

    let mut seen = HashSet::new();
    let mut status = RunStatus::Succeeded;
    let mut failure = None;
    for (index, step) in plan.steps.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            status = RunStatus::Cancelled;
            break;
        }
        if let Some(key) = &step.dedupe_key {
            if !seen.insert(key.clone()) {
                steps[index].status = StepStatus::Skipped;
                steps[index].detail = Some("Already opened in this run.".into());
                emit(&steps, index);
                continue;
            }
        }
        steps[index].status = StepStatus::Running;
        emit(&steps, index);
        tracing::info!(run_id, step = %step.label, automation = %step.automation_title, "Running automation step");
        match run_step(env, step, cancel) {
            Ok(StepOutcome::Done(detail)) => {
                steps[index].status = StepStatus::Succeeded;
                steps[index].detail = detail;
            }
            Ok(StepOutcome::Skipped(detail)) => {
                steps[index].status = StepStatus::Skipped;
                steps[index].detail = Some(detail);
            }
            Ok(StepOutcome::Cancelled) => {
                steps[index].status = StepStatus::Cancelled;
                emit(&steps, index);
                status = RunStatus::Cancelled;
                break;
            }
            Err(_) if cancel.load(Ordering::SeqCst) => {
                // A failure caused by stopping (or racing with it) is a cancel, not a failure.
                steps[index].status = StepStatus::Cancelled;
                emit(&steps, index);
                status = RunStatus::Cancelled;
                break;
            }
            Err(error) => {
                steps[index].status = StepStatus::Failed;
                steps[index].detail = Some(error.clone());
                emit(&steps, index);
                let failed = if plan.kind == RunKind::Prepare {
                    format!("{} \u{2192} {}", step.automation_title, step.label)
                } else {
                    step.label.clone()
                };
                failure = Some(format!("{failed}: {error}"));
                status = RunStatus::Failed;
                break;
            }
        }
        emit(&steps, index);
        let more = index + 1 < plan.steps.len();
        if more
            && matches!(step.action, PlanAction::OpenSite { .. })
            && !sleep_cancellable(env, OPEN_SITE_SETTLE, cancel)
        {
            status = RunStatus::Cancelled;
            break;
        }
    }

    // A cancel that lands while the last action finishes is still reported as cancelled.
    if status == RunStatus::Succeeded && cancel.load(Ordering::SeqCst) {
        status = RunStatus::Cancelled;
    }
    let finished = steps
        .iter()
        .filter(|step| matches!(step.status, StepStatus::Succeeded | StepStatus::Skipped))
        .count();
    let message = match status {
        RunStatus::Succeeded => success_message(&steps),
        RunStatus::Failed => failure.unwrap_or_default(),
        RunStatus::Cancelled => format!(
            "Cancelled after {} of {} {}.",
            finished,
            steps.len(),
            if steps.len() == 1 { "step" } else { "steps" }
        ),
        RunStatus::ReviewRequired => unreachable!("reviews happen before execution"),
    };
    RunResult {
        run_id: Some(run_id.into()),
        kind: plan.kind,
        title: plan.title.clone(),
        source,
        status,
        message,
        steps,
        review: None,
    }
}

// ---------------------------------------------------------------------------
// Admission, review and trust

pub trait TrustStore {
    fn is_trusted(&self, project: &str, plan_hash: &str) -> bool;
    fn trust(&self, project: &str, plan_hash: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveRunStatus {
    pub run_id: String,
    pub kind: RunKind,
    pub title: String,
    pub source: RunSource,
}

struct ActiveRun {
    status: ActiveRunStatus,
    cancel: Arc<AtomicBool>,
}

type ActiveSlot = Arc<Mutex<Option<ActiveRun>>>;

struct PendingReview {
    review_id: String,
    plan: RunPlan,
    plan_hash: String,
    created: Instant,
}

pub enum Preflight {
    Ready(RunPlan),
    Review(ReviewRequest),
}

/// Holds the one active run and the one plan waiting for review.
#[derive(Default)]
pub struct Coordinator {
    active: ActiveSlot,
    pending: Mutex<Option<PendingReview>>,
}

/// Admission for one run; dropping it frees the slot.
pub struct RunTicket {
    pub run_id: String,
    pub cancel: Arc<AtomicBool>,
    slot: ActiveSlot,
}

impl Drop for RunTicket {
    fn drop(&mut self) {
        let mut active = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        if active
            .as_ref()
            .map(|run| run.status.run_id == self.run_id)
            .unwrap_or(false)
        {
            *active = None;
        }
    }
}

fn busy_message(status: &ActiveRunStatus) -> String {
    format!(
        "{} is still running. Wait for it to finish or cancel it first.",
        status.title
    )
}

pub fn review_required_message(title: &str) -> String {
    format!(
        "Review required: \u{201c}{title}\u{201d} launches programs that haven't been reviewed on this machine. Run it once from Snipsy to review them."
    )
}

impl Coordinator {
    pub fn ensure_idle(&self) -> Result<(), String> {
        match self
            .active
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            Some(run) => Err(busy_message(&run.status)),
            None => Ok(()),
        }
    }

    pub fn try_admit(
        &self,
        plan: &RunPlan,
        source: RunSource,
        cancel: Arc<AtomicBool>,
    ) -> Result<RunTicket, String> {
        let mut active = self.active.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(run) = active.as_ref() {
            return Err(busy_message(&run.status));
        }
        let run_id = uuid::Uuid::new_v4().to_string();
        *active = Some(ActiveRun {
            status: ActiveRunStatus {
                run_id: run_id.clone(),
                kind: plan.kind,
                title: plan.title.clone(),
                source,
            },
            cancel: cancel.clone(),
        });
        Ok(RunTicket {
            run_id,
            cancel,
            slot: self.active.clone(),
        })
    }

    pub fn status(&self) -> Option<ActiveRunStatus> {
        self.active
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|run| run.status.clone())
    }

    /// Asks the active run to stop. Returns whether there was one.
    pub fn cancel_active(&self) -> bool {
        match self
            .active
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            Some(run) => {
                run.cancel.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Decides whether a plan can run now. Untrusted launches need a review,
    /// which only the app can give; other sources get an error.
    pub fn preflight(
        &self,
        plan: RunPlan,
        source: RunSource,
        trust: &dyn TrustStore,
    ) -> Result<Preflight, String> {
        let Some(plan_hash) = plan_hash(&plan) else {
            return Ok(Preflight::Ready(plan));
        };
        if trust.is_trusted(&plan.project_identity, &plan_hash) {
            return Ok(Preflight::Ready(plan));
        }
        if source != RunSource::App {
            return Err(review_required_message(&plan.title));
        }
        let review = ReviewRequest {
            review_id: uuid::Uuid::new_v4().to_string(),
            kind: plan.kind,
            title: plan.title.clone(),
            launches: plan
                .steps
                .iter()
                .filter_map(|step| match &step.action {
                    PlanAction::LaunchApp(spec) => Some(ReviewLaunch {
                        automation_title: step.automation_title.clone(),
                        label: step.label.clone(),
                        spec: spec.clone(),
                    }),
                    _ => None,
                })
                .collect(),
        };
        *self.pending.lock().unwrap_or_else(|p| p.into_inner()) = Some(PendingReview {
            review_id: review.review_id.clone(),
            plan,
            plan_hash,
            created: Instant::now(),
        });
        Ok(Preflight::Review(review))
    }

    /// The exact plan the user reviewed, and its hash. Each review is used once.
    pub fn take_review(&self, review_id: &str) -> Result<(RunPlan, String), String> {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        match pending.take() {
            Some(review)
                if review.review_id == review_id && review.created.elapsed() < REVIEW_LIFETIME =>
            {
                Ok((review.plan, review.plan_hash))
            }
            other => {
                // A different review stays pending; an expired one is dropped.
                if let Some(review) = other {
                    if review.review_id != review_id && review.created.elapsed() < REVIEW_LIFETIME {
                        *pending = Some(review);
                    }
                }
                Err("This review has expired. Run it again to review the launches.".into())
            }
        }
    }

    pub fn dismiss_review(&self, review_id: &str) {
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        if pending
            .as_ref()
            .map(|review| review.review_id == review_id)
            .unwrap_or(false)
        {
            *pending = None;
        }
    }
}

pub fn coordinator() -> &'static Coordinator {
    static COORDINATOR: OnceLock<Coordinator> = OnceLock::new();
    COORDINATOR.get_or_init(Coordinator::default)
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrustFile {
    #[serde(default)]
    entries: Vec<TrustEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TrustEntry {
    project: String,
    plan_hash: String,
    trusted_at: String,
}

/// Trust decisions kept in the app data folder, never in the project, so a
/// shared project can't pre-approve its own launches.
pub struct FileTrustStore {
    path: PathBuf,
}

impl FileTrustStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    fn read(&self) -> TrustFile {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: Mutex<()> = Mutex::new(());
        LOCK.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl TrustStore for FileTrustStore {
    fn is_trusted(&self, project: &str, plan_hash: &str) -> bool {
        let _lock = Self::lock();
        self.read()
            .entries
            .iter()
            .any(|entry| entry.project == project && entry.plan_hash == plan_hash)
    }

    fn trust(&self, project: &str, plan_hash: &str) -> Result<(), String> {
        let _lock = Self::lock();
        let mut file = self.read();
        if file
            .entries
            .iter()
            .any(|entry| entry.project == project && entry.plan_hash == plan_hash)
        {
            return Ok(());
        }
        file.entries.push(TrustEntry {
            project: project.into(),
            plan_hash: plan_hash.into(),
            trusted_at: chrono::Local::now().to_rfc3339(),
        });
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Failed to create the app data folder: {e}"))?;
        }
        let json = serde_json::to_string_pretty(&file)
            .map_err(|e| format!("Failed to save trust: {e}"))?;
        let temp = self.path.with_extension("json.tmp");
        std::fs::write(&temp, json).map_err(|e| format!("Failed to save trust: {e}"))?;
        std::fs::rename(&temp, &self.path).map_err(|e| format!("Failed to save trust: {e}"))
    }
}

// ---------------------------------------------------------------------------
// The real system

pub struct SystemEnv {
    app: Option<tauri::AppHandle>,
}

impl SystemEnv {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self { app: Some(app) }
    }
}

impl RunEnv for SystemEnv {
    fn open_site(&self, url: &str) -> Result<(), String> {
        crate::scripting::open_site(url)
    }

    fn launch(&self, spec: &LaunchSpec) -> Result<(), String> {
        launch_program(spec)
    }

    fn is_running(&self, program: &str) -> Result<bool, String> {
        let wanted = executable_key(program);
        let running = running_executables()?;
        #[cfg(target_os = "macos")]
        if wanted.ends_with(".app") {
            let prefix = format!("{wanted}/Contents/MacOS/");
            return Ok(running.iter().any(|path| path.starts_with(&prefix)));
        }
        Ok(running.iter().any(|path| executable_key(path) == wanted))
    }

    fn probe(&self, target: &WaitTarget, timeout: Duration) -> Result<(), String> {
        probe_target(target, timeout)
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn progress(&self, event: &RunProgress) {
        if let Some(app) = &self.app {
            use tauri::Emitter;
            if let Err(error) = app.emit(PROGRESS_EVENT, event) {
                tracing::warn!(error = %error, "Failed to emit automation progress");
            }
        }
    }

    fn finished(&self, result: &RunResult) {
        tracing::info!(status = ?result.status, title = %result.title, message = %result.message, "Automation run finished");
        if let Some(app) = &self.app {
            use tauri::Emitter;
            if let Err(error) = app.emit(FINISHED_EVENT, result) {
                tracing::warn!(error = %error, "Failed to emit automation result");
            }
        }
    }
}

fn launch_program(spec: &LaunchSpec) -> Result<(), String> {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let mut command = if spec.program.ends_with(".app") {
        let mut command = Command::new("open");
        command.arg("-a").arg(&spec.program);
        if !spec.args.is_empty() {
            command.arg("--args").args(&spec.args);
        }
        command
    } else {
        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        command
    };
    command
        .current_dir(&spec.working_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_launch_flags());
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Couldn't start {}: {error}", spec.program))?;
    // Reap the child when it exits; Snipsy never waits on it.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Windows process creation flags for launchApp. Console programs run without a
/// visible (and, with null stdio, empty) console window; GUI apps are unaffected.
/// A new process group keeps Ctrl+C in Snipsy's console from reaching the app.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const fn windows_launch_flags() -> u32 {
    CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
}

#[cfg(target_os = "windows")]
fn running_executables() -> Result<Vec<String>, String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let mut paths = Vec::new();
    // SAFETY: plain Win32 calls on handles this function owns and closes.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|error| format!("Couldn't list processes: {error}"))?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if let Ok(process) = OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                entry.th32ProcessID,
            ) {
                let mut buffer = [0u16; 1024];
                let mut length = buffer.len() as u32;
                if QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(buffer.as_mut_ptr()),
                    &mut length,
                )
                .is_ok()
                {
                    paths.push(String::from_utf16_lossy(&buffer[..length as usize]));
                }
                let _ = CloseHandle(process);
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    Ok(paths)
}

#[cfg(target_os = "linux")]
fn running_executables() -> Result<Vec<String>, String> {
    let entries =
        std::fs::read_dir("/proc").map_err(|e| format!("Couldn't list processes: {e}"))?;
    Ok(entries
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path().join("exe")).ok())
        .map(|path| path.to_string_lossy().to_string())
        .collect())
}

#[cfg(target_os = "macos")]
fn running_executables() -> Result<Vec<String>, String> {
    let output = std::process::Command::new("ps")
        .args(["-axo", "comm="])
        .output()
        .map_err(|e| format!("Couldn't list processes: {e}"))?;
    if !output.status.success() {
        return Err("Couldn't list processes.".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect())
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn running_executables() -> Result<Vec<String>, String> {
    Err("Process detection isn't supported on this platform.".into())
}

fn probe_target(target: &WaitTarget, timeout: Duration) -> Result<(), String> {
    match target {
        WaitTarget::Port { host, port } => {
            use std::net::{TcpStream, ToSocketAddrs};
            let deadline = Instant::now() + timeout;
            // Name lookup can't be given a timeout, so it runs on its own thread
            // and the probe stops waiting for it at the deadline.
            let (sender, receiver) = std::sync::mpsc::channel();
            let lookup = (host.clone(), *port);
            std::thread::spawn(move || {
                let _ = sender.send(lookup.to_socket_addrs().map(Vec::from_iter));
            });
            let addresses = match receiver.recv_timeout(timeout) {
                Ok(result) => result.map_err(|e| format!("Couldn't resolve {host}: {e}"))?,
                Err(_) => return Err(format!("Looking up {host} took too long")),
            };
            let mut last = format!("{host} has no addresses");
            for address in addresses {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match TcpStream::connect_timeout(&address, remaining) {
                    Ok(_) => return Ok(()),
                    Err(error) => last = error.to_string(),
                }
            }
            Err(last)
        }
        WaitTarget::Url { url } => http_probe(url, timeout),
    }
}

fn is_loopback_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => {
            host.eq_ignore_ascii_case("localhost")
                || host.to_ascii_lowercase().ends_with(".localhost")
        }
    }
}

fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        message.push_str(": ");
        message.push_str(&inner.to_string());
        source = inner.source();
    }
    message
}

/// GET the URL; any 2xx (after redirects) means ready. Local dev servers often
/// use self-signed certificates, so loopback hosts skip certificate checks.
fn http_probe(url: &str, timeout: Duration) -> Result<(), String> {
    let url = url.to_string();
    // reqwest's blocking client must not run inside the async runtime's context.
    std::thread::spawn(move || {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let loopback = is_loopback_url(&url);
        // The certificate exemption is only for loopback, so it must not follow a redirect elsewhere.
        let redirects = if loopback {
            reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() >= 10 {
                    attempt.error("too many redirects")
                } else if is_loopback_url(attempt.url().as_str()) {
                    attempt.follow()
                } else {
                    attempt.error("a localhost check can't redirect to another host")
                }
            })
        } else {
            reqwest::redirect::Policy::limited(10)
        };
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .redirect(redirects)
            .tls_danger_accept_invalid_certs(loopback)
            .build()
            .map_err(|error| error_chain(&error))?;
        let response = client
            .get(&url)
            .send()
            .map_err(|error| error_chain(&error))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(format!("HTTP {}", response.status()))
        }
    })
    .join()
    .map_err(|_| "The URL check stopped unexpectedly.".to_string())?
}

// ---------------------------------------------------------------------------
// Entry points

fn trust_store(app: &tauri::AppHandle) -> Result<FileTrustStore, String> {
    use tauri::Manager;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Couldn't find the app data folder: {e}"))?;
    Ok(FileTrustStore::new(dir.join(TRUST_FILE)))
}

async fn execute_admitted(
    app: tauri::AppHandle,
    plan: RunPlan,
    source: RunSource,
) -> Result<RunResult, String> {
    let ticket = coordinator().try_admit(&plan, source, Arc::new(AtomicBool::new(false)))?;
    let env = SystemEnv::new(app);
    tauri::async_runtime::spawn_blocking(move || {
        let result = execute_plan(&plan, &ticket.run_id, source, &env, &ticket.cancel);
        drop(ticket);
        env.finished(&result);
        result
    })
    .await
    .map_err(|error| format!("Automation task failed: {error}"))
}

async fn start_app_run(
    app: tauri::AppHandle,
    project_path: String,
    request: PlanRequest<'_>,
) -> Result<RunResult, String> {
    coordinator().ensure_idle()?;
    let plan = load_plan(&project_path, &request)?;
    match coordinator().preflight(plan, RunSource::App, &trust_store(&app)?)? {
        Preflight::Review(review) => Ok(RunResult {
            run_id: None,
            kind: review.kind,
            title: review.title.clone(),
            source: RunSource::App,
            status: RunStatus::ReviewRequired,
            message: "Review the programs this run launches.".into(),
            steps: Vec::new(),
            review: Some(review),
        }),
        Preflight::Ready(plan) => execute_admitted(app, plan, RunSource::App).await,
    }
}

/// A hotkey or Stream Deck run that passed planning, trust and admission.
pub struct BackgroundRun {
    plan: RunPlan,
    ticket: RunTicket,
    source: RunSource,
    env: SystemEnv,
}

impl BackgroundRun {
    /// Plans, refuses unreviewed launches, and takes the run slot, all before
    /// returning, so the caller can report a refusal where it was pressed.
    pub fn admit(
        app: &tauri::AppHandle,
        project_path: &str,
        automation_id: &str,
        source: RunSource,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        coordinator().ensure_idle()?;
        let plan = load_plan(project_path, &PlanRequest::Automation(automation_id))?;
        let plan = match coordinator().preflight(plan, source, &trust_store(app)?)? {
            Preflight::Ready(plan) => plan,
            Preflight::Review(review) => return Err(review_required_message(&review.title)),
        };
        let ticket = coordinator().try_admit(&plan, source, cancel)?;
        Ok(Self {
            plan,
            ticket,
            source,
            env: SystemEnv::new(app.clone()),
        })
    }

    /// Blocks until the run ends.
    pub fn run(self) -> RunResult {
        let Self {
            plan,
            ticket,
            source,
            env,
        } = self;
        let result = execute_plan(&plan, &ticket.run_id, source, &env, &ticket.cancel);
        drop(ticket);
        env.finished(&result);
        result
    }
}

/// Tells the app a hotkey or key press didn't start, so it can say why.
pub fn report_refused(app: &tauri::AppHandle, source: RunSource, title: &str, message: String) {
    let status = if message.starts_with("Review required") {
        RunStatus::ReviewRequired
    } else {
        RunStatus::Failed
    };
    SystemEnv::new(app.clone()).finished(&RunResult::rejected(
        RunKind::Automation,
        title.into(),
        source,
        status,
        message,
    ));
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(app))]
pub async fn run_automation(
    app: tauri::AppHandle,
    project_path: String,
    script_id: String,
    auditaur_trace_context: Option<tauri_plugin_auditaur::IpcTraceContext>,
) -> Result<RunResult, String> {
    start_app_run(app, project_path, PlanRequest::Automation(&script_id)).await
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(app, state))]
pub async fn run_prepare(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::demo::AppState>,
    project_path: String,
    auditaur_trace_context: Option<tauri_plugin_auditaur::IpcTraceContext>,
) -> Result<RunResult, String> {
    if crate::demo::is_demo_active(&state) {
        return Err("Prepare is off during a live demo. Stop the demo first.".into());
    }
    start_app_run(app, project_path, PlanRequest::Prepare).await
}

/// Runs the reviewed plan exactly as shown, optionally remembering the trust.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(app))]
pub async fn approve_automation_review(
    app: tauri::AppHandle,
    review_id: String,
    remember: bool,
    auditaur_trace_context: Option<tauri_plugin_auditaur::IpcTraceContext>,
) -> Result<RunResult, String> {
    coordinator().ensure_idle()?;
    let (plan, plan_hash) = coordinator().take_review(&review_id)?;
    if remember {
        trust_store(&app)?.trust(&plan.project_identity, &plan_hash)?;
    }
    execute_admitted(app, plan, RunSource::App).await
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc]
pub fn dismiss_automation_review(
    review_id: String,
    auditaur_trace_context: Option<tauri_plugin_auditaur::IpcTraceContext>,
) {
    coordinator().dismiss_review(&review_id);
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc]
pub fn cancel_automation_run(
    auditaur_trace_context: Option<tauri_plugin_auditaur::IpcTraceContext>,
) -> bool {
    coordinator().cancel_active()
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc]
pub fn get_automation_run_status(
    auditaur_trace_context: Option<tauri_plugin_auditaur::IpcTraceContext>,
) -> Option<ActiveRunStatus> {
    coordinator().status()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeEnv {
        log: Mutex<Vec<String>>,
        elapsed: Mutex<Duration>,
        base: OnceLock<Instant>,
        running: Vec<String>,
        detection_fails: bool,
        fail_launch: bool,
        probes: Mutex<VecDeque<Result<(), String>>>,
        probe_count: Mutex<usize>,
        cancel_after_probes: Option<(usize, Arc<AtomicBool>)>,
        probe_cost: Duration,
        events: Mutex<Vec<RunProgress>>,
    }

    impl FakeEnv {
        fn log(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }
        fn elapsed(&self) -> Duration {
            *self.elapsed.lock().unwrap()
        }
    }

    impl RunEnv for FakeEnv {
        fn open_site(&self, url: &str) -> Result<(), String> {
            self.log.lock().unwrap().push(format!("open {url}"));
            Ok(())
        }
        fn launch(&self, spec: &LaunchSpec) -> Result<(), String> {
            self.log
                .lock()
                .unwrap()
                .push(format!("launch {}", spec.program));
            if self.fail_launch {
                Err("access denied".into())
            } else {
                Ok(())
            }
        }
        fn is_running(&self, program: &str) -> Result<bool, String> {
            if self.detection_fails {
                return Err("no permission".into());
            }
            Ok(self.running.iter().any(|p| p == program))
        }
        fn probe(&self, target: &WaitTarget, _timeout: Duration) -> Result<(), String> {
            self.log.lock().unwrap().push(format!("probe {target}"));
            *self.elapsed.lock().unwrap() += self.probe_cost;
            let mut count = self.probe_count.lock().unwrap();
            *count += 1;
            if let Some((after, cancel)) = &self.cancel_after_probes {
                if *count >= *after {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
            self.probes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("connection refused".into()))
        }
        fn now(&self) -> Instant {
            *self.base.get_or_init(Instant::now) + self.elapsed()
        }
        fn sleep(&self, duration: Duration) {
            *self.elapsed.lock().unwrap() += duration;
        }
        fn progress(&self, event: &RunProgress) {
            self.events.lock().unwrap().push(event.clone());
        }
        fn finished(&self, _result: &RunResult) {}
    }

    #[derive(Default)]
    struct MemoryTrust(Mutex<Vec<(String, String)>>);

    impl TrustStore for MemoryTrust {
        fn is_trusted(&self, project: &str, plan_hash: &str) -> bool {
            self.0
                .lock()
                .unwrap()
                .iter()
                .any(|(p, h)| p == project && h == plan_hash)
        }
        fn trust(&self, project: &str, plan_hash: &str) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .push((project.into(), plan_hash.into()));
            Ok(())
        }
    }

    fn step(automation: &str, label: &str, action: PlanAction) -> PlanStep {
        let dedupe_key = match &action {
            PlanAction::OpenSite { url } => Some(format!("openSite:{url}")),
            _ => None,
        };
        PlanStep {
            automation_id: automation.into(),
            automation_title: automation.to_uppercase(),
            automation_index: 0,
            label: label.into(),
            action,
            dedupe_key,
        }
    }

    fn site(url: &str) -> PlanAction {
        PlanAction::OpenSite { url: url.into() }
    }

    fn launch(program: &str, skip_if_running: bool) -> PlanAction {
        PlanAction::LaunchApp(LaunchSpec {
            program: program.into(),
            args: vec!["--demo".into()],
            working_dir: "/project".into(),
            skip_if_running,
        })
    }

    fn wait_port(port: u16, timeout_secs: u64) -> PlanAction {
        PlanAction::WaitFor {
            target: WaitTarget::Port {
                host: "localhost".into(),
                port,
            },
            timeout: Duration::from_secs(timeout_secs),
        }
    }

    fn plan(kind: RunKind, steps: Vec<PlanStep>) -> RunPlan {
        RunPlan {
            kind,
            title: if kind == RunKind::Prepare {
                "Prepare".into()
            } else {
                "Demo".into()
            },
            project_identity: "/project".into(),
            automation_count: 1,
            steps,
        }
    }

    fn run(plan: &RunPlan, env: &FakeEnv) -> RunResult {
        execute_plan(plan, "run-1", RunSource::App, env, &AtomicBool::new(false))
    }

    fn statuses(result: &RunResult) -> Vec<StepStatus> {
        result.steps.iter().map(|step| step.status).collect()
    }

    #[test]
    fn runs_steps_in_order_and_reports_each_one() {
        let env = FakeEnv {
            probes: Mutex::new(VecDeque::from([Ok(())])),
            ..Default::default()
        };
        let plan = plan(
            RunKind::Prepare,
            vec![
                step("a", "Docs", site("https://snipsy.dev")),
                step("a", "Editor", launch("/bin/editor", false)),
                step("b", "Server", wait_port(5173, 30)),
            ],
        );
        let result = run(&plan, &env);
        assert_eq!(result.status, RunStatus::Succeeded);
        assert_eq!(
            env.log(),
            [
                "open https://snipsy.dev",
                "launch /bin/editor",
                "probe port localhost:5173"
            ]
        );
        assert_eq!(
            result.message,
            "Opened 1 site, launched 1 app, waited for 1 target."
        );
        let events = env.events.lock().unwrap();
        let seen: Vec<(usize, StepStatus)> = events
            .iter()
            .map(|e| (e.step_index, e.step.status))
            .collect();
        assert_eq!(
            seen,
            [
                (0, StepStatus::Running),
                (0, StepStatus::Succeeded),
                (1, StepStatus::Running),
                (1, StepStatus::Succeeded),
                (2, StepStatus::Running),
                (2, StepStatus::Succeeded),
            ]
        );
        assert!(events
            .iter()
            .all(|e| e.run_id == "run-1" && e.step_count == 3));
    }

    #[test]
    fn stops_at_the_first_failure_and_keeps_partial_results() {
        let env = FakeEnv {
            fail_launch: true,
            ..Default::default()
        };
        let plan = plan(
            RunKind::Prepare,
            vec![
                step("a", "Docs", site("https://snipsy.dev")),
                step("b", "Editor", launch("/bin/editor", false)),
                step("b", "Other", site("https://other.test")),
            ],
        );
        let result = run(&plan, &env);
        assert_eq!(result.status, RunStatus::Failed);
        assert_eq!(
            statuses(&result),
            [
                StepStatus::Succeeded,
                StepStatus::Failed,
                StepStatus::Pending
            ]
        );
        assert_eq!(result.message, "B \u{2192} Editor: access denied");
        assert!(!env.log().iter().any(|line| line.contains("other.test")));
    }

    #[test]
    fn cancel_during_a_wait_stops_promptly_and_reports_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let env = FakeEnv {
            cancel_after_probes: Some((3, cancel.clone())),
            ..Default::default()
        };
        let plan = plan(
            RunKind::Automation,
            vec![
                step("a", "Server", wait_port(5173, 30)),
                step("a", "Docs", site("https://snipsy.dev")),
            ],
        );
        let result = execute_plan(&plan, "run-1", RunSource::App, &env, &cancel);
        assert_eq!(result.status, RunStatus::Cancelled);
        assert_eq!(
            statuses(&result),
            [StepStatus::Cancelled, StepStatus::Pending]
        );
        assert_eq!(result.message, "Cancelled after 0 of 2 steps.");
        assert!(
            env.elapsed() < Duration::from_secs(1),
            "{:?}",
            env.elapsed()
        );
        assert!(!env.log().iter().any(|line| line.starts_with("open")));
    }

    #[test]
    fn cancel_landing_while_the_last_wait_succeeds_is_still_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let env = FakeEnv {
            probes: Mutex::new(VecDeque::from([Ok(())])),
            cancel_after_probes: Some((1, cancel.clone())),
            ..Default::default()
        };
        let plan = plan(
            RunKind::Automation,
            vec![step("a", "Server", wait_port(5173, 30))],
        );
        let result = execute_plan(&plan, "run-1", RunSource::App, &env, &cancel);
        assert_eq!(result.status, RunStatus::Cancelled);
        assert_eq!(result.message, "Cancelled after 1 of 1 step.");
    }

    #[test]
    fn cancel_landing_while_a_wait_times_out_is_cancelled_not_failed() {
        let cancel = Arc::new(AtomicBool::new(false));
        let env = FakeEnv {
            cancel_after_probes: Some((1, cancel.clone())),
            probe_cost: Duration::from_secs(2),
            ..Default::default()
        };
        // The deadline passes during the first probe, so the wait would time out.
        let plan = plan(
            RunKind::Automation,
            vec![step("a", "Server", wait_port(5173, 1))],
        );
        let result = execute_plan(&plan, "run-1", RunSource::App, &env, &cancel);
        assert_eq!(result.status, RunStatus::Cancelled);
        assert_eq!(statuses(&result), [StepStatus::Cancelled]);
    }

    #[test]
    fn windows_launches_never_open_a_console_window() {
        let flags = windows_launch_flags();
        assert_eq!(flags & CREATE_NO_WINDOW, CREATE_NO_WINDOW);
        assert_eq!(flags & CREATE_NEW_PROCESS_GROUP, CREATE_NEW_PROCESS_GROUP);
        // CREATE_NEW_CONSOLE (0x10) and DETACHED_PROCESS (0x8) conflict with CREATE_NO_WINDOW.
        assert_eq!(flags & 0x18, 0);
    }

    #[test]
    fn wait_urls_without_a_host_fail_planning() {
        for url in ["https://", "https://:80", "http://"] {
            assert!(
                resolve_wait(WaitForTarget::Url, Some(url), None, None, None).is_err(),
                "{url}"
            );
        }
        assert!(resolve_wait(WaitForTarget::Url, Some("http://localhost:3000/health"), None, None, None).is_ok());
    }

    #[test]
    fn cancel_before_the_first_step_runs_nothing() {
        let env = FakeEnv::default();
        let plan = plan(
            RunKind::Automation,
            vec![step("a", "Docs", site("https://snipsy.dev"))],
        );
        let result = execute_plan(&plan, "run-1", RunSource::App, &env, &AtomicBool::new(true));
        assert_eq!(result.status, RunStatus::Cancelled);
        assert!(env.log().is_empty());
    }

    #[test]
    fn wait_times_out_with_the_target_and_last_error() {
        let env = FakeEnv::default();
        let plan = plan(
            RunKind::Automation,
            vec![
                step("a", "Server", wait_port(5173, 30)),
                step("a", "Docs", site("https://snipsy.dev")),
            ],
        );
        let result = run(&plan, &env);
        assert_eq!(result.status, RunStatus::Failed);
        assert_eq!(
            result.message,
            "Server: Timed out after 30s waiting for port localhost:5173. Last error: connection refused"
        );
        assert_eq!(env.elapsed(), Duration::from_secs(30));
        let probes = *env.probe_count.lock().unwrap();
        assert!((100..=121).contains(&probes), "{probes} probes");
        assert_eq!(statuses(&result), [StepStatus::Failed, StepStatus::Pending]);
    }

    #[test]
    fn wait_succeeds_once_the_target_answers() {
        let env = FakeEnv {
            probes: Mutex::new(VecDeque::from([
                Err("refused".into()),
                Err("refused".into()),
                Ok(()),
            ])),
            ..Default::default()
        };
        let plan = plan(
            RunKind::Automation,
            vec![step("a", "Server", wait_port(5173, 30))],
        );
        let result = run(&plan, &env);
        assert_eq!(result.status, RunStatus::Succeeded);
        assert_eq!(result.steps[0].detail.as_deref(), Some("Ready after 0.5s"));
    }

    #[test]
    fn skip_if_running_skips_only_when_the_program_is_known_to_run() {
        let running = FakeEnv {
            running: vec!["/bin/editor".into()],
            ..Default::default()
        };
        let plan_skip = plan(
            RunKind::Automation,
            vec![step("a", "Editor", launch("/bin/editor", true))],
        );
        let result = run(&plan_skip, &running);
        assert_eq!(statuses(&result), [StepStatus::Skipped]);
        assert!(running.log().is_empty());
        assert_eq!(result.message, "Skipped 1.");

        let unknown = FakeEnv {
            detection_fails: true,
            ..Default::default()
        };
        assert_eq!(
            statuses(&run(&plan_skip, &unknown)),
            [StepStatus::Succeeded]
        );
        assert_eq!(unknown.log(), ["launch /bin/editor"]);

        let opted_out = plan(
            RunKind::Automation,
            vec![step("a", "Editor", launch("/bin/editor", false))],
        );
        let env = FakeEnv {
            running: vec!["/bin/editor".into()],
            ..Default::default()
        };
        assert_eq!(statuses(&run(&opted_out, &env)), [StepStatus::Succeeded]);
    }

    #[test]
    fn duplicate_sites_open_once_per_run() {
        let env = FakeEnv::default();
        let plan = plan(
            RunKind::Prepare,
            vec![
                step("a", "Docs", site("https://snipsy.dev")),
                step("b", "Docs again", site("https://snipsy.dev")),
            ],
        );
        let result = run(&plan, &env);
        assert_eq!(
            statuses(&result),
            [StepStatus::Succeeded, StepStatus::Skipped]
        );
        assert_eq!(env.log().len(), 1);
    }

    #[test]
    fn only_one_run_is_admitted_across_entry_points() {
        let coordinator = Coordinator::default();
        let demo = plan(RunKind::Automation, vec![]);
        let prepare = plan(RunKind::Prepare, vec![]);
        let first = coordinator
            .try_admit(&prepare, RunSource::App, Arc::new(AtomicBool::new(false)))
            .unwrap();
        for source in [RunSource::App, RunSource::Hotkey, RunSource::StreamDeck] {
            let error = coordinator
                .try_admit(&demo, source, Arc::new(AtomicBool::new(false)))
                .err()
                .unwrap();
            assert_eq!(
                error,
                "Prepare is still running. Wait for it to finish or cancel it first."
            );
        }
        assert!(coordinator.ensure_idle().is_err());
        assert_eq!(coordinator.status().unwrap().kind, RunKind::Prepare);
        assert!(coordinator.cancel_active());
        assert!(first.cancel.load(Ordering::SeqCst));
        drop(first);
        assert!(coordinator.status().is_none());
        assert!(!coordinator.cancel_active());
        assert!(coordinator
            .try_admit(&demo, RunSource::Hotkey, Arc::new(AtomicBool::new(false)))
            .is_ok());
    }

    #[test]
    fn untrusted_launches_need_review_and_hotkeys_refuse_them() {
        let coordinator = Coordinator::default();
        let trust = MemoryTrust::default();
        let launching = plan(
            RunKind::Automation,
            vec![step("a", "Editor", launch("/bin/editor", false))],
        );

        for source in [RunSource::Hotkey, RunSource::StreamDeck] {
            let error = coordinator
                .preflight(launching.clone(), source, &trust)
                .err()
                .unwrap();
            assert!(error.starts_with("Review required"), "{error}");
        }

        let Preflight::Review(review) = coordinator
            .preflight(launching.clone(), RunSource::App, &trust)
            .unwrap()
        else {
            panic!("expected a review");
        };
        assert_eq!(review.launches.len(), 1);
        assert_eq!(review.launches[0].spec.args, ["--demo"]);

        // The approval hands back the exact reviewed plan, once.
        let (reviewed, hash) = coordinator.take_review(&review.review_id).unwrap();
        assert_eq!(reviewed, launching);
        assert!(coordinator.take_review(&review.review_id).is_err());

        trust.trust(&reviewed.project_identity, &hash).unwrap();
        assert!(matches!(
            coordinator
                .preflight(launching.clone(), RunSource::Hotkey, &trust)
                .unwrap(),
            Preflight::Ready(_)
        ));

        // Any change to a launch needs a fresh review.
        let mut changed = launching.clone();
        if let PlanAction::LaunchApp(spec) = &mut changed.steps[0].action {
            spec.args.push("--other".into());
        }
        assert!(coordinator
            .preflight(changed, RunSource::Hotkey, &trust)
            .is_err());

        // Trust is per project.
        let mut elsewhere = launching.clone();
        elsewhere.project_identity = "/other".into();
        assert!(coordinator
            .preflight(elsewhere, RunSource::Hotkey, &trust)
            .is_err());
    }

    #[test]
    fn plans_without_launches_need_no_review() {
        let coordinator = Coordinator::default();
        let sites = plan(
            RunKind::Automation,
            vec![step("a", "Docs", site("https://snipsy.dev"))],
        );
        assert!(plan_hash(&sites).is_none());
        assert!(matches!(
            coordinator
                .preflight(sites, RunSource::Hotkey, &MemoryTrust::default())
                .unwrap(),
            Preflight::Ready(_)
        ));
    }

    #[test]
    fn dismissed_reviews_cannot_be_approved() {
        let coordinator = Coordinator::default();
        let launching = plan(
            RunKind::Automation,
            vec![step("a", "Editor", launch("/bin/editor", false))],
        );
        let Preflight::Review(review) = coordinator
            .preflight(launching, RunSource::App, &MemoryTrust::default())
            .unwrap()
        else {
            panic!("expected a review");
        };
        coordinator.dismiss_review(&review.review_id);
        assert!(coordinator.take_review(&review.review_id).is_err());
    }

    #[test]
    fn prepare_ids_are_checked_before_anything_runs() {
        let exists = |id: &str| id != "gone";
        assert!(validate_prepare_ids(&[], exists)
            .unwrap_err()
            .contains("no automations"));
        assert_eq!(
            validate_prepare_ids(&["a".into(), "a".into()], exists).unwrap_err(),
            "Prepare lists automation \"a\" twice."
        );
        assert!(validate_prepare_ids(&["a".into(), "gone".into()], exists)
            .unwrap_err()
            .contains("no longer exists (gone)"));
        assert!(validate_prepare_ids(&["../escape".into()], |_| true).is_err());
        assert!(validate_prepare_ids(&["a".into(), "b".into()], exists).is_ok());
    }

    #[test]
    fn launch_paths_resolve_against_the_project_folder() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join("tools")).unwrap();
        std::fs::create_dir_all(project.path().join("src")).unwrap();
        std::fs::write(project.path().join("tools").join("app.exe"), b"").unwrap();

        let spec = resolve_launch(
            project.path(),
            " tools/app.exe ",
            &["a b".into()],
            Some("src"),
            true,
        )
        .unwrap();
        assert!(spec.program.ends_with("app.exe"), "{}", spec.program);
        assert!(Path::new(&spec.program).is_absolute());
        assert!(spec.working_dir.ends_with("src"));
        assert_eq!(spec.args, ["a b"]);
        assert!(spec.skip_if_running);

        let default_dir =
            resolve_launch(project.path(), "tools/app.exe", &[], None, false).unwrap();
        assert_eq!(default_dir.working_dir, canonical_display(project.path()));

        assert_eq!(
            resolve_launch(project.path(), "tools/missing.exe", &[], None, false).unwrap_err(),
            "Program not found: tools/missing.exe"
        );
        assert_eq!(
            resolve_launch(project.path(), "tools/app.exe", &[], Some("nope"), false).unwrap_err(),
            "Working folder not found: nope"
        );
        assert!(resolve_launch(project.path(), "  ", &[], None, false).is_err());
    }

    #[test]
    fn wait_targets_validate_and_default_their_timeout() {
        let (target, timeout) = resolve_wait(
            WaitForTarget::Url,
            Some(" http://localhost:5173 "),
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            target,
            WaitTarget::Url {
                url: "http://localhost:5173".into()
            }
        );
        assert_eq!(timeout, Duration::from_secs(30));
        let (target, timeout) =
            resolve_wait(WaitForTarget::Port, None, None, Some(5432), Some(10)).unwrap();
        assert_eq!(
            target,
            WaitTarget::Port {
                host: "localhost".into(),
                port: 5432
            }
        );
        assert_eq!(timeout, Duration::from_secs(1));
        assert!(resolve_wait(WaitForTarget::Port, None, None, None, None).is_err());
        assert!(resolve_wait(WaitForTarget::Port, None, None, Some(0), None).is_err());
        assert!(resolve_wait(WaitForTarget::Url, Some("ftp://x"), None, None, None).is_err());
    }

    #[test]
    fn invalid_actions_fail_planning_with_their_place() {
        let project = tempfile::tempdir().unwrap();
        let script = Script {
            id: "a".into(),
            title: "Setup".into(),
            description: String::new(),
            hotkey: None,
            contribution_groups: vec![crate::models::AutomationContributionGroup {
                id: "g".into(),
                title: "G".into(),
                contributions: vec![
                    AutomationContribution::OpenSite {
                        id: "s".into(),
                        title: None,
                        url: "https://snipsy.dev".into(),
                    },
                    AutomationContribution::LaunchApp {
                        id: "l".into(),
                        title: None,
                        path: "missing-app-for-snipsy-tests".into(),
                        args: vec![],
                        working_dir: None,
                        skip_if_running: false,
                    },
                ],
            }],
            stream_deck_icon: None,
        };
        assert_eq!(
            plan_from_scripts(
                RunKind::Prepare,
                "Prepare".into(),
                project.path(),
                vec![script]
            )
            .unwrap_err(),
            "Setup: Step 1 action 2: Program not found: missing-app-for-snipsy-tests"
        );
    }

    #[test]
    fn file_trust_store_remembers_per_project_and_hash() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileTrustStore::new(dir.path().join("nested").join(TRUST_FILE));
        assert!(!store.is_trusted("/p", "h"));
        store.trust("/p", "h").unwrap();
        store.trust("/p", "h").unwrap();
        assert!(store.is_trusted("/p", "h"));
        assert!(!store.is_trusted("/p", "other"));
        assert!(!store.is_trusted("/q", "h"));
        assert_eq!(store.read().entries.len(), 1);
    }

    #[test]
    fn loopback_detection_only_relaxes_local_hosts() {
        assert!(is_loopback_url("https://localhost:5001/health"));
        assert!(is_loopback_url("https://127.0.0.1/"));
        assert!(is_loopback_url("https://[::1]:8443/"));
        assert!(is_loopback_url("https://app.localhost/"));
        assert!(!is_loopback_url("https://snipsy.dev/"));
        assert!(!is_loopback_url("https://localhost.evil.test/"));
    }
}
