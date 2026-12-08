//! Domain layer: conversations with a model.
//!
//! [`Chat`] owns the rules: how a conversation is titled, which messages make
//! up the history sent to the model, one reply at a time per conversation,
//! stopping a reply, and saving every outcome, including failures, so the
//! transcript always explains what happened. Message text is never logged.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use omnia_ai::{AiError, ChatChunk, ChatTurn, Ollama, ReplyStats, Role};
use omnia_security::{Action, Permit};
use omnia_store::{ConversationRow, MessageOutcome, MessageRole, MessageRow, MessageStatus, Store, StoreError};
use tokio::sync::Notify;

/// Longest title kept from the first message, in characters.
const AUTO_TITLE_CHARS: usize = 60;
/// Longest title a user can set, in characters.
pub const MAX_TITLE_CHARS: usize = 200;
/// Longest message accepted, in characters. Far beyond any local context
/// window; it only stops a runaway paste from bloating the database.
pub const MAX_MESSAGE_CHARS: usize = 200_000;

#[derive(Debug, thiserror::Error)]
pub enum ChatError {
    #[error("This conversation no longer exists.")]
    NotFound,
    #[error("Write a message first.")]
    EmptyMessage,
    #[error("The message is too long ({chars} characters; the limit is {MAX_MESSAGE_CHARS}).")]
    MessageTooLong { chars: usize },
    #[error("Pick a model first.")]
    NoModel,
    #[error("A title needs at least one character and at most {MAX_TITLE_CHARS}.")]
    InvalidTitle,
    #[error("A reply is still being written in this conversation. Stop it or wait for it to finish.")]
    Busy,
    #[error("The last reply in this conversation did not fail, so there is nothing to retry.")]
    NothingToRetry,
    /// The caller's permit does not cover this action. A bug in the caller,
    /// never something the user can cause.
    #[error("This action was not authorized.")]
    NotAuthorized,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The provider id local replies go to, as the security policy knows it.
pub const OLLAMA_PROVIDER: &str = "ollama";

fn require(permit: &Permit, action: Action, resource: &str) -> Result<(), ChatError> {
    if permit.covers(action, resource) { Ok(()) } else { Err(ChatError::NotAuthorized) }
}

/// Progress of a reply, in order: one `Started`, then any number of
/// `Thinking` and `Content` pieces. The final message is the return value.
// One `Started` per reply; boxing it would only add an allocation.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    Started {
        conversation: ConversationRow,
        /// The user's message, or `None` when retrying.
        user: Option<MessageRow>,
        /// The reply being written (status `Streaming`).
        reply: MessageRow,
    },
    Thinking(String),
    Content(String),
}

pub struct Chat {
    store: Arc<Store>,
    /// Conversations with a reply in progress, and how to stop each.
    running: Mutex<HashMap<String, Arc<Notify>>>,
}

impl Chat {
    /// Replies left "streaming" by a previous run that closed mid-reply are
    /// marked interrupted here, so they can be retried.
    pub fn new(store: Arc<Store>) -> Result<Self, ChatError> {
        let interrupted = store.mark_streaming_interrupted()?;
        if interrupted > 0 {
            tracing::warn!(interrupted, "replies were cut off when OMNIA last closed");
        }
        Ok(Self { store, running: Mutex::new(HashMap::new()) })
    }

    pub fn conversations(&self, query: &str) -> Result<Vec<ConversationRow>, ChatError> {
        Ok(self.store.list_conversations(query.trim())?)
    }

    pub fn conversation(&self, conversation_id: &str) -> Result<ConversationRow, ChatError> {
        self.existing(conversation_id)
    }

    pub fn messages(&self, conversation_id: &str) -> Result<Vec<MessageRow>, ChatError> {
        self.existing(conversation_id)?;
        Ok(self.store.messages(conversation_id)?)
    }

