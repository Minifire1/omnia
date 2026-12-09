//! Thin Tauri wrappers: each command forwards to one `Api` method.
//! Keep logic out of here so it stays testable without a webview.

use omnia_api::{
    ApiError, AppInfo, ApprovalAnswer, AuditChain, AuditExport, AuditFilter, AuditPage, ChatEvent, CloudStatus,
    CloudUsage, Conversation, Grant, KeyCheck, Message, OllamaStatus, Preferences, ThemePreference,
};
use tauri::State;
use tauri::ipc::Channel;

use crate::Core;

#[tauri::command]
pub fn app_info(core: State<'_, Core>) -> Result<AppInfo, ApiError> {
    core.api()?.app_info()
}

#[tauri::command]
pub fn preferences(core: State<'_, Core>) -> Result<Preferences, ApiError> {
    core.api()?.preferences()
}

#[tauri::command]
pub fn set_theme(core: State<'_, Core>, theme: ThemePreference) -> Result<Preferences, ApiError> {
    core.api()?.set_theme(theme)
}

#[tauri::command]
pub fn set_ollama_url(core: State<'_, Core>, url: String) -> Result<Preferences, ApiError> {
    core.api()?.set_ollama_url(&url)
}

#[tauri::command]
pub async fn ollama_status(core: State<'_, Core>) -> Result<OllamaStatus, ApiError> {
    core.api()?.ollama_status().await
}

#[tauri::command]
pub fn conversations(core: State<'_, Core>, query: String) -> Result<Vec<Conversation>, ApiError> {
    core.api()?.conversations(&query)
}

#[tauri::command]
pub fn messages(core: State<'_, Core>, conversation_id: String) -> Result<Vec<Message>, ApiError> {
    core.api()?.messages(&conversation_id)
}

#[tauri::command]
pub async fn send_message(
    core: State<'_, Core>,
    conversation_id: Option<String>,
    provider: String,
    model: String,
    text: String,
    exclude: Vec<String>,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?.send_message(conversation_id.as_deref(), &provider, &model, &text, &exclude, forward(on_event)).await
}

#[tauri::command]
pub async fn retry_reply(
    core: State<'_, Core>,
    conversation_id: String,
    provider: Option<String>,
    model: Option<String>,
    exclude: Vec<String>,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?.retry_reply(&conversation_id, provider.as_deref(), model.as_deref(), &exclude, forward(on_event)).await
}

#[tauri::command]
pub fn stop_reply(core: State<'_, Core>, conversation_id: String) -> Result<bool, ApiError> {
    Ok(core.api()?.stop_reply(&conversation_id))
}

#[tauri::command]
pub fn rename_conversation(
    core: State<'_, Core>,
    conversation_id: String,
    title: String,
) -> Result<Conversation, ApiError> {
    core.api()?.rename_conversation(&conversation_id, &title)
}

#[tauri::command]
pub fn set_conversation_model(
    core: State<'_, Core>,
    conversation_id: String,
    provider: String,
    model: String,
) -> Result<Conversation, ApiError> {
    core.api()?.set_conversation_model(&conversation_id, &provider, &model)
}

#[tauri::command]
pub fn delete_conversation(core: State<'_, Core>, conversation_id: String) -> Result<(), ApiError> {
    core.api()?.delete_conversation(&conversation_id)
}

/// Answers an approval request the core raised. There is deliberately no
/// command that creates a grant directly, and none takes a subject.
#[tauri::command]
pub fn answer_approval(
    core: State<'_, Core>,
    request_id: String,
    answer: ApprovalAnswer,
) -> Result<Option<Grant>, ApiError> {
    core.api()?.answer_approval(&request_id, answer)
}

#[tauri::command]
pub fn grants(core: State<'_, Core>) -> Result<Vec<Grant>, ApiError> {
    core.api()?.grants()
}

#[tauri::command]
pub fn revoke_grant(core: State<'_, Core>, grant_id: String) -> Result<Grant, ApiError> {
    core.api()?.revoke_grant(&grant_id)
}

#[tauri::command]
pub fn audit_log(core: State<'_, Core>, filter: AuditFilter) -> Result<AuditPage, ApiError> {
    core.api()?.audit_log(filter)
}

#[tauri::command]
pub fn verify_audit_log(core: State<'_, Core>) -> Result<AuditChain, ApiError> {
    core.api()?.verify_audit_log()
}

#[tauri::command]
pub fn export_audit_log(core: State<'_, Core>) -> Result<AuditExport, ApiError> {
    core.api()?.export_audit_log()
}

#[tauri::command]
pub async fn cloud_status(core: State<'_, Core>) -> Result<CloudStatus, ApiError> {
    core.api()?.cloud_status().await
}

/// Takes the key once; no command ever returns it.
#[tauri::command]
pub async fn save_anthropic_key(core: State<'_, Core>, key: String) -> Result<CloudStatus, ApiError> {
    core.api()?.save_anthropic_key(&key).await
}

#[tauri::command]
pub async fn check_anthropic_key(core: State<'_, Core>) -> Result<KeyCheck, ApiError> {
    core.api()?.check_anthropic_key().await
}

#[tauri::command]
pub fn remove_anthropic_key(core: State<'_, Core>) -> Result<CloudStatus, ApiError> {
    core.api()?.remove_anthropic_key()
}

#[tauri::command]
pub fn set_spend_cap(core: State<'_, Core>, cents: u32) -> Result<CloudStatus, ApiError> {
    core.api()?.set_spend_cap(cents)
}

#[tauri::command]
pub fn cloud_usage(core: State<'_, Core>) -> Result<CloudUsage, ApiError> {
    core.api()?.cloud_usage()
}

/// Sends reply progress to the webview. If the window is gone the reply
/// still finishes and is saved; there is just nobody to show it to.
fn forward(channel: Channel<ChatEvent>) -> impl FnMut(ChatEvent) + Send {
    move |event| {
        let _ = channel.send(event);
    }
}
