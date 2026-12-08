use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What the Settings screen shows about this installation.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppInfo {
    pub api_version: u32,
    pub app_version: String,
    pub schema_version: u32,
    pub data_dir: String,
    pub logs_dir: String,
    /// The audit chain check made when OMNIA started (or last re-checked).
    pub audit_chain: crate::AuditChain,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum ThemePreference {
    /// Follow the Windows light/dark setting.
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::System, Self::Light, Self::Dark].into_iter().find(|t| t.as_str() == value)
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Preferences {
    pub theme: ThemePreference,
    /// Where OMNIA looks for Ollama. Always an address on this PC.
    pub ollama_url: String,
    /// The model last used to send a message; new conversations start with it.
    pub default_model: Option<String>,
}

/// Whether Ollama answers at the configured address, and what it has installed.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OllamaStatus {
    pub address: String,
    pub state: OllamaState,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    /// What went wrong, written for the user, when `state` is not `ready`.
    pub message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum OllamaState {
    Ready,
    /// Nothing answers at the address: Ollama is not running.
    Unreachable,
    /// Something answered, but not as expected.
    Error,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelInfo {
    pub name: String,
    #[ts(type = "number")]
    pub size_bytes: u64,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub model: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum MessageRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum MessageStatus {
    Complete,
    Streaming,
    Stopped,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Message {
    pub id: String,
    pub conversation_id: String,
    pub role: MessageRole,
    pub content: String,
    /// Reasoning from a thinking model, kept apart from the answer.
    pub thinking: Option<String>,
    /// The model that wrote a reply.
    pub model: Option<String>,
    pub status: MessageStatus,
    /// Why a reply failed, as a stable code: `ollama_unreachable`,
    /// `model_not_found`, `ollama_error`, `ollama_stalled`, `interrupted`,
    /// `not_ollama` or `not_local`.
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    #[ts(type = "number | null")]
    pub eval_count: Option<u64>,
    #[ts(type = "number | null")]
    pub eval_duration_ms: Option<u64>,
    pub created_at: String,
}

/// Progress of a reply, sent over the channel given to `send_message` and
/// `retry_reply`. The command's return value is the final message.
// One `Started` per reply; boxing it would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum ChatEvent {
    /// The user's message is saved and the reply has begun.
    Started {
        conversation: Conversation,
        user: Option<Message>,
        reply: Message,
    },
    Thinking {
        text: String,
    },
    Content {
        text: String,
    },
}

impl From<omnia_store::ConversationRow> for Conversation {
    fn from(row: omnia_store::ConversationRow) -> Self {
        Self { id: row.id, title: row.title, model: row.model, created_at: row.created_at, updated_at: row.updated_at }
    }
}

impl From<omnia_store::MessageRow> for Message {
    fn from(row: omnia_store::MessageRow) -> Self {
        use omnia_store::{MessageRole as R, MessageStatus as S};
        Self {
            id: row.id,
            conversation_id: row.conversation_id,
            role: match row.role {
                R::User => MessageRole::User,
                R::Assistant => MessageRole::Assistant,
            },
            content: row.content,
            thinking: row.thinking,
            model: row.model,
            status: match row.status {
                S::Complete => MessageStatus::Complete,
                S::Streaming => MessageStatus::Streaming,
                S::Stopped => MessageStatus::Stopped,
                S::Failed => MessageStatus::Failed,
                S::Interrupted => MessageStatus::Interrupted,
            },
            error_code: row.error_code,
            error_message: row.error_message,
            eval_count: row.eval_count,
            eval_duration_ms: row.eval_duration_ms,
            created_at: row.created_at,
        }
    }
}

impl From<omnia_ai::ModelInfo> for ModelInfo {
    fn from(m: omnia_ai::ModelInfo) -> Self {
        Self { name: m.name, size_bytes: m.size_bytes, parameter_size: m.parameter_size, quantization: m.quantization }
    }
}

impl From<omnia_chat::Update> for ChatEvent {
    fn from(update: omnia_chat::Update) -> Self {
        match update {
            omnia_chat::Update::Started { conversation, user, reply } => {
                Self::Started { conversation: conversation.into(), user: user.map(Into::into), reply: reply.into() }
            }
            omnia_chat::Update::Thinking(text) => Self::Thinking { text },
            omnia_chat::Update::Content(text) => Self::Content { text },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_round_trips_through_its_stored_form() {
        for t in [ThemePreference::System, ThemePreference::Light, ThemePreference::Dark] {
            assert_eq!(ThemePreference::parse(t.as_str()), Some(t));
            assert_eq!(serde_json::to_value(t).unwrap(), t.as_str());
        }
        assert_eq!(ThemePreference::parse("purple"), None);
    }
}
