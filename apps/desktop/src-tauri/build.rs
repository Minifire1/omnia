/// Every command the webview may call. Tauri generates an `allow-<name>`
/// permission per entry, and only the ones granted in `capabilities/` are
/// reachable. A command missing here cannot be invoked at all.
const COMMANDS: &[&str] = &["app_info", "preferences", "set_theme"];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