    pub fn rename(&self, conversation_id: &str, title: &str) -> Result<ConversationRow, ChatError> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > MAX_TITLE_CHARS {
            return Err(ChatError::InvalidTitle);
        }
        if !self.store.rename_conversation(conversation_id, title)? {
            return Err(ChatError::NotFound);
        }
        tracing::info!(conversation = conversation_id, "conversation renamed");
        self.existing(conversation_id)
    }

    /// Picks the model for the conversation's next replies.
    pub fn set_model(&self, conversation_id: &str, model: &str) -> Result<ConversationRow, ChatError> {
        let model = model.trim();
        if model.is_empty() {
            return Err(ChatError::NoModel);
        }
        if !self.store.set_conversation_model(conversation_id, model)? {
            return Err(ChatError::NotFound);
        }
        self.existing(conversation_id)
    }

    /// Deletes the conversation and its messages. A reply in progress is
    /// stopped first. Needs a `conversation.delete` permit for it.
    pub fn delete(&self, permit: &Permit, conversation_id: &str) -> Result<(), ChatError> {
        require(permit, Action::ConversationDelete, conversation_id)?;
        self.stop(conversation_id);
        if !self.store.delete_conversation(conversation_id)? {
            return Err(ChatError::NotFound);
        }
        tracing::info!(conversation = conversation_id, "conversation deleted");
        Ok(())
    }

    /// Asks the reply in progress to stop. Returns false if none was running.
    pub fn stop(&self, conversation_id: &str) -> bool {
        match self.lock_running().get(conversation_id) {
            Some(stop) => {
                // `notify_one` keeps a permit, so a stop that arrives before
                // the reply starts waiting is not lost.
                stop.notify_one();
                true
            }
            None => false,
        }
    }

    /// Sends a message and streams the reply. With no `conversation_id` a
    /// new conversation is created, titled after the message.
    ///
    /// Errors returned here happen before anything is saved. Once the reply
    /// has started, every outcome (finished, stopped, failed) is saved and
    /// returned as the final message.
    pub async fn send(
        &self,
        ollama: &Ollama,
        permit: &Permit,
        conversation_id: Option<&str>,
        model: &str,
        text: &str,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        require(permit, Action::ProviderSend, OLLAMA_PROVIDER)?;
        let model = model.trim();
        if model.is_empty() {
            return Err(ChatError::NoModel);
        }
        if text.trim().is_empty() {
            return Err(ChatError::EmptyMessage);
        }
        let chars = text.chars().count();
        if chars > MAX_MESSAGE_CHARS {
            return Err(ChatError::MessageTooLong { chars });
        }

        let conversation = match conversation_id {
            Some(id) => {
                let existing = self.existing(id)?;
                if existing.model.as_deref() != Some(model) {
                    self.store.set_conversation_model(id, model)?;
                }
                existing
            }
            None => self.store.create_conversation(&new_id(), &auto_title(text), Some(model))?,
        };
        let running = self.start_running(&conversation.id)?;

        let user = self.store.insert_message(
            &new_id(),
            &conversation.id,
            MessageRole::User,
            text,
            None,
            MessageStatus::Complete,
        )?;
        self.reply(ollama, &conversation.id, model, Some(user), &running, sink).await
    }

    /// Writes a new reply in place of a failed or interrupted last reply.
    pub async fn retry(
        &self,
        ollama: &Ollama,
        permit: &Permit,
        conversation_id: &str,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        require(permit, Action::ProviderSend, OLLAMA_PROVIDER)?;
        let conversation = self.existing(conversation_id)?;
        let model = conversation.model.clone().ok_or(ChatError::NoModel)?;
        let running = self.start_running(conversation_id)?;
        let last = self.store.messages(conversation_id)?.pop();
        match last {
            Some(m)
                if m.role == MessageRole::Assistant
                    && matches!(m.status, MessageStatus::Failed | MessageStatus::Interrupted) =>
            {
                self.store.delete_message(&m.id)?;
            }
            _ => return Err(ChatError::NothingToRetry),
        }
        self.reply(ollama, conversation_id, &model, None, &running, sink).await
    }

    async fn reply(
        &self,
        ollama: &Ollama,
        conversation_id: &str,
        model: &str,
        user: Option<MessageRow>,
        running: &Running<'_>,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        let history = history(&self.store.messages(conversation_id)?);
        let reply = self.store.insert_message(
            &new_id(),
            conversation_id,
            MessageRole::Assistant,
            "",
            Some(model),
            MessageStatus::Streaming,
        )?;
        sink(Update::Started { conversation: self.existing(conversation_id)?, user, reply: reply.clone() });

        let started = std::time::Instant::now();
        let mut text = Text::default();
        let ending = stream_reply(ollama, model, &history, &running.stop, &mut text, sink).await;
        let outcome = text.into_outcome(&ending);
        tracing::info!(
            conversation = conversation_id,
            model,
            status = ?outcome.status,
            error_code = outcome.error_code.as_deref(),
            eval_count = outcome.eval_count,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "reply finished"
        );
        Ok(self.store.finish_message(&reply.id, &outcome)?)
    }

    fn existing(&self, id: &str) -> Result<ConversationRow, ChatError> {
        self.store.conversation(id)?.ok_or(ChatError::NotFound)
    }

    fn start_running(&self, conversation_id: &str) -> Result<Running<'_>, ChatError> {
        let mut running = self.lock_running();
        if running.contains_key(conversation_id) {
            return Err(ChatError::Busy);
        }
        let stop = Arc::new(Notify::new());
        running.insert(conversation_id.to_owned(), stop.clone());
        Ok(Running { chat: self, conversation_id: conversation_id.to_owned(), stop })
    }

    fn lock_running(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Notify>>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Marks a conversation as busy until dropped, even if the reply future is
/// cancelled half-way.
struct Running<'a> {
    chat: &'a Chat,
    conversation_id: String,
    stop: Arc<Notify>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.chat.lock_running().remove(&self.conversation_id);
    }
}

