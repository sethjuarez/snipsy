//! Tauri commands for a project's images. Storage and validation live in
//! `snipsy_core::images`, shared with the CLI.

use std::path::Path;

use tauri_plugin_auditaur::IpcTraceContext;

pub use snipsy_core::images::*;

/// Copy an image file into the project, reusing an identical image if present.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub async fn import_image(
    project_path: String,
    source_file_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<ProjectImage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        import_image_file(Path::new(&project_path), Path::new(&source_file_path))
    })
    .await
    .map_err(|e| format!("Image import failed: {e}"))?
}

/// Store image bytes sent by the UI, such as a pasted screenshot.
#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err, skip(data_base64))]
pub async fn import_image_data(
    project_path: String,
    name: String,
    data_base64: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<ProjectImage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = decode_image_data(&data_base64)?;
        import_image_bytes(Path::new(&project_path), &name, &bytes)
    })
    .await
    .map_err(|e| format!("Image import failed: {e}"))?
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub async fn list_project_images(
    project_path: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<Vec<ProjectImage>, String> {
    tauri::async_runtime::spawn_blocking(move || list_images_reporting(Path::new(&project_path), |key, error| {
            tracing::warn!(%key, %error, "Skipping unreadable project image")
        }))
        .await
        .map_err(|e| format!("Listing images failed: {e}"))?
}

#[tauri::command]
#[tauri_plugin_auditaur::instrument_ipc(err)]
pub async fn delete_project_image(
    project_path: String,
    key: String,
    auditaur_trace_context: Option<IpcTraceContext>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || delete_image(Path::new(&project_path), &key))
        .await
        .map_err(|e| format!("Deleting image failed: {e}"))?
}

/// Decodes base64 image data, refusing oversized payloads before decoding.
fn decode_image_data(data_base64: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let max_encoded_len = (MAX_IMAGE_BYTES as usize).div_ceil(3) * 4;
    if data_base64.len() > max_encoded_len {
        return Err(too_large());
    }
    base64::engine::general_purpose::STANDARD
        .decode(data_base64)
        .map_err(|e| format!("Invalid image data: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_base64_image_data() {
        use base64::Engine;
        let bytes = b"\x89PNG data".to_vec();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
        assert_eq!(decode_image_data(&encoded).unwrap(), bytes);
        assert!(decode_image_data("not base64!")
            .unwrap_err()
            .contains("Invalid image data"));
        let oversized = "A".repeat((MAX_IMAGE_BYTES as usize).div_ceil(3) * 4 + 4);
        assert!(decode_image_data(&oversized).unwrap_err().contains("25 MB"));
    }

    #[test]
    fn images_travel_with_project_exports() {
        let source = tempfile::tempdir().unwrap();
        std::fs::write(source.path().join("project.json"), r#"{"name":"Demo","description":""}"#).unwrap();
        std::fs::write(source.path().join("text-snippets.json"), "[]").unwrap();
        std::fs::write(source.path().join("video-snippets.json"), "[]").unwrap();
        let bytes = {
            let mut bytes = Vec::new();
            image::RgbaImage::from_pixel(4, 3, image::Rgba([9, 0, 0, 255]))
                .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
                .unwrap();
            bytes
        };
        import_image_bytes(source.path(), "diagram.png", &bytes).unwrap();
        let out = tempfile::tempdir().unwrap();
        let archive = out.path().join("demo.zip");
        let dest = out.path().join("imported");

        crate::project_archive::write_project_archive(source.path(), &archive).unwrap();
        crate::project_archive::extract_project_archive(&archive, &dest).unwrap();

        let listed = list_images(&dest).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].key.as_str(), listed[0].width),
            ("diagram.png", 4)
        );
        assert_eq!(std::fs::read(&listed[0].absolute_path).unwrap(), bytes);
    }
}
