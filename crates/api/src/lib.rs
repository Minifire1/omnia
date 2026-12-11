//! The command API between the UI and the Rust core.
//!
//! The Tauri shell exposes each public method of [`Api`] as one command and
//! nothing else, so the UI can only do what this crate allows. Every type
//! that crosses the boundary derives `TS`; running `cargo test` regenerates
//! `apps/desktop/src/api/bindings`, and CI fails if the committed copy is
//! out of date.

mod cloud;
mod diagnostics;
mod error;
mod export;
mod notes;
mod permissions;
mod types;

use std::sync::{Arc, Mutex};

use omnia_ai::{Anthropic, Ollama, SecretStore, SystemStore};
use omnia_chat::{Backend, Chat, CloudCall, Outgoing, Spending};
use omnia_kernel::{DataDir, Egress, parse_local_url};
use omnia_knowledge::Notes;
use omnia_security::{AUDIT_LOG_RESOURCE, Action, Permit, Request, Security, Subject as Actor};
use omnia_store::{AuditQuery, Store};

pub use cloud::{
    BudgetInfo, CloudConsent, CloudModelInfo, CloudStatus, CloudUsage, ConsentMessage, KeyCheck, MAX_CAP_CENTS,
    UsageEntry, usd,
};
pub use diagnostics::{DataCounts, Diagnostics};
pub use error::{ApiError, ErrorCode};
pub use export::{DataExport, EXPORT_FORMAT};
pub use notes::{
    Folder, NOTES_EXPORT_RESOURCE, Note, NoteSummary, NoteVersion, NoteVersionText, NotesExport, SearchHit,
    SearchIndexStatus,
};
pub use permissions::{
    ApprovalAnswer, ApprovalChoice, ApprovalRequest, AuditChain, AuditEntry, AuditExport, AuditFilter, AuditPage,
    Grant, Scope, Subject, Tier,
};
pub use types::{
    AppInfo, ChatEvent, Conversation, Message, MessageAttachment, MessageRole, MessageStatus, MessageUsage, ModelInfo,
    OllamaState, OllamaStatus, Preferences, ReplyLength, ThemePreference,
};

/// Bumped on any breaking change to a command or a type in this crate.
pub const API_VERSION: u32 = 8;

/// Audit rows returned per page.
pub const AUDIT_PAGE_SIZE: u32 = 200;

const THEME_KEY: &str = "ui.theme";
const OLLAMA_URL_KEY: &str = "ollama.url";
const DEFAULT_MODEL_KEY: &str = "chat.default_model";
/// Set once the welcome screen has been closed. Any value counts.
const WELCOME_KEY: &str = "app.welcome_done";

pub struct Api {
    store: Arc<Store>,
    chat: Chat,
    notes: Notes,
    security: Security,
    egress: Egress,
    data_dir: DataDir,
    app_version: String,
    /// Where provider keys live: Windows Credential Manager.
    secrets: Box<dyn SecretStore>,
    anthropic: Anthropic,
    spending: Spending,
    /// Whether api.anthropic.com answered last time OMNIA looked.
    online: Mutex<Option<bool>>,
}

/// Where cloud requests go and where their keys are kept. The real API and
/// Windows Credential Manager, unless a test says otherwise.
pub struct CloudConfig {
    pub secrets: Box<dyn SecretStore>,
    /// The API's base address; `None` for the real one.
    pub anthropic_base: Option<omnia_kernel::Url>,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self { secrets: Box::new(SystemStore), anthropic_base: None }
    }
}

impl CloudConfig {
    /// A fake API at `base` (on this PC) and keys kept in memory: for tests
    /// and the end-to-end suite only.
    pub fn in_memory(base: omnia_kernel::Url) -> Self {
        Self { secrets: Box::new(omnia_ai::MemoryStore::default()), anthropic_base: Some(base) }
    }
}

impl Api {
    /// Opens the database in `data_dir` (creating and migrating it if needed).
    pub fn open(data_dir: DataDir, app_version: impl Into<String>) -> Result<Self, ApiError> {
        Self::open_with(data_dir, app_version, CloudConfig::default())
    }

