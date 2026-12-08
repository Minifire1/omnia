//! The command API between the UI and the Rust core.
//!
//! The Tauri shell exposes each public method of [`Api`] as one command and
//! nothing else, so the UI can only do what this crate allows. Every type
//! that crosses the boundary derives `TS`; running `cargo test` regenerates
//! `apps/desktop/src/api/bindings`, and CI fails if the committed copy is
//! out of date.

mod error;
mod types;

use std::sync::Arc;

use omnia_ai::Ollama;
use omnia_chat::Chat;
use omnia_kernel::{DataDir, Egress, parse_local_url};
use omnia_store::Store;

pub use error::{ApiError, ErrorCode};
pub use types::{
    AppInfo, ChatEvent, Conversation, Message, MessageRole, MessageStatus, ModelInfo, OllamaState, OllamaStatus,
    Preferences, ThemePreference,
};

/// Bumped on any breaking change to a command or a type in this crate.
pub const API_VERSION: u32 = 2;

const THEME_KEY: &str = "ui.theme";
const OLLAMA_URL_KEY: &str = "ollama.url";
const DEFAULT_MODEL_KEY: &str = "chat.default_model";

pub struct Api {
    store: Arc<Store>,
    chat: Chat,
    egress: Egress,
    data_dir: DataDir,
    app_version: String,
}

impl Api {
    /// Opens the database in `data_dir` (creating and migrating it if needed).
    pub fn open(data_dir: DataDir, app_version: impl Into<String>) -> Result<Self, ApiError> {
        data_dir.ensure()?;
        let store = Arc::new(Store::open(&data_dir.database_path())?);
        let chat = Chat::new(store.clone())?;
        Ok(Self { store, chat, egress: Egress::new(), data_dir, app_version: app_version.into() })
    }

    pub fn app_info(&self) -> Result<AppInfo, ApiError> {
        Ok(AppInfo {
            api_version: API_VERSION,
            app_version: self.app_version.clone(),
            schema_version: self.store.schema_version()?,
            data_dir: self.data_dir.root().display().to_string(),
            logs_dir: self.data_dir.logs_dir().display().to_string(),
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
        })
    }

    pub fn set_theme(&self, theme: ThemePreference) -> Result<Preferences, ApiError> {
        self.store.set_setting(THEME_KEY, theme.as_str())?;
        tracing::info!(theme = theme.as_str(), "theme preference saved");
        self.preferences()
    }

    /// Changes where OMNIA looks for Ollama. Only addresses on this PC are accepted.
    pub fn set_ollama_url(&self, url: &str) -> Result<Preferences, ApiError> {
        let parsed = parse_local_url(url)?;
        let normalized = parsed.as_str().trim_end_matches('/');
        self.store.set_setting(OLLAMA_URL_KEY, normalized)?;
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
        Ok(self.chat.messages(conversation_id)?.into_iter().map(Into::into).collect())
    }

    /// Sends a message (starting a new conversation when `conversation_id`
    /// is `None`) and streams the reply to `on_event`. Returns the reply in
    /// its final state: complete, stopped or failed with an explanation.
    pub async fn send_message(
        &self,
        conversation_id: Option<&str>,
        model: &str,
        text: &str,
        mut on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<Message, ApiError> {
        let ollama = self.ollama()?;
        let mut sink = |update: omnia_chat::Update| on_event(update.into());
        let reply = self.chat.send(&ollama, conversation_id, model, text, &mut sink).await?;
        self.store.set_setting(DEFAULT_MODEL_KEY, model.trim())?;
        Ok(reply.into())
    }

    /// Writes a new reply in place of a failed or interrupted last one.
    pub async fn retry_reply(
        &self,
        conversation_id: &str,
        mut on_event: impl FnMut(ChatEvent) + Send,
    ) -> Result<Message, ApiError> {
        let ollama = self.ollama()?;
        let mut sink = |update: omnia_chat::Update| on_event(update.into());
        Ok(self.chat.retry(&ollama, conversation_id, &mut sink).await?.into())
    }

    /// Stops the reply being written in the conversation. Returns false if none was.
    pub fn stop_reply(&self, conversation_id: &str) -> bool {
        self.chat.stop(conversation_id)
    }

    pub fn rename_conversation(&self, conversation_id: &str, title: &str) -> Result<Conversation, ApiError> {
        Ok(self.chat.rename(conversation_id, title)?.into())
    }

    pub fn set_conversation_model(&self, conversation_id: &str, model: &str) -> Result<Conversation, ApiError> {
        let conversation = self.chat.set_model(conversation_id, model)?;
        self.store.set_setting(DEFAULT_MODEL_KEY, model.trim())?;
        Ok(conversation.into())
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<(), ApiError> {
        Ok(self.chat.delete(conversation_id)?)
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
            let reply = api.send_message(None, "qwen3:8b", "Hello there", |e| events.push(e)).await.unwrap();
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
            api.set_conversation_model(&conversation_id, "gemma3:4b").unwrap().model.as_deref(),
            Some("gemma3:4b")
        );
        api.delete_conversation(&conversation_id).unwrap();
        assert_eq!(api.messages(&conversation_id).unwrap_err().code, ErrorCode::NotFound);
        assert_eq!(api.delete_conversation(&conversation_id).unwrap_err().code, ErrorCode::NotFound);
    }

    #[tokio::test]
    async fn chat_errors_have_stable_codes() {
        let tmp = tempfile::tempdir().unwrap();
        let (api, _mock) = api_with_mock(&tmp).await;
        let err = api.send_message(None, "qwen3:8b", "   ", |_| {}).await.unwrap_err();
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
