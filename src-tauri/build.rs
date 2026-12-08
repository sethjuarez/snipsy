fn main() {
    strip_external_bin();
    tauri_build::build();
}

/// tauri-build copies `bundle.externalBin` sidecars next to the compiled app
/// (target/<profile>/snipsy-cli[.exe]) and fails if they don't exist. That
/// path is the same one cargo writes the workspace's own `snipsy-cli` binary
/// to, so `cargo test --workspace` would race and could run the sidecar copy.
/// The sidecar only matters for the installer, which the Tauri CLI bundles
/// straight from tauri.conf.json, so hide it from this build script only.
fn strip_external_bin() {
    let mut config: serde_json::Value = std::env::var("TAURI_CONFIG")
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if !config.is_object() {
        config = serde_json::json!({});
    }
    let bundle = config
        .as_object_mut()
        .unwrap()
        .entry("bundle")
        .or_insert_with(|| serde_json::json!({}));
    if !bundle.is_object() {
        *bundle = serde_json::json!({});
    }
    bundle["externalBin"] = serde_json::json!([]);
    // Only this build-script process sees the change.
    std::env::set_var("TAURI_CONFIG", config.to_string());
}