    pub fn open_with(data_dir: DataDir, app_version: impl Into<String>, cloud: CloudConfig) -> Result<Self, ApiError> {
        data_dir.ensure()?;
        let store = Arc::new(Store::open(&data_dir.database_path())?);
        let chat = Chat::new(store.clone())?;
        let notes = Notes::new(store.clone(), std::sync::Arc::new(system_now_ms));
        // Checks the audit chain; a broken chain is reported, not fatal.
        let security = Security::open(store.clone())?;
        let egress = Egress::new();
        let anthropic = match cloud.anthropic_base {
            Some(base) => Anthropic::with_base(egress.clone(), base),
            None => Anthropic::new(egress.clone()),
        };
        // A saved key is registered with the log redactor before anything
        // could print it.
        if let Ok(Some(key)) = cloud.secrets.get(omnia_ai::anthropic::PROVIDER) {
            omnia_kernel::register_secret(&key);
        }
        Ok(Self {
            store,
            chat,
            notes,
            security,
            egress,
            data_dir,
            app_version: app_version.into(),
            secrets: cloud.secrets,
            anthropic,
            spending: Spending::default(),
            online: Mutex::new(None),
        })
    }

    pub fn app_info(&self) -> Result<AppInfo, ApiError> {
        Ok(AppInfo {
            api_version: API_VERSION,
            app_version: self.app_version.clone(),
            schema_version: self.store.schema_version()?,
            data_dir: self.data_dir.root().display().to_string(),
            logs_dir: self.data_dir.logs_dir().display().to_string(),
            audit_chain: self.security.chain_status().into(),
        })
    }

    pub fn preferences(&self) -> Result<Preferences, ApiError> {
        let theme = match self.store.get_setting(THEME_KEY)? {
            None => ThemePreference::default(),
            Some(raw) => ThemePreference::parse(&raw).unwrap_or_else(|| {
                tracing::warn!(value = %raw, "unknown stored theme, using the default");
                ThemePreference::default()
            }),
        };
        Ok(Preferences {
            theme,
            ollama_url: self.ollama()?.base_url().as_str().trim_end_matches('/').to_owned(),
            default_model: self.store.get_setting(DEFAULT_MODEL_KEY)?,
            welcome_done: self.store.get_setting(WELCOME_KEY)?.is_some(),
            reply_length: self.chat.reply_length()?.into(),
        })
    }

    /// Sets how long replies should be. Applies to every reply written from
    /// now on, local and cloud.
    pub fn set_reply_length(&self, length: ReplyLength) -> Result<Preferences, ApiError> {
        let length = omnia_ai::ReplyLength::from(length);
        self.write_setting(omnia_chat::REPLY_LENGTH_KEY, length.as_str())?;
        tracing::info!(length = length.as_str(), "reply length saved");
        self.preferences()
    }

    /// Records that the welcome screen was closed, so it is not shown again.
    pub fn finish_welcome(&self) -> Result<Preferences, ApiError> {
        if self.store.get_setting(WELCOME_KEY)?.is_none() {
            self.write_setting(WELCOME_KEY, "1")?;
            tracing::info!("welcome screen closed");
        }
        self.preferences()
    }

    pub fn set_theme(&self, theme: ThemePreference) -> Result<Preferences, ApiError> {
        self.write_setting(THEME_KEY, theme.as_str())?;
        tracing::info!(theme = theme.as_str(), "theme preference saved");
        self.preferences()
    }

    /// Changes where OMNIA looks for Ollama. Only addresses on this PC are accepted.
    pub fn set_ollama_url(&self, url: &str) -> Result<Preferences, ApiError> {
        let parsed = parse_local_url(url)?;
        let normalized = parsed.as_str().trim_end_matches('/');
        self.write_setting(OLLAMA_URL_KEY, normalized)?;
        tracing::info!(url = normalized, "Ollama address saved");
        self.preferences()
    }

