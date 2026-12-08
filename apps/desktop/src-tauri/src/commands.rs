//! Thin Tauri wrappers: each command forwards to one `Api` method.
//! Keep logic out of here so it stays testable without a webview.

use omnia_api::{ApiError, AppInfo, ChatEvent, Conversation, Message, OllamaStatus, Preferences, ThemePreference};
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
    model: String,
    text: String,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?.send_message(conversation_id.as_deref(), &model, &text, forward(on_event)).await
}

#[tauri::command]
pub async fn retry_reply(
    core: State<'_, Core>,
    conversation_id: String,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?.retry_reply(&conversation_id, forward(on_event)).await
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
    model: String,
) -> Result<Conversation, ApiError> {
    core.api()?.set_conversation_model(&conversation_id, &model)
}

#[tauri::command]
pub fn delete_conversation(core: State<'_, Core>, conversation_id: String) -> Result<(), ApiError> {
    core.api()?.delete_conversation(&conversation_id)
}

/// Sends reply progress to the webview. If the window is gone the reply
/// still finishes and is saved; there is just nobody to show it to.
fn forward(channel: Channel<ChatEvent>) -> impl FnMut(ChatEvent) + Send {
    move |event| {
        let _ = channel.send(event);
    }
}
