//! Thin Tauri wrappers: each command forwards to one `Api` method.
//! Keep logic out of here so it stays testable without a webview.

use omnia_api::{
    ApiError, AppInfo, ApprovalAnswer, AuditChain, AuditExport, AuditFilter, AuditPage, ChatEvent, CloudStatus,
    CloudUsage, Conversation, DataExport, Diagnostics, Folder, Grant, KeyCheck, Message, Note, NoteSummary,
    NoteVersion, NoteVersionText, NotesExport, OllamaStatus, Preferences, ReplyLength, SearchHit, SearchIndexStatus,
    ThemePreference,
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
pub fn set_reply_length(core: State<'_, Core>, length: ReplyLength) -> Result<Preferences, ApiError> {
    core.api()?.set_reply_length(length)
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

// One argument per field the UI sends; a struct would only rename them.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn send_message(
    core: State<'_, Core>,
    conversation_id: Option<String>,
    provider: String,
    model: String,
    text: String,
    notes: Vec<String>,
    exclude: Vec<String>,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?
        .send_message(conversation_id.as_deref(), &provider, &model, &text, &notes, &exclude, forward(on_event))
        .await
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
pub async fn edit_message(
    core: State<'_, Core>,
    conversation_id: String,
    message_id: String,
    text: String,
    exclude: Vec<String>,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?.edit_message(&conversation_id, &message_id, &text, &exclude, forward(on_event)).await
}

#[tauri::command]
pub async fn continue_reply(
    core: State<'_, Core>,
    conversation_id: String,
    exclude: Vec<String>,
    on_event: Channel<ChatEvent>,
) -> Result<Message, ApiError> {
    core.api()?.continue_reply(&conversation_id, &exclude, forward(on_event)).await
}

#[tauri::command]
pub fn stop_reply(core: State<'_, Core>, conversation_id: String) -> Result<bool, ApiError> {
    Ok(core.api()?.stop_reply(&conversation_id))
}

#[tauri::command]
pub async fn name_conversation(
    core: State<'_, Core>,
    conversation_id: String,
) -> Result<Option<Conversation>, ApiError> {
    core.api()?.name_conversation(&conversation_id).await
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

#[tauri::command]
pub fn folders(core: State<'_, Core>) -> Result<Vec<Folder>, ApiError> {
    core.api()?.folders()
}

#[tauri::command]
pub fn create_folder(core: State<'_, Core>, parent_id: Option<String>, name: String) -> Result<Folder, ApiError> {
    core.api()?.create_folder(parent_id.as_deref(), &name)
}

#[tauri::command]
pub fn rename_folder(core: State<'_, Core>, folder_id: String, name: String) -> Result<Folder, ApiError> {
    core.api()?.rename_folder(&folder_id, &name)
}

#[tauri::command]
pub fn delete_folder(core: State<'_, Core>, folder_id: String) -> Result<(), ApiError> {
    core.api()?.delete_folder(&folder_id)
}

#[tauri::command]
pub fn notes(core: State<'_, Core>) -> Result<Vec<NoteSummary>, ApiError> {
    core.api()?.notes()
}

#[tauri::command]
pub fn note(core: State<'_, Core>, note_id: String) -> Result<Note, ApiError> {
    core.api()?.note(&note_id)
}

#[tauri::command]
pub fn create_note(core: State<'_, Core>, folder_id: Option<String>, title: String) -> Result<Note, ApiError> {
    core.api()?.create_note(folder_id.as_deref(), &title)
}

#[tauri::command]
pub fn save_note(
    core: State<'_, Core>,
    note_id: String,
    base_revision: i64,
    title: String,
    body: String,
) -> Result<Note, ApiError> {
    core.api()?.save_note(&note_id, base_revision, &title, &body)
}

#[tauri::command]
pub fn move_note(core: State<'_, Core>, note_id: String, folder_id: Option<String>) -> Result<Note, ApiError> {
    core.api()?.move_note(&note_id, folder_id.as_deref())
}

#[tauri::command]
pub fn delete_note(core: State<'_, Core>, note_id: String) -> Result<(), ApiError> {
    core.api()?.delete_note(&note_id)
}

#[tauri::command]
pub fn note_history(core: State<'_, Core>, note_id: String) -> Result<Vec<NoteVersion>, ApiError> {
    core.api()?.note_history(&note_id)
}

#[tauri::command]
pub fn note_version(core: State<'_, Core>, version_id: String) -> Result<NoteVersionText, ApiError> {
    core.api()?.note_version(&version_id)
}

#[tauri::command]
pub fn restore_note_version(
    core: State<'_, Core>,
    note_id: String,
    version_id: String,
    base_revision: i64,
) -> Result<Note, ApiError> {
    core.api()?.restore_note_version(&note_id, &version_id, base_revision)
}

#[tauri::command]
pub fn search_notes(core: State<'_, Core>, query: String) -> Result<Vec<SearchHit>, ApiError> {
    core.api()?.search_notes(&query)
}

#[tauri::command]
pub fn search_index_status(core: State<'_, Core>) -> Result<SearchIndexStatus, ApiError> {
    core.api()?.search_index_status()
}

#[tauri::command]
pub fn rebuild_search_index(core: State<'_, Core>) -> Result<SearchIndexStatus, ApiError> {
    core.api()?.rebuild_search_index()
}

#[tauri::command]
pub fn export_note(core: State<'_, Core>, note_id: String) -> Result<NotesExport, ApiError> {
    core.api()?.export_note(&note_id)
}

#[tauri::command]
pub fn export_notes(core: State<'_, Core>, folder_id: Option<String>) -> Result<NotesExport, ApiError> {
    core.api()?.export_notes(folder_id.as_deref())
}

#[tauri::command]
pub fn trashed_notes(core: State<'_, Core>) -> Result<Vec<NoteSummary>, ApiError> {
    core.api()?.trashed_notes()
}

#[tauri::command]
pub fn trash_note(core: State<'_, Core>, note_id: String) -> Result<Note, ApiError> {
    core.api()?.trash_note(&note_id)
}

#[tauri::command]
pub fn restore_note(core: State<'_, Core>, note_id: String) -> Result<Note, ApiError> {
    core.api()?.restore_note(&note_id)
}

#[tauri::command]
pub fn empty_trash(core: State<'_, Core>) -> Result<u32, ApiError> {
    core.api()?.empty_trash()
}

#[tauri::command]
pub fn finish_welcome(core: State<'_, Core>) -> Result<Preferences, ApiError> {
    core.api()?.finish_welcome()
}

#[tauri::command]
pub fn save_reply_as_note(
    core: State<'_, Core>,
    message_id: String,
    folder_id: Option<String>,
) -> Result<Note, ApiError> {
    core.api()?.save_reply_as_note(&message_id, folder_id.as_deref())
}

#[tauri::command]
pub fn export_all_data(core: State<'_, Core>) -> Result<DataExport, ApiError> {
    core.api()?.export_all_data()
}

#[tauri::command]
pub async fn diagnostics(core: State<'_, Core>) -> Result<Diagnostics, ApiError> {
    core.api()?.diagnostics().await
}

#[tauri::command]
pub async fn save_diagnostics(core: State<'_, Core>) -> Result<DataExport, ApiError> {
    core.api()?.save_diagnostics().await
}

/// Sends reply progress to the webview. If the window is gone the reply
/// still finishes and is saved; there is just nobody to show it to.
fn forward(channel: Channel<ChatEvent>) -> impl FnMut(ChatEvent) + Send {
    move |event| {
        let _ = channel.send(event);
    }
}