    /// Asks Ollama for its version and installed models. Never fails because
    /// Ollama is missing: that is a state to show, not an error.
    pub async fn ollama_status(&self) -> Result<OllamaStatus, ApiError> {
        let ollama = self.ollama()?;
        let address = ollama.base_url().as_str().trim_end_matches('/').to_owned();
        let result = async { Ok::<_, omnia_ai::AiError>((ollama.version().await?, ollama.models().await?)) }.await;
        Ok(match result {
            Ok((version, models)) => OllamaStatus {
                address,
                state: OllamaState::Ready,
                version: Some(version),
                models: models.into_iter().map(Into::into).collect(),
                message: None,
            },
            Err(err) => {
                let state = match err {
                    omnia_ai::AiError::Unreachable { .. } => OllamaState::Unreachable,
                    _ => OllamaState::Error,
                };
                tracing::info!(?state, "Ollama is not available");
                OllamaStatus { address, state, version: None, models: Vec::new(), message: Some(err.to_string()) }
            }
        })
    }

    /// Conversations whose title contains `query`, most recent first.
    pub fn conversations(&self, query: &str) -> Result<Vec<Conversation>, ApiError> {
        Ok(self.chat.conversations(query)?.into_iter().map(Into::into).collect())
    }

    pub fn messages(&self, conversation_id: &str) -> Result<Vec<Message>, ApiError> {
        let rows = self.chat.messages(conversation_id)?;
        let usage = self.store.conversation_usage(conversation_id)?;
        Ok(rows.into_iter().map(|row| Message::from(row).with_usage(&usage)).collect())
    }

    /// Sends a message (starting a new conversation when `conversation_id`
    /// is `None`) to `provider`'s `model` and streams the reply to
    /// `on_event`. Returns the reply in its final state: complete, stopped
    /// or failed with an explanation.
    ///
    /// A cloud model first returns `approval_required` with the consent
    /// screen; `exclude` lists messages the user left out of it.
    ///
    /// `notes` attaches notes by id: a copy of each, as it is now, is saved
    /// with the message and sent with it (and with the conversation's later
    /// messages). For a cloud model the copies are part of what the consent
    /// screen shows and the approval is bound to.
    // Each argument is one part of the command as the UI sends it.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_message(
        &self,
        conversation_id: Option<&str>,
        provider: &str,
        model: &str,
        text: &str,
        notes: &[String],
        exclude: &[String],
        mut on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<Message, ApiError> {
        let route = self.route(provider, model, conversation_id.is_none(), false)?;
        let outgoing = Outgoing { text, attachments: self.attachments(notes)? };
        let mut sink = |update: omnia_chat::Update| on_event(update.into());
        if !route.cloud {
            let ollama = self.ollama()?;
            let permit = self.authorize_send(conversation_id)?;
            self.record_shared_notes(notes, conversation_id)?;
            let reply = self
                .chat
                .send_with(Backend::Local(&ollama), &permit, conversation_id, &route, outgoing, &mut sink)
                .await?;
            self.remember_model(&route.model)?;
            return Ok(reply.into());
        }
        let plan = self.chat.plan_send(conversation_id, &route.model, outgoing.clone(), exclude)?;
        let approved = self.approve_cloud(&plan, &route, conversation_id, exclude)?;
        self.record_shared_notes(notes, conversation_id)?;
        let call =
            CloudCall { client: &self.anthropic, key: &approved.key, exclude, reservation: approved.reservation };
        let reply = self
            .chat
            .send_with(Backend::Cloud(call), &approved.permit, conversation_id, &route, outgoing, &mut sink)
            .await?;
        self.finish_cloud_reply(reply)
    }

