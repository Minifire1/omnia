/// Every command the webview may call. Tauri generates an `allow-<name>`
/// permission per entry, and only the ones granted in `capabilities/` are
/// reachable. A command missing here cannot be invoked at all.
const COMMANDS: &[&str] = &[
    "app_info",
    "preferences",
    "set_theme",
    "set_ollama_url",
    "ollama_status",
    "conversations",
    "messages",
    "send_message",
    "retry_reply",
    "stop_reply",
    "rename_conversation",
    "set_conversation_model",
    "delete_conversation",
    "answer_approval",
    "grants",
    "revoke_grant",
    "audit_log",
    "verify_audit_log",
    "export_audit_log",
    "cloud_status",
    "save_anthropic_key",
    "check_anthropic_key",
    "remove_anthropic_key",
    "set_spend_cap",
    "cloud_usage",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