enum Ending {
    Done(ReplyStats),
    Stopped,
    Failed(AiError),
}

#[derive(Default)]
struct Text {
    content: String,
    thinking: String,
}

impl Text {
    fn into_outcome(self, ending: &Ending) -> MessageOutcome {
        let thinking = Some(self.thinking).filter(|t| !t.is_empty());
        let (status, error, stats) = match ending {
            Ending::Done(stats) => (MessageStatus::Complete, None, Some(stats)),
            Ending::Stopped => (MessageStatus::Stopped, None, None),
            Ending::Failed(err) => (MessageStatus::Failed, Some(err), None),
        };
        MessageOutcome {
            content: self.content,
            thinking,
            status,
            error_code: error.map(|e| error_code(e).to_owned()),
            error_message: error.map(ToString::to_string),
            eval_count: stats.and_then(|s| s.eval_count),
            eval_duration_ms: stats.and_then(|s| s.eval_duration_ms),
        }
    }
}

async fn stream_reply(
    ollama: &Ollama,
    model: &str,
    history: &[ChatTurn],
    stop: &Notify,
    text: &mut Text,
    sink: &mut (dyn FnMut(Update) + Send),
) -> Ending {
    let mut stream = tokio::select! {
        biased;
        () = stop.notified() => return Ending::Stopped,
        started = ollama.chat(model, history) => match started {
            Ok(stream) => stream,
            Err(e) => return Ending::Failed(e),
        },
    };
    loop {
        // Dropping `stream` on stop closes the connection, so Ollama stops too.
        let next = tokio::select! {
            biased;
            () = stop.notified() => return Ending::Stopped,
            next = stream.next() => next,
        };
        match next {
            Ok(Some(ChatChunk::Thinking(t))) => {
                text.thinking.push_str(&t);
                sink(Update::Thinking(t));
            }
            Ok(Some(ChatChunk::Content(c))) => {
                text.content.push_str(&c);
                sink(Update::Content(c));
            }
            Ok(Some(ChatChunk::Done(stats))) => return Ending::Done(stats),
            Ok(None) => return Ending::Failed(AiError::Interrupted),
            Err(e) => return Ending::Failed(e),
        }
    }
}

/// What is sent to the model: every message with text, in order. Reasoning
/// is not sent back, and empty failed replies are skipped.
fn history(messages: &[MessageRow]) -> Vec<ChatTurn> {
    messages
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .map(|m| ChatTurn {
            role: match m.role {
                MessageRole::User => Role::User,
                MessageRole::Assistant => Role::Assistant,
            },
            content: m.content.clone(),
        })
        .collect()
}

/// Stable codes the UI branches on to explain a failed reply.
pub fn error_code(error: &AiError) -> &'static str {
    match error {
        AiError::Egress(_) => "not_local",
        AiError::Unreachable { .. } => "ollama_unreachable",
        AiError::ModelNotFound { .. } => "model_not_found",
        AiError::Ollama { .. } => "ollama_error",
        AiError::Stalled { .. } => "ollama_stalled",
        AiError::Interrupted => "interrupted",
        AiError::NotOllama { .. } => "not_ollama",
    }
}

/// The first line of the first message, shortened to fit the sidebar.
fn auto_title(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("New conversation");
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= AUTO_TITLE_CHARS {
        return line;
    }
    let cut: String = line.chars().take(AUTO_TITLE_CHARS - 1).collect();
    // Prefer ending on a word boundary when one is reasonably close.
    let cut = match cut.rfind(' ') {
        Some(space) if space > AUTO_TITLE_CHARS / 2 => cut[..space].to_owned(),
        _ => cut,
    };
    format!("{}…", cut.trim_end())
}

fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_come_from_the_first_line_and_are_shortened() {
        assert_eq!(auto_title("  How do lifetimes work?\nMore detail"), "How do lifetimes work?");
        assert_eq!(auto_title("\n\n  spaced    out   words "), "spaced out words");
        let long = "Explain the difference between a mutex and a read write lock in Rust with examples please";
        let title = auto_title(long);
        assert!(title.ends_with('…'), "{title}");
        assert!(title.chars().count() <= AUTO_TITLE_CHARS, "{title}");
        assert!(!title.contains("examp"), "cut at a word boundary: {title}");
        assert_eq!(auto_title(&"x".repeat(100)).chars().count(), AUTO_TITLE_CHARS);
    }
}