    /// Copies of the notes to attach, in the order given, each once. Notes
    /// in the trash cannot be attached.
    fn attachments(&self, note_ids: &[String]) -> Result<Vec<omnia_store::AttachmentRow>, ApiError> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for id in note_ids.iter().filter(|id| seen.insert(id.as_str())) {
            let note = self.notes.note(id)?;
            if note.trashed_at_ms.is_some() {
                return Err(omnia_knowledge::NotesError::InTrash.into());
            }
            out.push(omnia_store::AttachmentRow {
                note_id: note.id,
                title: note.title,
                revision: note.revision,
                body: note.body,
            });
        }
        if out.len() > omnia_chat::MAX_ATTACHMENTS {
            return Err(omnia_chat::ChatError::TooManyAttachments.into());
        }
        Ok(out)
    }

    /// Records which notes go to a model with a message: one `note.share`
    /// row per note, once the send itself is allowed.
    fn record_shared_notes(&self, note_ids: &[String], conversation_id: Option<&str>) -> Result<(), ApiError> {
        let mut seen = std::collections::HashSet::new();
        for id in note_ids.iter().filter(|id| seen.insert(id.as_str())) {
            let mut request = Request::new(Actor::User, Action::NoteShare, id);
            if let Some(c) = conversation_id {
                request = request.in_conversation(c);
            }
            self.security.authorize(request)?;
        }
        Ok(())
    }

    /// Saves a finished reply as a new note, titled after its conversation,
    /// in `folder_id` if given (otherwise outside any folder).
    pub fn save_reply_as_note(&self, message_id: &str, folder_id: Option<&str>) -> Result<Note, ApiError> {
        let (conversation, reply) = self.chat.reply(message_id)?;
        let permit =
            self.security.authorize(Request::new(Actor::User, Action::NoteWrite, omnia_knowledge::NEW_RESOURCE))?;
        let title: String = conversation.title.chars().take(omnia_knowledge::MAX_TITLE_CHARS).collect();
        let note = self.notes.create(&permit, folder_id, &title, &reply.content)?;
        tracing::info!(message = message_id, note = %note.id, "reply saved as a note");
        Ok(note.into())
    }

    /// Writes a new reply in place of the last one: "Retry" after a failed or
    /// interrupted reply, "Regenerate" after a finished or stopped one.
    /// With no `provider` the conversation's own model writes it; a cloud
    /// model here is a one-off ("Try with Claude") that leaves the
    /// conversation's model as it was, and asks for consent like a send.
    pub async fn retry_reply(
        &self,
        conversation_id: &str,
        provider: Option<&str>,
        model: Option<&str>,
        exclude: &[String],
        mut on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<Message, ApiError> {
        let conversation = self.chat.conversation(conversation_id)?;
        let provider = provider.unwrap_or(&conversation.provider);
        let model = match model.or(conversation.model.as_deref()) {
            Some(model) => model.to_owned(),
            None => return Err(omnia_chat::ChatError::NoModel.into()),
        };
        let escalation = provider != conversation.provider;
        let route = self.route(provider, &model, false, escalation)?;
        let mut sink = |update: omnia_chat::Update| on_event(update.into());
        if !route.cloud {
            let ollama = self.ollama()?;
            let permit = self.authorize_send(Some(conversation_id))?;
            return Ok(self
                .chat
                .retry_with(Backend::Local(&ollama), &permit, conversation_id, &route, &mut sink)
                .await?
                .into());
        }
        let plan = self.chat.plan_retry(conversation_id, &route.model, exclude)?;
        let approved = self.approve_cloud(&plan, &route, Some(conversation_id), exclude)?;
        let call =
            CloudCall { client: &self.anthropic, key: &approved.key, exclude, reservation: approved.reservation };
        let reply =
            self.chat.retry_with(Backend::Cloud(call), &approved.permit, conversation_id, &route, &mut sink).await?;
        self.finish_cloud_reply(reply)
    }

    /// Replaces one of the user's messages with `text` and writes a new reply
    /// with the conversation's model ("Edit and resend"). Every message after
    /// the edited one is deleted. A cloud model asks for consent first, like
    /// a send; `exclude` lists messages the user left out of it.
    pub async fn edit_message(
        &self,
        conversation_id: &str,
        message_id: &str,
        text: &str,
        exclude: &[String],
        mut on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<Message, ApiError> {
        let route = self.conversation_route(conversation_id)?;
        let mut sink = |update: omnia_chat::Update| on_event(update.into());
        if !route.cloud {
            let ollama = self.ollama()?;
            let permit = self.authorize_send(Some(conversation_id))?;
            return Ok(self
                .chat
                .edit_with(Backend::Local(&ollama), &permit, conversation_id, message_id, &route, text, &mut sink)
                .await?
                .into());
        }
        let plan = self.chat.plan_edit(conversation_id, message_id, &route.model, text, exclude)?;
        let approved = self.approve_cloud(&plan, &route, Some(conversation_id), exclude)?;
        let call =
            CloudCall { client: &self.anthropic, key: &approved.key, exclude, reservation: approved.reservation };
        let reply = self
            .chat
            .edit_with(Backend::Cloud(call), &approved.permit, conversation_id, message_id, &route, text, &mut sink)
            .await?;
        self.finish_cloud_reply(reply)
    }

    /// Continues the last reply after it was cut off at its length limit,
    /// with the conversation's model. What the model writes is added to the
    /// same reply. A cloud model asks for consent first.
    pub async fn continue_reply(
        &self,
        conversation_id: &str,
        exclude: &[String],
        mut on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<Message, ApiError> {
        let route = self.conversation_route(conversation_id)?;
        let mut sink = |update: omnia_chat::Update| on_event(update.into());
        if !route.cloud {
            let ollama = self.ollama()?;
            let permit = self.authorize_send(Some(conversation_id))?;
            return Ok(self
                .chat
                .continue_with(Backend::Local(&ollama), &permit, conversation_id, &route, &mut sink)
                .await?
                .into());
        }
        let plan = self.chat.plan_continue(conversation_id, &route.model, exclude)?;
        let approved = self.approve_cloud(&plan, &route, Some(conversation_id), exclude)?;
        let call =
            CloudCall { client: &self.anthropic, key: &approved.key, exclude, reservation: approved.reservation };
        let reply =
            self.chat.continue_with(Backend::Cloud(call), &approved.permit, conversation_id, &route, &mut sink).await?;
        self.finish_cloud_reply(reply)
    }

    /// Where the conversation's own model is.
    fn conversation_route(&self, conversation_id: &str) -> Result<omnia_chat::Route, ApiError> {
        let conversation = self.chat.conversation(conversation_id)?;
        let model = conversation.model.ok_or(omnia_chat::ChatError::NoModel)?;
        self.route(&conversation.provider, &model, false, false)
    }

    fn finish_cloud_reply(&self, reply: omnia_store::MessageRow) -> Result<Message, ApiError> {
        self.note_cloud_outcome(reply.error_code.as_deref());
        let usage = self.store.conversation_usage(&reply.conversation_id)?;
        Ok(Message::from(reply).with_usage(&usage))
    }

    /// Stops the reply being written in the conversation. Returns false if none was.
    pub fn stop_reply(&self, conversation_id: &str) -> bool {
        self.chat.stop(conversation_id)
    }

    /// Lets the conversation's local model title it after the first reply.
    /// `None` when the title stays as it is (see [`omnia_chat::Chat::name`]).
    pub async fn name_conversation(&self, conversation_id: &str) -> Result<Option<Conversation>, ApiError> {
        let ollama = self.ollama()?;
        let permit = self.authorize_send(Some(conversation_id))?;
        Ok(self.chat.name(&ollama, &permit, conversation_id).await?.map(Into::into))
    }

    pub fn rename_conversation(&self, conversation_id: &str, title: &str) -> Result<Conversation, ApiError> {
        Ok(self.chat.rename(conversation_id, title)?.into())
    }

    /// Picks the model for the conversation's next replies. Picking a cloud
    /// model sends nothing: every cloud request still asks first.
    pub fn set_conversation_model(
        &self,
        conversation_id: &str,
        provider: &str,
        model: &str,
    ) -> Result<Conversation, ApiError> {
        let route = self.route(provider, model, false, false)?;
        let conversation = self.chat.set_model(conversation_id, &route.provider, &route.model)?;
        if !route.cloud {
            self.remember_model(&route.model)?;
        }
        Ok(conversation.into())
    }

    /// Deletes a conversation and its messages. Sensitive: the first call
    /// returns `approval_required` unless a grant covers it.
    pub fn delete_conversation(&self, conversation_id: &str) -> Result<(), ApiError> {
        let title = self.chat.conversation(conversation_id)?.title;
        let permit =
            self.security.authorize(Request::new(Actor::User, Action::ConversationDelete, conversation_id).summary(
                format!("Delete the conversation \u{201c}{title}\u{201d} and all its messages. This cannot be undone."),
            ))?;
        Ok(self.chat.delete(&permit, conversation_id)?)
    }

    /// Answers an approval request the core raised. The UI can only answer
    /// requests the core created, and only with a scope the request offered;
    /// the answer is always the user's.
    pub fn answer_approval(&self, request_id: &str, answer: ApprovalAnswer) -> Result<Option<Grant>, ApiError> {
        Ok(self.security.answer(request_id, answer.into())?.map(Into::into))
    }

    /// Standing permissions, newest first.
    pub fn grants(&self) -> Result<Vec<Grant>, ApiError> {
        Ok(self.security.grants()?.into_iter().map(Into::into).collect())
    }

    /// Withdraws a standing permission. The next matching action asks again.
    pub fn revoke_grant(&self, grant_id: &str) -> Result<Grant, ApiError> {
        Ok(self.security.revoke(Actor::User, grant_id)?.into())
    }

    /// A page of the audit log, newest first.
    pub fn audit_log(&self, filter: AuditFilter) -> Result<AuditPage, ApiError> {
        let non_empty = |v: Option<String>| v.filter(|s| !s.trim().is_empty());
        let mut entries = self.security.audit_rows(&AuditQuery {
            action: non_empty(filter.action),
            decision: non_empty(filter.decision),
            before_seq: filter.before_seq,
            limit: AUDIT_PAGE_SIZE + 1,
        })?;
        let more = entries.len() > AUDIT_PAGE_SIZE as usize;
        entries.truncate(AUDIT_PAGE_SIZE as usize);
        Ok(AuditPage {
            entries: entries.into_iter().map(Into::into).collect(),
            more,
            actions: self.security.audit_actions()?,
        })
    }

    /// Checks the whole audit chain again.
    pub fn verify_audit_log(&self) -> Result<AuditChain, ApiError> {
        Ok(self.security.verify_chain()?.into())
    }

    /// Writes the audit log as a CSV file in the data folder's `exports`
    /// folder. Sensitive: asks first. Never overwrites an existing file.
    pub fn export_audit_log(&self) -> Result<AuditExport, ApiError> {
        let permit = self.security.authorize(
            Request::new(Actor::User, Action::DataExport, AUDIT_LOG_RESOURCE)
                .summary("Save the whole audit log as a CSV file in OMNIA's data folder."),
        )?;
        let dir = self.data_dir.exports_dir();
        std::fs::create_dir_all(&dir).map_err(omnia_security::SecurityError::from)?;
        let stamp = omnia_security::iso_utc(self.security.now_ms()).replace([':', '.'], "-");
        let (path, file) = create_new_file(&dir, &format!("audit-log-{stamp}"), "csv")?;
        let mut out = std::io::BufWriter::new(file);
        let rows = self.security.export_audit_csv(&permit, &mut out)?;
        std::io::Write::flush(&mut out).map_err(omnia_security::SecurityError::from)?;
        tracing::info!(rows, "audit log exported");
        Ok(AuditExport { path: path.display().to_string(), rows })
    }

    /// Writes a setting after authorizing it. Every settings write goes
    /// through here.
    fn write_setting(&self, key: &str, value: &str) -> Result<(), ApiError> {
        let _permit = self.security.authorize(Request::new(Actor::User, Action::SettingsWrite, key))?;
        self.store.set_setting(key, value)?;
        Ok(())
    }

    /// Remembers the model for new conversations, only when it changed, so
    /// sending a message does not record a settings change every time.
    fn remember_model(&self, model: &str) -> Result<(), ApiError> {
        let model = model.trim();
        if self.store.get_setting(DEFAULT_MODEL_KEY)?.as_deref() != Some(model) {
            self.write_setting(DEFAULT_MODEL_KEY, model)?;
        }
        Ok(())
    }

    /// Sending to the local Ollama is ordinary for the user: allowed and
    /// recorded, never asked. Cloud sends go through `approve_cloud`.
    fn authorize_send(&self, conversation_id: Option<&str>) -> Result<Permit, ApiError> {
        let mut request = Request::new(Actor::User, Action::ProviderSend, omnia_chat::OLLAMA_PROVIDER);
        if let Some(id) = conversation_id {
            request = request.in_conversation(id);
        }
        Ok(self.security.authorize(request)?)
    }

    /// The Ollama client for the address in settings.
    fn ollama(&self) -> Result<Ollama, ApiError> {
        let stored = self.store.get_setting(OLLAMA_URL_KEY)?;
        let url = stored
            .as_deref()
            .and_then(|raw| {
                parse_local_url(raw)
                    .inspect_err(|e| tracing::warn!(error = %e, "stored Ollama address is unusable, using the default"))
                    .ok()
            })
            .unwrap_or_else(|| parse_local_url(Ollama::DEFAULT_URL).expect("the default address is local"));
        Ok(Ollama::new(self.egress.clone(), url))
    }
}

fn system_now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}

/// Creates `<stem>.<ext>` in `dir`, or `<stem>-2.<ext>` and so on if it
/// exists: an export never replaces an earlier file.
pub(crate) fn create_new_file(
    dir: &std::path::Path,
    stem: &str,
    ext: &str,
) -> Result<(std::path::PathBuf, std::fs::File), ApiError> {
    for n in 1..1000 {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
        let path = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(omnia_security::SecurityError::from(e).into()),
        }
    }
    Err(ApiError::new(ErrorCode::Storage, "Could not find a free file name for the export."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api_in(tmp: &tempfile::TempDir) -> Api {
        Api::open(DataDir::at(tmp.path().join("data")), "0.0.0-test").unwrap()
    }

    #[test]
    fn first_run_creates_the_data_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let api = api_in(&tmp);
        let info = api.app_info().unwrap();
        assert_eq!(info.api_version, API_VERSION);
        assert_eq!(info.schema_version, omnia_store::LATEST_SCHEMA_VERSION);
        assert!(tmp.path().join("data/omnia.db").is_file());
        assert!(tmp.path().join("data/logs").is_dir());
    }

    #[test]
    fn theme_defaults_to_system_and_persists_across_runs() {
        let tmp = tempfile::tempdir().unwrap();
        {
            let api = api_in(&tmp);
            assert_eq!(api.preferences().unwrap().theme, ThemePreference::System);
            assert_eq!(api.set_theme(ThemePreference::Dark).unwrap().theme, ThemePreference::Dark);
        }
        assert_eq!(api_in(&tmp).preferences().unwrap().theme, ThemePreference::Dark);
    }

    #[test]
    fn newer_database_is_reported_with_a_stable_code() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::at(tmp.path());
        dir.ensure().unwrap();
        {
            let conn = omnia_store::Store::open(&dir.database_path()).unwrap();
            drop(conn);
        }
        // Simulate a database written by a future version.
        bump_user_version(&dir.database_path(), 500);

        let err = Api::open(dir, "0.0.0-test").err().unwrap();
        assert_eq!(err.code, ErrorCode::SchemaTooNew);
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["code"], "schema_too_new");
    }

    async fn api_with_mock(tmp: &tempfile::TempDir) -> (Api, omnia_ai::testing::MockOllama) {
        let mock = omnia_ai::testing::MockOllama::start().await;
        let api = api_in(tmp);
        api.set_ollama_url(mock.url().as_str()).unwrap();
        (api, mock)
    }

    #[test]
    fn ollama_address_defaults_to_localhost_and_refuses_other_hosts() {
        let tmp = tempfile::tempdir().unwrap();
        let api = api_in(&tmp);
        assert_eq!(api.preferences().unwrap().ollama_url, "http://127.0.0.1:11434");

        let err = api.set_ollama_url("http://192.168.1.50:11434").unwrap_err();
        assert_eq!(err.code, ErrorCode::NotLocal);
        assert_eq!(api.set_ollama_url("ftp://localhost").unwrap_err().code, ErrorCode::InvalidInput);
        assert_eq!(api.preferences().unwrap().ollama_url, "http://127.0.0.1:11434", "unchanged");

        assert_eq!(api.set_ollama_url(" localhost:11500 ").unwrap().ollama_url, "http://localhost:11500");
    }

    #[tokio::test]
    async fn status_lists_models_or_explains_that_ollama_is_not_running() {
        let tmp = tempfile::tempdir().unwrap();
        let (api, mock) = api_with_mock(&tmp).await;
        mock.set_models(&["qwen3:8b", "gemma3:4b"]);
        let status = api.ollama_status().await.unwrap();
        assert_eq!(status.state, OllamaState::Ready);
        assert_eq!(status.version.as_deref(), Some("0.0.0-mock"));
        assert_eq!(status.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["gemma3:4b", "qwen3:8b"]);

        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        api.set_ollama_url(&format!("127.0.0.1:{port}")).unwrap();
        let status = api.ollama_status().await.unwrap();
        assert_eq!(status.state, OllamaState::Unreachable);
        assert!(status.message.unwrap().contains("Ollama is not running"));
        assert!(status.models.is_empty());
    }

    #[tokio::test]
    async fn a_conversation_survives_a_restart_and_remembers_the_model() {
        let tmp = tempfile::tempdir().unwrap();
        let conversation_id;
        {
            let (api, _mock) = api_with_mock(&tmp).await;
            let mut events = Vec::new();
            let reply = api
                .send_message(None, "ollama", "qwen3:8b", "Hello there", &[], &[], |e| events.push(e))
                .await
                .unwrap();
            assert_eq!(reply.status, MessageStatus::Complete);
            assert_eq!(reply.content, "Hello from the mock.");
            conversation_id = reply.conversation_id;

            let json: Vec<_> = events.iter().map(|e| serde_json::to_value(e).unwrap()).collect();
            assert_eq!(json[0]["kind"], "started");
            assert_eq!(json[0]["conversation"]["title"], "Hello there");
            assert_eq!(json[0]["reply"]["status"], "streaming");
            assert_eq!(json[1], serde_json::json!({ "kind": "content", "text": "Hello " }));
        }

        let api = api_in(&tmp);
        assert_eq!(api.preferences().unwrap().default_model.as_deref(), Some("qwen3:8b"));
        let list = api.conversations("").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, conversation_id);
        let messages = api.messages(&conversation_id).unwrap();
        assert_eq!(messages.iter().map(|m| m.role).collect::<Vec<_>>(), [MessageRole::User, MessageRole::Assistant]);

        let renamed = api.rename_conversation(&conversation_id, "Greetings").unwrap();
        assert_eq!(renamed.title, "Greetings");
        assert_eq!(
            api.set_conversation_model(&conversation_id, "ollama", "gemma3:4b").unwrap().model.as_deref(),
            Some("gemma3:4b")
        );
        let asked = api.delete_conversation(&conversation_id).unwrap_err();
        assert_eq!(asked.code, ErrorCode::ApprovalRequired);
        let request = asked.approval.unwrap();
        api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
        api.delete_conversation(&conversation_id).unwrap();
        assert_eq!(api.messages(&conversation_id).unwrap_err().code, ErrorCode::NotFound);
        assert_eq!(api.delete_conversation(&conversation_id).unwrap_err().code, ErrorCode::NotFound);
    }

    #[tokio::test]
    async fn chat_errors_have_stable_codes() {
        let tmp = tempfile::tempdir().unwrap();
        let (api, _mock) = api_with_mock(&tmp).await;
        let err = api.send_message(None, "ollama", "qwen3:8b", "   ", &[], &[], |_| {}).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(serde_json::to_value(&err).unwrap()["code"], "invalid_input");
        assert_eq!(api.rename_conversation("missing", "x").unwrap_err().code, ErrorCode::NotFound);
        assert!(!api.stop_reply("missing"));
    }

    fn bump_user_version(path: &std::path::Path, version: u32) {
        // The API crate has no SQLite access of its own; use the sqlite3
        // file format directly: user_version is a big-endian u32 at offset 60.
        let mut bytes = std::fs::read(path).unwrap();
        bytes[60..64].copy_from_slice(&version.to_be_bytes());
        std::fs::write(path, bytes).unwrap();
    }
}
