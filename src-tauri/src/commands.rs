use std::fs;
use std::path::PathBuf;

use crate::models::{
    Project, ProjectData, ProjectVariable, Script, TextSnippet, VideoSnippet, TOKEN_GRAMMAR,
};
use tauri_plugin_auditaur::IpcTraceContext;

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn create_project(
    path: String,
    name: String,
    description: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<ProjectData, String> {
    let project_dir = PathBuf::from(&path);
    if project_dir.join("project.json").exists() {
        return Err("This folder already has a Snipsy project. Use Open Project instead.".into());
    }
    fs::create_dir_all(&project_dir).map_err(|e| format!("Failed to create directory: {e}"))?;

    let project = Project {
        name,
        description,
        token_grammar: Some(TOKEN_GRAMMAR),
        ..Project::default()
    };

    let project_json = serde_json::to_string_pretty(&project)
        .map_err(|e| format!("Failed to serialize project: {e}"))?;
    fs::write(project_dir.join("project.json"), project_json)
        .map_err(|e| format!("Failed to write project.json: {e}"))?;

    let empty_text: Vec<TextSnippet> = vec![];
    let text_json = serde_json::to_string_pretty(&empty_text)
        .map_err(|e| format!("Failed to serialize text snippets: {e}"))?;
    fs::write(project_dir.join("text-snippets.json"), text_json)
        .map_err(|e| format!("Failed to write text-snippets.json: {e}"))?;

    let empty_video: Vec<VideoSnippet> = vec![];
    let video_json = serde_json::to_string_pretty(&empty_video)
        .map_err(|e| format!("Failed to serialize video snippets: {e}"))?;
    fs::write(project_dir.join("video-snippets.json"), video_json)
        .map_err(|e| format!("Failed to write video-snippets.json: {e}"))?;

    // Create videos/ and automations/ directories
    fs::create_dir_all(project_dir.join("videos"))
        .map_err(|e| format!("Failed to create videos dir: {e}"))?;
    fs::create_dir_all(project_dir.join("automations"))
        .map_err(|e| format!("Failed to create automations dir: {e}"))?;

    Ok(ProjectData {
        project,
        text_snippets: empty_text,
        video_snippets: empty_video,
    })
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn open_project(
    path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<ProjectData, String> {
    load_project_data(&PathBuf::from(&path))
}

/// Reads and parses a project folder exactly as opening it does.
pub fn load_project_data(project_dir: &std::path::Path) -> Result<ProjectData, String> {
    let project_json = fs::read_to_string(project_dir.join("project.json"))
        .map_err(|e| format!("Failed to read project.json: {e}"))?;
    let project: Project = serde_json::from_str(&project_json)
        .map_err(|e| format!("Failed to parse project.json: {e}"))?;

    let text_json = fs::read_to_string(project_dir.join("text-snippets.json"))
        .map_err(|e| format!("Failed to read text-snippets.json: {e}"))?;
    let text_snippets: Vec<TextSnippet> = serde_json::from_str(&text_json)
        .map_err(|e| format!("Failed to parse text-snippets.json: {e}"))?;

    let video_json = fs::read_to_string(project_dir.join("video-snippets.json"))
        .map_err(|e| format!("Failed to read video-snippets.json: {e}"))?;
    let video_snippets: Vec<VideoSnippet> = serde_json::from_str(&video_json)
        .map_err(|e| format!("Failed to parse video-snippets.json: {e}"))?;

    Ok(ProjectData {
        project,
        text_snippets,
        video_snippets,
    })
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_project(
    path: String,
    name: String,
    description: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Project, String> {
    let project_dir = PathBuf::from(&path);
    if !project_dir.join("project.json").is_file() {
        return Err("No Snipsy project found in this folder.".into());
    }
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Project name cannot be empty.".into());
    }
    let description = description.trim().to_string();
    update_project_file(&project_dir, |fields| {
        fields.insert("name".into(), name.into());
        fields.insert("description".into(), description.into());
    })
}

/// Replaces the project's `{{var:name}}` values.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_project_variables(
    path: String,
    variables: Vec<ProjectVariable>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Project, String> {
    let variables: Vec<ProjectVariable> = variables
        .into_iter()
        .map(|variable| ProjectVariable {
            name: variable.name.trim().to_string(),
            value: variable.value,
            description: variable
                .description
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty()),
        })
        .collect();
    validate_variables(&variables)?;
    let project_dir = PathBuf::from(&path);
    if !project_dir.join("project.json").is_file() {
        return Err("No Snipsy project found in this folder.".into());
    }
    let value = serde_json::to_value(&variables)
        .map_err(|e| format!("Failed to serialize variables: {e}"))?;
    update_project_file(&project_dir, |fields| {
        if variables.is_empty() {
            fields.remove("variables");
        } else {
            fields.insert("variables".into(), value);
        }
    })
}

pub fn validate_variables(variables: &[ProjectVariable]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for variable in variables {
        if !crate::snippet_text::is_variable_name(&variable.name) {
            return Err(format!(
                "Invalid variable name \"{}\": use a-z, 0-9, - and _, starting with a letter or digit.",
                variable.name
            ));
        }
        if !seen.insert(variable.name.as_str()) {
            return Err(format!("Variable \"{}\" is defined twice.", variable.name));
        }
    }
    Ok(())
}

/// Variables from `project.json`, checked so a hand-edited file can't make a
/// `{{var:...}}` token ambiguous.
pub fn load_project_variables(
    project_dir: &std::path::Path,
) -> Result<Vec<ProjectVariable>, String> {
    let _lock = project_file_lock();
    let json = fs::read_to_string(project_dir.join("project.json"))
        .map_err(|e| format!("Failed to read project.json: {e}"))?;
    #[derive(serde::Deserialize)]
    struct VariablesOnly {
        #[serde(default)]
        variables: Vec<ProjectVariable>,
    }
    let project: VariablesOnly =
        serde_json::from_str(&json).map_err(|e| format!("Failed to parse project.json: {e}"))?;
    validate_variables(&project.variables)?;
    Ok(project.variables)
}

fn project_file_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Read-modify-writes `project.json`, keeping fields this build doesn't know
/// about, and replaces the file atomically so readers never see half a file.
fn update_project_file(
    project_dir: &std::path::Path,
    patch: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>),
) -> Result<Project, String> {
    let _lock = project_file_lock();
    let path = project_dir.join("project.json");
    let json =
        fs::read_to_string(&path).map_err(|e| format!("Failed to read project.json: {e}"))?;
    let mut value: serde_json::Value =
        serde_json::from_str(&json).map_err(|e| format!("Failed to parse project.json: {e}"))?;
    let fields = value
        .as_object_mut()
        .ok_or("project.json must contain a JSON object.")?;
    patch(fields);
    fields
        .entry("tokenGrammar")
        .or_insert_with(|| TOKEN_GRAMMAR.into());
    let project: Project = serde_json::from_value(value.clone())
        .map_err(|e| format!("Failed to update project.json: {e}"))?;
    let json = serde_json::to_string_pretty(&value)
        .map_err(|e| format!("Failed to serialize project: {e}"))?;
    let temp = project_dir.join("project.json.tmp");
    fs::write(&temp, json).map_err(|e| format!("Failed to write project.json: {e}"))?;
    fs::rename(&temp, &path).map_err(|e| {
        let _ = fs::remove_file(&temp);
        format!("Failed to write project.json: {e}")
    })?;
    Ok(project)
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_text_snippets(
    path: String,
    snippets: Vec<TextSnippet>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    let project_dir = PathBuf::from(&path);
    let json = serde_json::to_string_pretty(&snippets)
        .map_err(|e| format!("Failed to serialize text snippets: {e}"))?;
    fs::write(project_dir.join("text-snippets.json"), json)
        .map_err(|e| format!("Failed to write text-snippets.json: {e}"))?;
    Ok(())
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_video_snippets(
    path: String,
    snippets: Vec<VideoSnippet>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    let project_dir = PathBuf::from(&path);
    let json = serde_json::to_string_pretty(&snippets)
        .map_err(|e| format!("Failed to serialize video snippets: {e}"))?;
    fs::write(project_dir.join("video-snippets.json"), json)
        .map_err(|e| format!("Failed to write video-snippets.json: {e}"))?;
    Ok(())
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn import_video(
    project_path: String,
    source_file_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<String, String> {
    let (file_name, _, _) = import_video_file(
        &PathBuf::from(&project_path),
        &PathBuf::from(&source_file_path),
    )?;
    Ok(format!("videos/{file_name}"))
}

fn import_video_file(
    project_dir: &std::path::Path,
    source: &std::path::Path,
) -> Result<(String, PathBuf, PathBuf), String> {
    if !source.exists() {
        return Err(format!("Source file does not exist: {}", source.display()));
    }

    let videos_dir = project_dir.join("videos");
    fs::create_dir_all(&videos_dir)
        .map_err(|e| format!("Failed to create videos directory: {e}"))?;
    let file_name = source
        .file_name()
        .ok_or("Invalid source file name")?
        .to_string_lossy()
        .to_string();
    let dest = videos_dir.join(&file_name);
    fs::copy(source, &dest).map_err(|e| format!("Failed to copy video file: {e}"))?;
    // A re-import replaces the video, so drop its old thumbnail for regeneration.
    if let Ok(thumb) = thumbnail_path_for(project_dir, &format!("videos/{file_name}")) {
        let _ = fs::remove_file(thumb);
    }
    Ok((file_name, dest, videos_dir))
}

/// Largest thumbnail payload accepted from the frontend.
const MAX_THUMBNAIL_BYTES: usize = 5 * 1024 * 1024;

/// Path of the thumbnail JPEG for a video stored under `<project>/videos/`.
fn thumbnail_path_for(
    project_dir: &std::path::Path,
    relative_path: &str,
) -> Result<PathBuf, String> {
    let relative = std::path::Path::new(relative_path);
    let mut components = relative.components();
    let in_videos_dir = matches!(
        (components.next(), components.next(), components.next()),
        (
            Some(std::path::Component::Normal(dir)),
            Some(std::path::Component::Normal(_)),
            None
        ) if dir == "videos"
    );
    if !in_videos_dir {
        return Err(format!("Not an imported video path: {relative_path}"));
    }
    let video_path = project_dir.join(relative);
    if !video_path.is_file() {
        return Err(format!("Video file not found: {relative_path}"));
    }
    let stem = video_path
        .file_stem()
        .ok_or("Video file has no name")?
        .to_string_lossy()
        .to_string();
    Ok(project_dir
        .join("videos")
        .join("thumbnails")
        .join(format!("{stem}.jpg")))
}

fn write_video_thumbnail(
    project_dir: &std::path::Path,
    relative_path: &str,
    jpeg: &[u8],
) -> Result<PathBuf, String> {
    if jpeg.len() > MAX_THUMBNAIL_BYTES {
        return Err("Thumbnail image is too large".into());
    }
    if !jpeg.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Err("Thumbnail must be a JPEG image".into());
    }
    let thumb_path = thumbnail_path_for(project_dir, relative_path)?;
    if let Some(dir) = thumb_path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Failed to create thumbnails dir: {e}"))?;
    }
    fs::write(&thumb_path, jpeg).map_err(|e| format!("Failed to save thumbnail: {e}"))?;
    Ok(thumb_path)
}

/// Save a JPEG thumbnail captured by the webview for an imported video.
/// Returns the absolute path of the saved thumbnail.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_video_thumbnail(
    project_path: String,
    relative_path: String,
    jpeg_base64: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<String, String> {
    use base64::Engine;
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(jpeg_base64.as_bytes())
        .map_err(|e| format!("Invalid thumbnail data: {e}"))?;
    let path = write_video_thumbnail(&PathBuf::from(&project_path), &relative_path, &jpeg)?;
    Ok(path.to_string_lossy().to_string())
}

/// Get the average frame rate (FPS) of an MP4/MOV video from its container metadata.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn get_video_fps(
    video_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<f64, String> {
    crate::video_meta::read_video_fps(std::path::Path::new(&video_path))
}

/// Imported video metadata returned to the frontend.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedVideoInfo {
    pub name: String,
    pub relative_path: String,
    pub absolute_path: String,
    pub thumbnail_path: Option<String>,
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn list_imported_videos(
    project_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Vec<ImportedVideoInfo>, String> {
    let project_dir = PathBuf::from(&project_path);
    let videos_dir = project_dir.join("videos");
    if !videos_dir.exists() {
        return Ok(vec![]);
    }

    let thumbs_dir = videos_dir.join("thumbnails");
    let video_extensions = ["mp4", "mkv", "avi", "mov", "webm", "wmv"];

    let mut videos = Vec::new();
    let entries =
        fs::read_dir(&videos_dir).map_err(|e| format!("Failed to read videos directory: {e}"))?;

    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read directory entry: {e}"))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !video_extensions.contains(&ext.as_str()) {
            continue;
        }

        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let thumb = thumbs_dir.join(format!("{stem}.jpg"));

        videos.push(ImportedVideoInfo {
            name: name.clone(),
            relative_path: format!("videos/{name}"),
            absolute_path: path.to_string_lossy().to_string(),
            thumbnail_path: if thumb.exists() {
                Some(thumb.to_string_lossy().to_string())
            } else {
                None
            },
        });
    }

    videos.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(videos)
}

/// Delete an imported video file and its thumbnail from the project.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn delete_video(
    project_path: String,
    relative_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    let project_dir = PathBuf::from(&project_path);
    let video_path = project_dir.join(&relative_path);

    if !video_path.exists() {
        return Err(format!("Video file not found: {relative_path}"));
    }

    // Delete the video file
    fs::remove_file(&video_path).map_err(|e| format!("Failed to delete video: {e}"))?;

    // Delete the thumbnail (best-effort)
    if let Some(stem) = video_path.file_stem().and_then(|s| s.to_str()) {
        let thumb = project_dir
            .join("videos")
            .join("thumbnails")
            .join(format!("{stem}.jpg"));
        let _ = fs::remove_file(thumb);
    }

    Ok(())
}

/// Monitor info returned to the frontend.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfoResult {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale_factor: f64,
}

/// List all available monitors with their positions and dimensions.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn list_monitors(
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Vec<MonitorInfoResult>, String> {
    let monitors = xcap::Monitor::all().map_err(|e| format!("Failed to list monitors: {e}"))?;
    let mut results = Vec::new();
    for (i, m) in monitors.iter().enumerate() {
        results.push(MonitorInfoResult {
            name: {
                let n = m.name().unwrap_or_default();
                if n.is_empty() {
                    format!("Monitor {}", i + 1)
                } else {
                    n
                }
            },
            width: m.width().unwrap_or(0),
            height: m.height().unwrap_or(0),
            x: m.x().unwrap_or(0),
            y: m.y().unwrap_or(0),
            scale_factor: m.scale_factor().unwrap_or(1.0) as f64,
        });
    }
    Ok(results)
}

/// Capture a small preview screenshot of a monitor and return it as a base64-encoded JPEG.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn capture_monitor_preview(
    monitor_name: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<String, String> {
    use base64::Engine;
    use image::imageops::FilterType;
    use std::io::{BufWriter, Cursor};

    let monitors = xcap::Monitor::all().map_err(|e| format!("Failed to list monitors: {e}"))?;
    let monitor = monitors
        .iter()
        .find(|m| m.name().unwrap_or_default() == monitor_name)
        .or_else(|| monitors.first())
        .ok_or("No monitors found")?;

    let img = monitor
        .capture_image()
        .map_err(|e| format!("Capture failed: {e}"))?;

    // Resize to thumbnail (320px wide, maintain aspect ratio)
    let thumb_w = 320u32;
    let thumb_h = (img.height() as f64 * thumb_w as f64 / img.width() as f64) as u32;
    let thumb = image::imageops::resize(&img, thumb_w, thumb_h.max(1), FilterType::Triangle);

    // Encode as JPEG
    let rgb = image::DynamicImage::ImageRgba8(thumb).to_rgb8();
    let mut buf = Vec::new();
    {
        let mut cursor = Cursor::new(&mut buf);
        let writer = BufWriter::new(&mut cursor);
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(writer, 80);
        encoder
            .encode(
                &rgb,
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|e| format!("JPEG encode failed: {e}"))?;
    }

    Ok(base64::engine::general_purpose::STANDARD.encode(&buf))
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_automation(
    project_path: String,
    script: Script,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    let automations_dir = PathBuf::from(&project_path).join("automations");
    fs::create_dir_all(&automations_dir)
        .map_err(|e| format!("Failed to create automations directory: {e}"))?;

    let file_path = automations_dir.join(format!("{}.json", script.id));
    let json = serde_json::to_string_pretty(&script)
        .map_err(|e| format!("Failed to serialize automation: {e}"))?;
    fs::write(file_path, json).map_err(|e| format!("Failed to write automation file: {e}"))?;
    Ok(())
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn load_automations(
    project_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Vec<Script>, String> {
    let mut automations = Vec::new();
    let automations_dir = PathBuf::from(&project_path).join("automations");

    if !automations_dir.exists() {
        return Ok(vec![]);
    }

    let entries = fs::read_dir(&automations_dir)
        .map_err(|e| format!("Failed to read automations directory: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Failed to read directory entry: {e}"))?;
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let content = fs::read_to_string(&path)
                .map_err(|e| format!("Failed to read automation file: {e}"))?;
            let automation: Script = serde_json::from_str(&content)
                .map_err(|e| format!("Failed to parse automation file: {e}"))?;
            automations.push(automation);
        }
    }

    Ok(automations)
}

/// Automation IDs name files in `automations/`, so they can't hold path parts.
pub fn is_safe_automation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Checks and cleans an ordered Prepare list: trimmed, no blanks or repeats,
/// and every ID names an automation in the project.
pub fn normalize_prepare_ids(
    project_dir: &std::path::Path,
    ids: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut cleaned = Vec::new();
    for id in ids {
        let id = id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        if !seen.insert(id.clone()) {
            return Err(format!("Prepare lists automation \"{id}\" twice."));
        }
        if !is_safe_automation_id(&id)
            || !project_dir
                .join("automations")
                .join(format!("{id}.json"))
                .is_file()
        {
            return Err(format!(
                "Automation \"{id}\" doesn't exist in this project."
            ));
        }
        cleaned.push(id);
    }
    Ok(cleaned)
}

fn write_prepare_ids(project_dir: &std::path::Path, ids: Vec<String>) -> Result<Project, String> {
    update_project_file(project_dir, |fields| {
        if ids.is_empty() {
            fields.remove("prepareAutomationIds");
        } else {
            fields.insert("prepareAutomationIds".into(), ids.into());
        }
    })
}

/// Saves which automations Prepare runs, in order.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn save_prepare_automations(
    path: String,
    ids: Vec<String>,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Project, String> {
    let project_dir = PathBuf::from(&path);
    let ids = normalize_prepare_ids(&project_dir, ids)?;
    write_prepare_ids(&project_dir, ids)
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub fn delete_automation(
    project_path: String,
    id: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    let file_path = PathBuf::from(&project_path)
        .join("automations")
        .join(format!("{}.json", id));
    if file_path.exists() {
        fs::remove_file(&file_path)
            .map_err(|e| format!("Failed to delete automation file: {e}"))?;
    }
    let project_dir = PathBuf::from(&project_path);
    let prepare = load_project_data(&project_dir)
        .map(|data| data.project.prepare_automation_ids)
        .unwrap_or_default();
    if prepare.iter().any(|existing| existing == &id) {
        let remaining = prepare
            .into_iter()
            .filter(|existing| existing != &id)
            .collect();
        write_prepare_ids(&project_dir, remaining)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{DeliveryMethod, StreamDeckIcon};
    use tempfile::TempDir;

    #[test]
    fn create_and_open_project() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");

        let result = create_project(
            project_path.to_string_lossy().into_owned(),
            "Test Project".into(),
            "A test description".into(),
            None,
        );
        assert!(result.is_ok());
        let data = result.unwrap();
        assert_eq!(data.project.name, "Test Project");
        assert!(data.text_snippets.is_empty());
        assert!(data.video_snippets.is_empty());

        // Verify files exist
        assert!(project_path.join("project.json").exists());
        assert!(project_path.join("text-snippets.json").exists());
        assert!(project_path.join("video-snippets.json").exists());
        assert!(project_path.join("videos").is_dir());
        assert!(project_path.join("automations").is_dir());

        // Open should return the same data
        let opened = open_project(project_path.to_string_lossy().into_owned(), None);
        assert!(opened.is_ok());
        let opened_data = opened.unwrap();
        assert_eq!(opened_data.project.name, "Test Project");
    }

    #[test]
    fn save_project_updates_name_and_description() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().to_string_lossy().into_owned();
        create_project(path.clone(), "Old".into(), "old".into(), None).unwrap();

        let saved = save_project(
            path.clone(),
            "  New name ".into(),
            " new desc ".into(),
            None,
        )
        .unwrap();
        assert_eq!(saved.name, "New name");
        assert_eq!(saved.description, "new desc");
        let opened = open_project(path, None).unwrap();
        assert_eq!(opened.project, saved);
    }

    #[test]
    fn save_project_rejects_empty_name_and_missing_project() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().to_string_lossy().into_owned();
        assert!(
            save_project(path.clone(), "Name".into(), String::new(), None)
                .unwrap_err()
                .contains("No Snipsy project")
        );

        create_project(path.clone(), "Keep".into(), String::new(), None).unwrap();
        assert!(
            save_project(path.clone(), "   ".into(), String::new(), None)
                .unwrap_err()
                .contains("cannot be empty")
        );
        assert_eq!(open_project(path, None).unwrap().project.name, "Keep");
    }

    fn variable(name: &str, value: &str) -> ProjectVariable {
        ProjectVariable {
            name: name.into(),
            value: value.into(),
            description: None,
        }
    }

    #[test]
    fn renaming_keeps_variables_and_unknown_fields() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().to_string_lossy().into_owned();
        fs::write(
            tmp.path().join("project.json"),
            r#"{"name":"Old","description":"","tokenGrammar":2,"futureField":[1]}"#,
        )
        .unwrap();
        save_project_variables(path.clone(), vec![variable(" host ", "contoso.com")], None)
            .unwrap();
        let saved = save_project(path.clone(), "New".into(), String::new(), None).unwrap();

        assert_eq!(saved.variables, [variable("host", "contoso.com")]);
        assert_eq!(saved.token_grammar, Some(2));
        let raw = fs::read_to_string(tmp.path().join("project.json")).unwrap();
        assert!(raw.contains("futureField"), "{raw}");
        assert!(!tmp.path().join("project.json.tmp").exists());
        assert_eq!(
            load_project_variables(tmp.path()).unwrap(),
            [variable("host", "contoso.com")]
        );
    }

    #[test]
    fn variables_are_validated_on_save_and_load() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().to_string_lossy().into_owned();
        create_project(path.clone(), "P".into(), String::new(), None).unwrap();
        let err =
            save_project_variables(path.clone(), vec![variable("Host", "x")], None).unwrap_err();
        assert!(err.contains("Invalid variable name"), "{err}");
        let err = save_project_variables(
            path.clone(),
            vec![variable("a", "1"), variable("a", "2")],
            None,
        )
        .unwrap_err();
        assert!(err.contains("defined twice"), "{err}");

        fs::write(
            tmp.path().join("project.json"),
            r#"{"name":"P","description":"","variables":[{"name":"a","value":"1"},{"name":"a","value":"2"}]}"#,
        )
        .unwrap();
        assert!(load_project_variables(tmp.path())
            .unwrap_err()
            .contains("defined twice"));

        save_project_variables(path.clone(), Vec::new(), None).unwrap();
        let raw = fs::read_to_string(tmp.path().join("project.json")).unwrap();
        assert!(!raw.contains("variables"), "{raw}");
    }

    #[test]
    fn create_project_refuses_to_overwrite_an_existing_project() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().to_string_lossy().into_owned();
        create_project(path.clone(), "Original".into(), String::new(), None).unwrap();
        fs::write(tmp.path().join("text-snippets.json"), "[\"keep\"]").unwrap();

        let err = create_project(path, "Sample".into(), String::new(), None).unwrap_err();
        assert!(err.contains("already has a Snipsy project"));
        let project = fs::read_to_string(tmp.path().join("project.json")).unwrap();
        assert!(project.contains("Original"));
        assert_eq!(
            fs::read_to_string(tmp.path().join("text-snippets.json")).unwrap(),
            "[\"keep\"]"
        );
    }

    #[test]
    fn save_and_load_text_snippets() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let snippets = vec![TextSnippet {
            id: "ts-1".into(),
            title: "Hello".into(),
            description: "A greeting".into(),
            text: "Hello, world!".into(),
            hotkey: "Ctrl+Shift+1".into(),
            delivery: DeliveryMethod::FastType,
            type_delay: Some(30),
            typo_chance: Some(3),
            type_variation: Some(40),
            shift_enter: None,
            raw: None,
            stream_deck_icon: Some(StreamDeckIcon::Preset {
                value: "code".into(),
                background: Some("#111827".into()),
                foreground: Some("#38bdf8".into()),
            }),
        }];

        save_text_snippets(
            project_path.to_string_lossy().into_owned(),
            snippets.clone(),
            None,
        )
        .unwrap();

        let data = open_project(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!(data.text_snippets.len(), 1);
        assert_eq!(data.text_snippets[0].title, "Hello");
        assert_eq!(data.text_snippets[0].delivery, DeliveryMethod::FastType);
        assert_eq!(data.text_snippets[0].typo_chance, Some(3));
        assert_eq!(data.text_snippets[0].type_variation, Some(40));
        assert!(matches!(
            data.text_snippets[0].stream_deck_icon,
            Some(StreamDeckIcon::Preset { .. })
        ));
    }

    #[test]
    fn save_and_load_video_snippets() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let snippets = vec![VideoSnippet {
            id: "vs-1".into(),
            title: "Build Demo".into(),
            description: "Shows the build".into(),
            video_file: "videos/build.mp4".into(),
            start_time: 0.0,
            end_time: 30.0,
            hotkey: "Ctrl+Shift+2".into(),
            speed: 2.0,
            target_monitor: Some("Primary Monitor".into()),
            end_behavior: None,
            hide_cursor: None,
            background_color: None,
            click_to_play: None,
            muted: None,
            pause_stops: None,
            transition_actions: None,
            stream_deck_icon: None,
        }];

        save_video_snippets(
            project_path.to_string_lossy().into_owned(),
            snippets.clone(),
            None,
        )
        .unwrap();

        let data = open_project(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!(data.video_snippets.len(), 1);
        assert_eq!(data.video_snippets[0].title, "Build Demo");
        assert_eq!(data.video_snippets[0].speed, 2.0);
    }

    #[test]
    fn open_nonexistent_project_errors() {
        let result = open_project("/tmp/nonexistent-project-12345".into(), None);
        assert!(result.is_err());
    }

    #[test]
    fn import_video_copies_file() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        // Create a fake video file
        let source_file = tmp.path().join("test-video.mp4");
        fs::write(&source_file, b"fake video content").unwrap();

        let result = import_video_file(&project_path, &source_file)
            .map(|(file_name, _, _)| format!("videos/{file_name}"));
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "videos/test-video.mp4");

        // Verify the file was copied
        assert!(project_path.join("videos/test-video.mp4").exists());
    }

    #[test]
    fn import_video_nonexistent_source_errors() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let result = import_video_file(
            &project_path,
            std::path::Path::new("/nonexistent/video.mp4"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn delete_video_removes_file() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        // Create a fake video file
        let video_file = project_path.join("videos").join("test.mp4");
        fs::write(&video_file, b"fake video").unwrap();
        assert!(video_file.exists());

        let result = delete_video(
            project_path.to_string_lossy().into_owned(),
            "videos/test.mp4".into(),
            None,
        );
        assert!(result.is_ok());
        assert!(!video_file.exists());
    }

    #[test]
    fn delete_video_removes_thumbnail() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let thumbs_dir = project_path.join("videos").join("thumbnails");
        fs::create_dir_all(&thumbs_dir).unwrap();
        let video_file = project_path.join("videos").join("demo.mp4");
        let thumb_file = thumbs_dir.join("demo.jpg");
        fs::write(&video_file, b"fake video").unwrap();
        fs::write(&thumb_file, b"fake thumb").unwrap();

        let result = delete_video(
            project_path.to_string_lossy().into_owned(),
            "videos/demo.mp4".into(),
            None,
        );
        assert!(result.is_ok());
        assert!(!video_file.exists());
        assert!(!thumb_file.exists());
    }

    const FAKE_JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0xFF, 0xD9];

    fn project_with_video(name: &str) -> (TempDir, PathBuf) {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();
        fs::write(project_path.join("videos").join(name), b"fake video").unwrap();
        (tmp, project_path)
    }

    #[test]
    fn save_video_thumbnail_writes_jpeg_listed_by_imports() {
        use base64::Engine;
        let (_tmp, project_path) = project_with_video("demo.mp4");

        let saved = save_video_thumbnail(
            project_path.to_string_lossy().into_owned(),
            "videos/demo.mp4".into(),
            base64::engine::general_purpose::STANDARD.encode(FAKE_JPEG),
            None,
        )
        .unwrap();

        let expected = project_path
            .join("videos")
            .join("thumbnails")
            .join("demo.jpg");
        assert_eq!(PathBuf::from(&saved), expected);
        assert_eq!(fs::read(&expected).unwrap(), FAKE_JPEG);

        let videos =
            list_imported_videos(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!(videos[0].thumbnail_path.as_deref(), Some(saved.as_str()));
    }

    #[test]
    fn save_video_thumbnail_rejects_non_jpeg() {
        let (_tmp, project_path) = project_with_video("demo.mp4");
        let err =
            write_video_thumbnail(&project_path, "videos/demo.mp4", b"\x89PNG....").unwrap_err();
        assert!(err.contains("JPEG"));
    }

    #[test]
    fn save_video_thumbnail_rejects_paths_outside_videos_dir() {
        let (_tmp, project_path) = project_with_video("demo.mp4");
        fs::write(project_path.join("project-video.mp4"), b"fake").unwrap();
        for path in [
            "../demo.mp4",
            "videos/../project-video.mp4",
            "project-video.mp4",
            "videos/thumbnails/demo.mp4",
        ] {
            assert!(
                write_video_thumbnail(&project_path, path, FAKE_JPEG).is_err(),
                "{path} should be rejected"
            );
        }
    }

    #[test]
    fn save_video_thumbnail_requires_existing_video() {
        let (_tmp, project_path) = project_with_video("demo.mp4");
        let err =
            write_video_thumbnail(&project_path, "videos/missing.mp4", FAKE_JPEG).unwrap_err();
        assert!(err.contains("not found"));
    }

    #[test]
    fn reimport_clears_stale_thumbnail() {
        let (tmp, project_path) = project_with_video("demo.mp4");
        let thumb = write_video_thumbnail(&project_path, "videos/demo.mp4", FAKE_JPEG).unwrap();
        let source = tmp.path().join("demo.mp4");
        fs::write(&source, b"new video").unwrap();

        import_video_file(&project_path, &source).unwrap();

        assert!(!thumb.exists());
        assert_eq!(
            fs::read(project_path.join("videos").join("demo.mp4")).unwrap(),
            b"new video"
        );
    }

    #[test]
    fn delete_video_nonexistent_errors() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let result = delete_video(
            project_path.to_string_lossy().into_owned(),
            "videos/nonexistent.mp4".into(),
            None,
        );
        assert!(result.is_err());
    }

    #[test]
    fn save_and_load_automations() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let script = Script {
            id: "script-1".into(),
            title: "Build Demo Script".into(),
            description: "Runs a build demo".into(),
            hotkey: Some("CmdOrControl+Shift+5".into()),
            contribution_groups: vec![],
            stream_deck_icon: None,
        };

        save_automation(
            project_path.to_string_lossy().into_owned(),
            script.clone(),
            None,
        )
        .unwrap();

        let automations =
            load_automations(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!(automations.len(), 1);
        assert_eq!(automations[0].id, "script-1");
        assert_eq!(automations[0].title, "Build Demo Script");
        assert!(automations[0].contribution_groups.is_empty());
    }

    #[test]
    fn delete_automation_removes_file() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let script = Script {
            id: "script-del".into(),
            title: "To Delete".into(),
            description: "Will be deleted".into(),
            hotkey: None,
            contribution_groups: vec![],
            stream_deck_icon: None,
        };

        save_automation(project_path.to_string_lossy().into_owned(), script, None).unwrap();

        let automations =
            load_automations(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!(automations.len(), 1);

        delete_automation(
            project_path.to_string_lossy().into_owned(),
            "script-del".into(),
            None,
        )
        .unwrap();

        let automations =
            load_automations(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert_eq!(automations.len(), 0);
    }

    #[test]
    fn prepare_list_saves_in_order_and_drops_deleted_automations() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        let path = project_path.to_string_lossy().into_owned();
        create_project(path.clone(), "Test".into(), "Test".into(), None).unwrap();
        for id in ["a", "b"] {
            let script: Script = serde_json::from_value(serde_json::json!({
                "id": id, "title": id, "description": ""
            }))
            .unwrap();
            save_automation(path.clone(), script, None).unwrap();
        }

        let project = save_prepare_automations(
            path.clone(),
            vec![" b ".into(), "a".into(), "".into()],
            None,
        )
        .unwrap();
        assert_eq!(project.prepare_automation_ids, ["b", "a"]);
        assert!(
            save_prepare_automations(path.clone(), vec!["a".into(), "a".into()], None)
                .unwrap_err()
                .contains("twice")
        );
        assert!(save_prepare_automations(path.clone(), vec!["missing".into()], None).is_err());
        assert!(save_prepare_automations(path.clone(), vec!["../a".into()], None).is_err());

        delete_automation(path.clone(), "b".into(), None).unwrap();
        let project = load_project_data(&project_path).unwrap().project;
        assert_eq!(project.prepare_automation_ids, ["a"]);

        delete_automation(path.clone(), "a".into(), None).unwrap();
        let json = fs::read_to_string(project_path.join("project.json")).unwrap();
        assert!(!json.contains("prepareAutomationIds"), "{json}");
    }

    #[test]
    fn load_automations_empty_dir() {
        let tmp = TempDir::new().unwrap();
        let project_path = tmp.path().join("test-project");
        create_project(
            project_path.to_string_lossy().into_owned(),
            "Test".into(),
            "Test".into(),
            None,
        )
        .unwrap();

        let automations =
            load_automations(project_path.to_string_lossy().into_owned(), None).unwrap();
        assert!(automations.is_empty());
    }
}
