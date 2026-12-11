//! Domain layer: conversations with a model.
//!
//! [`Chat`] owns the rules: how a conversation is titled, which messages make
//! up the history sent to the model, one reply at a time per conversation,
//! stopping a reply, and saving every outcome, including failures, so the
//! transcript always explains what happened. Message text is never logged.
//!
//! Since M3 a reply can also come from a cloud model. A cloud reply is only
//! written with a permit bound to the digest of the exact request body the
//! user approved, and that same body is what is sent.

pub mod router;
pub mod spend;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use omnia_ai::anthropic::{self, PreparedRequest};
use omnia_ai::{AiError, Anthropic, ChatChunk, ChatTurn, Ollama, ReplyLength, ReplyStats, Role, TokenUsage};
use omnia_security::{Action, Permit};
use omnia_store::{
    AttachmentRow, ConversationRow, MessageOutcome, MessageRole, MessageRow, MessageStatus, Store, StoreError, UsageRow,
};
use tokio::sync::Notify;

pub use router::Route;
pub use spend::{Budget, OverCap, Reservation, Spending};

/// Longest title kept from the first message, in characters.
const AUTO_TITLE_CHARS: usize = 60;
/// A title is a few words; this also stops a model that ignores the ask.
const TITLE_MAX_TOKENS: u64 = 32;
/// How much of the first message and reply the title is written from.
const TITLE_SOURCE_CHARS: usize = 1_500;
/// Longest title a user can set, in characters.
pub const MAX_TITLE_CHARS: usize = 200;
/// Longest message accepted, in characters. Far beyond any local context
/// window; it only stops a runaway paste from bloating the database.
pub const MAX_MESSAGE_CHARS: usize = 200_000;
/// Most notes attached to one message.
pub const MAX_ATTACHMENTS: usize = 10;
/// Longest a message may be with its attached notes, in characters.
pub const MAX_SENT_CHARS: usize = 1_000_000;
/// Settings key of the reply length: `short`, `normal` or `long`. Missing
/// means normal.
pub const REPLY_LENGTH_KEY: &str = "chat.reply_length";
/// What the model is asked after a reply was cut off at its length limit.
/// It goes with that one request only and is never saved.
pub const CONTINUE_PROMPT: &str =
    "Your last reply was cut off. Continue it exactly where it stopped, without repeating anything or starting over.";

/// A message to send: its text and copies of the notes attached to it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outgoing<'a> {
    pub text: &'a str,
    pub attachments: Vec<AttachmentRow>,
}

impl<'a> From<&'a str> for Outgoing<'a> {
    fn from(text: &'a str) -> Self {
        Self { text, attachments: Vec::new() }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ChatError {
    #[error("This conversation no longer exists.")]
    NotFound,
    #[error("Write a message first.")]
    EmptyMessage,
    #[error("The message is too long ({chars} characters; the limit is {MAX_MESSAGE_CHARS}).")]
    MessageTooLong { chars: usize },
    #[error("Attach at most {MAX_ATTACHMENTS} notes to one message.")]
    TooManyAttachments,
    #[error(
        "The message and its attached notes are too long together ({chars} characters; the limit is {MAX_SENT_CHARS})."
    )]
    AttachmentsTooLong { chars: usize },
    #[error("Only a finished reply with text can be saved as a note.")]
    NotAReply,
    #[error("Pick a model first.")]
    NoModel,
    #[error("A title needs at least one character and at most {MAX_TITLE_CHARS}.")]
    InvalidTitle,
    #[error("A reply is still being written in this conversation. Stop it or wait for it to finish.")]
    Busy,
    #[error("There is no finished reply at the end of this conversation to write again.")]
    NothingToRetry,
    #[error("Only a reply that was cut off at the length limit can be continued.")]
    NothingToContinue,
    #[error("Only your own messages in this conversation can be edited and sent again.")]
    NotEditable,
    /// The caller's permit does not cover this action. A bug in the caller,
    /// never something the user can cause.
    #[error("This action was not authorized.")]
    NotAuthorized,
    /// The conversation changed between approval and sending, so the
    /// approved request is no longer the one that would be sent.
    #[error("The conversation changed after you approved the request. Send it again to review the new request.")]
    ApprovalOutdated,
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
        /// The user's message, or `None` when writing a reply again or
        /// continuing one.
        user: Option<MessageRow>,
        /// The reply being written (status `Streaming`). When continuing, the
        /// same reply with the text it already has; new pieces add to it.
        reply: MessageRow,
    },
    Thinking(String),
    Content(String),
}

/// Where a reply is written.
pub enum Backend<'a> {
    Local(&'a Ollama),
    Cloud(CloudCall<'a>),
}

/// A cloud reply the user approved.
pub struct CloudCall<'a> {
    pub client: &'a Anthropic,
    pub key: &'a str,
    /// Ids of messages the user left out on the consent screen.
    pub exclude: &'a [String],
    /// Held against the monthly cap until the reply's cost is recorded.
    pub reservation: Reservation,
}

/// One message of a planned cloud request, as the consent screen lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTurn {
    /// `None` for the message being sent now.
    pub message_id: Option<String>,
    pub role: Role,
    /// What the model reads: the message with its attached notes.
    pub text: String,
    /// Titles of the notes attached to the message, in order.
    pub attachments: Vec<String>,
    /// False when the user left it out.
    pub included: bool,
}

/// A cloud request built before anything is saved or sent, so the user can
/// review it. Building it again from the same conversation and the same
/// choices gives the same bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudPlan {
    pub turns: Vec<PlannedTurn>,
    pub request: PreparedRequest,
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

    /// Names a new local conversation after its first exchange: asks the
    /// conversation's model for a short title and uses it, unless the user
    /// already renamed the conversation. Returns the renamed conversation,
    /// or `None` when there is nothing to do. Any failure keeps the title
    /// taken from the first message, which is logged and never shown: a
    /// title is not worth an error.
    pub async fn name(
        &self,
        ollama: &Ollama,
        permit: &Permit,
        conversation_id: &str,
    ) -> Result<Option<ConversationRow>, ChatError> {
        require(permit, Action::ProviderSend, OLLAMA_PROVIDER)?;
        let conversation = self.existing(conversation_id)?;
        let Some(model) = conversation.model.as_deref().filter(|_| conversation.provider == OLLAMA_PROVIDER) else {
            return Ok(None);
        };
        let messages = self.store.messages(conversation_id)?;
        let [question, reply] = messages.as_slice() else { return Ok(None) };
        if question.role != MessageRole::User
            || reply.status != MessageStatus::Complete
            || reply.content.trim().is_empty()
            || conversation.title != auto_title(&question.content)
        {
            return Ok(None);
        }
        // The same context as the reply, so Ollama keeps the model loaded.
        let num_ctx = omnia_ai::context_window(self.reply_length()?, &history(std::slice::from_ref(question)));
        let prompt = [ChatTurn { role: Role::User, content: title_prompt(&question.content, &reply.content) }];
        let title = match ollama.quick_reply(model, &prompt, num_ctx, TITLE_MAX_TOKENS).await {
            Ok(text) => clean_title(&text),
            Err(e) => {
                tracing::info!(conversation = conversation_id, error_code = error_code(&e), "no title from the model");
                None
            }
        };
        let Some(title) = title else { return Ok(None) };
        // The user may have renamed it while the model was writing.
        if self.existing(conversation_id)?.title != conversation.title {
            return Ok(None);
        }
        if !self.store.rename_conversation(conversation_id, &title)? {
            return Err(ChatError::NotFound);
        }
        tracing::info!(conversation = conversation_id, "conversation titled by the model");
        Ok(Some(self.existing(conversation_id)?))
    }

    /// Picks the model for the conversation's next replies.
    pub fn set_model(&self, conversation_id: &str, provider: &str, model: &str) -> Result<ConversationRow, ChatError> {
        let model = model.trim();
        if model.is_empty() {
            return Err(ChatError::NoModel);
        }
        if !self.store.set_conversation_model(conversation_id, provider, model)? {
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

    /// Sends a message to a local model and streams the reply. See
    /// [`Chat::send_with`].
    pub async fn send(
        &self,
        ollama: &Ollama,
        permit: &Permit,
        conversation_id: Option<&str>,
        model: &str,
        text: &str,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        let route = router::route(&router::RouteInput {
            provider: OLLAMA_PROVIDER,
            model: model.trim(),
            new_conversation: conversation_id.is_none(),
            local_default: None,
            escalation: false,
            cloud: router::CloudState { key_saved: false, online: None, cap_reached: true },
        })
        .map_err(|_| ChatError::NoModel)?;
        self.send_with(Backend::Local(ollama), permit, conversation_id, &route, text, sink).await
    }

    /// Sends a message and streams the reply from where `route` says. With
    /// no `conversation_id` a new conversation is created, titled after the
    /// message. The conversation keeps `route`'s model for its next replies.
    ///
    /// Errors returned here happen before anything is saved. Once the reply
    /// has started, every outcome (finished, stopped, failed) is saved and
    /// returned as the final message.
    pub async fn send_with<'m>(
        &self,
        backend: Backend<'_>,
        permit: &Permit,
        conversation_id: Option<&str>,
        route: &Route,
        message: impl Into<Outgoing<'m>>,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        let message = message.into();
        let text = message.text;
        require(permit, Action::ProviderSend, &route.provider)?;
        let model = route.model.trim();
        if model.is_empty() {
            return Err(ChatError::NoModel);
        }
        check_outgoing(&message)?;
        let request = match &backend {
            Backend::Local(_) => None,
            Backend::Cloud(call) => {
                let plan = self.plan_send(conversation_id, model, message.clone(), call.exclude)?;
                Some(approved(permit, plan.request)?)
            }
        };

        let conversation = match conversation_id {
            Some(id) => {
                let existing = self.existing(id)?;
                if existing.model.as_deref() != Some(model) || existing.provider != route.provider {
                    self.store.set_conversation_model(id, &route.provider, model)?;
                }
                existing
            }
            None => self.store.create_conversation(&new_id(), &auto_title(text), &route.provider, Some(model))?,
        };
        let running = self.start_running(&conversation.id)?;

        let user = self.store.insert_message_with_attachments(
            &new_id(),
            &conversation.id,
            MessageRole::User,
            text,
            None,
            MessageStatus::Complete,
            &message.attachments,
        )?;
        self.write_reply(backend, request, &conversation.id, route, Target::New(Some(user)), &running, sink).await
    }

    /// Writes the last reply again with the conversation's local model. See
    /// [`Chat::retry_with`].
    pub async fn retry(
        &self,
        ollama: &Ollama,
        permit: &Permit,
        conversation_id: &str,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        let conversation = self.existing(conversation_id)?;
        let model = conversation.model.clone().ok_or(ChatError::NoModel)?;
        let route = Route {
            provider: OLLAMA_PROVIDER.into(),
            reason: format!("Local: {model}, chosen for this conversation"),
            model,
            cloud: false,
        };
        self.retry_with(Backend::Local(ollama), permit, conversation_id, &route, sink).await
    }

    /// Writes a new reply in place of the last one, from where `route` says:
    /// a retry after a failed or interrupted reply, or "Regenerate" after a
    /// finished or stopped one. The old reply is deleted (money it cost stays
    /// counted). The conversation's own model choice is left as it is: a
    /// cloud retry after a local failure is a one-off.
    pub async fn retry_with(
        &self,
        backend: Backend<'_>,
        permit: &Permit,
        conversation_id: &str,
        route: &Route,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        require(permit, Action::ProviderSend, &route.provider)?;
        self.existing(conversation_id)?;
        let request = match &backend {
            Backend::Local(_) => None,
            Backend::Cloud(call) => {
                let plan = self.plan_retry(conversation_id, &route.model, call.exclude)?;
                Some(approved(permit, plan.request)?)
            }
        };
        let running = self.start_running(conversation_id)?;
        let replaced = self.replaceable_reply(conversation_id)?;
        self.store.delete_message(&replaced.id)?;
        self.write_reply(backend, request, conversation_id, route, Target::New(None), &running, sink).await
    }

    /// Replaces one of the user's messages with `text` and writes a new
    /// reply to it ("Edit and resend"). Every message after it is deleted;
    /// the notes attached to it go again, as they were sent the first time.
    /// Errors returned here happen before anything is changed.
    // Each argument is one distinct piece of the request.
    #[allow(clippy::too_many_arguments)]
    pub async fn edit_with(
        &self,
        backend: Backend<'_>,
        permit: &Permit,
        conversation_id: &str,
        message_id: &str,
        route: &Route,
        text: &str,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        require(permit, Action::ProviderSend, &route.provider)?;
        self.existing(conversation_id)?;
        let original = self.editable(conversation_id, message_id)?;
        check_outgoing(&Outgoing { text, attachments: original.attachments.clone() })?;
        let request = match &backend {
            Backend::Local(_) => None,
            Backend::Cloud(call) => {
                let plan = self.plan_edit(conversation_id, message_id, &route.model, text, call.exclude)?;
                Some(approved(permit, plan.request)?)
            }
        };
        let running = self.start_running(conversation_id)?;
        let original = self.editable(conversation_id, message_id)?;
        let removed = self.store.delete_messages_from(conversation_id, message_id)?;
        tracing::info!(conversation = conversation_id, removed, "message edited and sent again");
        let user = self.store.insert_message_with_attachments(
            &new_id(),
            conversation_id,
            MessageRole::User,
            text,
            None,
            MessageStatus::Complete,
            &original.attachments,
        )?;
        self.write_reply(backend, request, conversation_id, route, Target::New(Some(user)), &running, sink).await
    }

    /// Continues the last reply after it was cut off at its length limit:
    /// the model is asked to go on, and what it writes is added to the same
    /// reply.
    pub async fn continue_with(
        &self,
        backend: Backend<'_>,
        permit: &Permit,
        conversation_id: &str,
        route: &Route,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        require(permit, Action::ProviderSend, &route.provider)?;
        self.existing(conversation_id)?;
        let request = match &backend {
            Backend::Local(_) => None,
            Backend::Cloud(call) => {
                let plan = self.plan_continue(conversation_id, &route.model, call.exclude)?;
                Some(approved(permit, plan.request)?)
            }
        };
        let running = self.start_running(conversation_id)?;
        let reply = self.continuable_reply(conversation_id)?;
        self.write_reply(backend, request, conversation_id, route, Target::Extend(reply), &running, sink).await
    }

    /// The reply length in Settings.
    pub fn reply_length(&self) -> Result<ReplyLength, ChatError> {
        Ok(self.store.get_setting(REPLY_LENGTH_KEY)?.and_then(|v| ReplyLength::parse(&v)).unwrap_or_default())
    }

    /// The cloud request that sending `text` would make, without saving or
    /// sending anything.
    pub fn plan_send<'m>(
        &self,
        conversation_id: Option<&str>,
        model: &str,
        message: impl Into<Outgoing<'m>>,
        exclude: &[String],
    ) -> Result<CloudPlan, ChatError> {
        let message = message.into();
        check_outgoing(&message)?;
        let mut turns = match conversation_id {
            Some(id) => {
                self.existing(id)?;
                planned_turns(&self.store.messages(id)?, exclude)
            }
            None => Vec::new(),
        };
        turns.push(PlannedTurn {
            message_id: None,
            role: Role::User,
            text: model_text(message.text, &message.attachments),
            attachments: message.attachments.iter().map(|a| a.title.clone()).collect(),
            included: true,
        });
        Ok(plan(model, self.reply_length()?, turns))
    }

    /// The cloud request that editing `message_id` to `text` and sending it
    /// again would make, without changing or sending anything.
    pub fn plan_edit(
        &self,
        conversation_id: &str,
        message_id: &str,
        model: &str,
        text: &str,
        exclude: &[String],
    ) -> Result<CloudPlan, ChatError> {
        self.existing(conversation_id)?;
        let original = self.editable(conversation_id, message_id)?;
        check_outgoing(&Outgoing { text, attachments: original.attachments.clone() })?;
        let before: Vec<MessageRow> =
            self.store.messages(conversation_id)?.into_iter().take_while(|m| m.id != message_id).collect();
        let mut turns = planned_turns(&before, exclude);
        turns.push(PlannedTurn {
            message_id: None,
            role: Role::User,
            text: model_text(text, &original.attachments),
            attachments: original.attachments.iter().map(|a| a.title.clone()).collect(),
            included: true,
        });
        Ok(plan(model, self.reply_length()?, turns))
    }

    /// The cloud request that continuing the cut-off last reply would make,
    /// without sending anything.
    pub fn plan_continue(
        &self,
        conversation_id: &str,
        model: &str,
        exclude: &[String],
    ) -> Result<CloudPlan, ChatError> {
        self.existing(conversation_id)?;
        self.continuable_reply(conversation_id)?;
        let mut turns = planned_turns(&self.store.messages(conversation_id)?, exclude);
        turns.push(continue_turn());
        Ok(plan(model, self.reply_length()?, turns))
    }

    /// A finished reply (complete or stopped, with text), to save as a note.
    pub fn reply(&self, message_id: &str) -> Result<(ConversationRow, MessageRow), ChatError> {
        let message = self.store.message(message_id)?.ok_or(ChatError::NotFound)?;
        let finished = matches!(message.status, MessageStatus::Complete | MessageStatus::Stopped);
        if message.role != MessageRole::Assistant || !finished || message.content.trim().is_empty() {
            return Err(ChatError::NotAReply);
        }
        let conversation = self.existing(&message.conversation_id)?;
        Ok((conversation, message))
    }

    /// The cloud request that writing the last reply again would make,
    /// without saving or sending anything.
    pub fn plan_retry(&self, conversation_id: &str, model: &str, exclude: &[String]) -> Result<CloudPlan, ChatError> {
        self.existing(conversation_id)?;
        let replaced = self.replaceable_reply(conversation_id)?;
        let messages: Vec<MessageRow> =
            self.store.messages(conversation_id)?.into_iter().filter(|m| m.id != replaced.id).collect();
        Ok(plan(model, self.reply_length()?, planned_turns(&messages, exclude)))
    }

    /// The last message, if it is a reply that is not being written.
    fn replaceable_reply(&self, conversation_id: &str) -> Result<MessageRow, ChatError> {
        match self.store.messages(conversation_id)?.pop() {
            Some(m) if m.role == MessageRole::Assistant && m.status != MessageStatus::Streaming => Ok(m),
            _ => Err(ChatError::NothingToRetry),
        }
    }

    /// The last message, if it is a reply cut off at its length limit.
    fn continuable_reply(&self, conversation_id: &str) -> Result<MessageRow, ChatError> {
        match self.store.messages(conversation_id)?.pop() {
            Some(m)
                if m.role == MessageRole::Assistant
                    && m.status == MessageStatus::Complete
                    && m.cut_off
                    && !m.content.trim().is_empty() =>
            {
                Ok(m)
            }
            _ => Err(ChatError::NothingToContinue),
        }
    }

    /// One of the user's messages in this conversation.
    fn editable(&self, conversation_id: &str, message_id: &str) -> Result<MessageRow, ChatError> {
        match self.store.message(message_id)? {
            Some(m) if m.conversation_id == conversation_id && m.role == MessageRole::User => Ok(m),
            _ => Err(ChatError::NotEditable),
        }
    }

    // Each argument is one distinct piece of the reply; a struct would only
    // rename them.
    #[allow(clippy::too_many_arguments)]
    async fn write_reply(
        &self,
        backend: Backend<'_>,
        request: Option<PreparedRequest>,
        conversation_id: &str,
        route: &Route,
        target: Target,
        running: &Running<'_>,
        sink: &mut (dyn FnMut(Update) + Send),
    ) -> Result<MessageRow, ChatError> {
        let model = route.model.as_str();
        let length = self.reply_length()?;
        let (reply, user, earlier) = match target {
            Target::New(user) => {
                let reply = self.store.insert_message(
                    &new_id(),
                    conversation_id,
                    MessageRole::Assistant,
                    "",
                    Some(model),
                    MessageStatus::Streaming,
                )?;
                (reply, user, None)
            }
            Target::Extend(earlier) => (self.store.reopen_message(&earlier.id)?, None, Some(earlier)),
        };
        let reply = self.store.set_message_route(&reply.id, &route.provider, &route.reason)?;
        sink(Update::Started { conversation: self.existing(conversation_id)?, user, reply: reply.clone() });

        let started = std::time::Instant::now();
        let mut text = match &earlier {
            Some(e) => Text::continuing(&e.content, e.thinking.as_deref().unwrap_or_default()),
            None => Text::default(),
        };
        let (ending, usage) = match (backend, request) {
            (Backend::Cloud(call), Some(request)) => {
                let (ending, usage) = stream_cloud(&call, &request, &running.stop, &mut text, sink).await;
                if let Some((usage, estimated)) = usage {
                    self.record_usage(conversation_id, &reply.id, &request.model, usage, estimated)?;
                }
                // The real cost is recorded; release the worst case.
                drop(call.reservation);
                (ending, usage.map(|(u, _)| u))
            }
            (Backend::Local(ollama), _) => {
                let mut history = history(&self.store.messages(conversation_id)?);
                if earlier.is_some() {
                    history.push(ChatTurn { role: Role::User, content: CONTINUE_PROMPT.into() });
                }
                (stream_local(ollama, model, length, &history, &running.stop, &mut text, sink).await, None)
            }
            (Backend::Cloud(_), None) => unreachable!("a cloud reply always has its approved request"),
        };
        let mut outcome = text.into_outcome(&ending);
        if let Some(e) = &earlier {
            // The figures cover the whole reply, both parts.
            let add = |a: Option<u64>, b: Option<u64>| a.zip(b).map(|(a, b)| a + b).or(a).or(b);
            outcome.eval_count = add(e.eval_count, outcome.eval_count);
            outcome.eval_duration_ms = add(e.eval_duration_ms, outcome.eval_duration_ms);
        }
        tracing::info!(
            continued = earlier.is_some(),
            cut_off = outcome.cut_off,
            conversation = conversation_id,
            provider = route.provider.as_str(),
            model,
            status = ?outcome.status,
            error_code = outcome.error_code.as_deref(),
            eval_count = outcome.eval_count,
            input_tokens = usage.map(|u| u.input),
            output_tokens = usage.map(|u| u.output),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "reply finished"
        );
        Ok(self.store.finish_message(&reply.id, &outcome)?)
    }

    fn record_usage(
        &self,
        conversation_id: &str,
        message_id: &str,
        model: &str,
        usage: TokenUsage,
        estimated: bool,
    ) -> Result<(), ChatError> {
        let cost = anthropic::model(model).map(|m| m.cost(&usage)).unwrap_or_default();
        self.store.insert_usage(&UsageRow {
            id: new_id(),
            at_ms: now_ms(),
            provider: anthropic::PROVIDER.into(),
            model: model.into(),
            conversation_id: Some(conversation_id.into()),
            message_id: Some(message_id.into()),
            input_tokens: usage.input,
            output_tokens: usage.output,
            cache_read_tokens: usage.cache_read,
            cache_write_tokens: usage.cache_write,
            cost_nano_usd: cost,
            estimated,
        })?;
        Ok(())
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

/// Where a reply's text goes: a new message (after the user's message, if
/// one was just saved), or an earlier reply that is being continued.
enum Target {
    New(Option<MessageRow>),
    Extend(MessageRow),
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
    /// Bytes that were already there before this request: a continued
    /// reply's earlier text.
    earlier: usize,
}

impl Text {
    fn continuing(content: &str, thinking: &str) -> Self {
        Self { content: content.to_owned(), thinking: thinking.to_owned(), earlier: content.len() + thinking.len() }
    }

    /// Bytes received for this request.
    fn received(&self) -> usize {
        (self.content.len() + self.thinking.len()).saturating_sub(self.earlier)
    }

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
            cut_off: stats.is_some_and(|s| omnia_ai::is_cut_off(s.done_reason.as_deref())),
        }
    }
}

async fn stream_local(
    ollama: &Ollama,
    model: &str,
    length: ReplyLength,
    history: &[ChatTurn],
    stop: &Notify,
    text: &mut Text,
    sink: &mut (dyn FnMut(Update) + Send),
) -> Ending {
    let mut stream = tokio::select! {
        biased;
        () = stop.notified() => return Ending::Stopped,
        started = ollama.chat_with(model, length, history) => match started {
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

/// Streams an approved cloud request. Returns how it ended and, if the
/// provider saw the request, its token usage and whether that is an
/// estimate (a reply cut off before its final count).
async fn stream_cloud(
    call: &CloudCall<'_>,
    request: &PreparedRequest,
    stop: &Notify,
    text: &mut Text,
    sink: &mut (dyn FnMut(Update) + Send),
) -> (Ending, Option<(TokenUsage, bool)>) {
    let mut stream = tokio::select! {
        biased;
        () = stop.notified() => return (Ending::Stopped, None),
        started = call.client.chat(call.key, request, &request.hash) => match started {
            Ok(stream) => stream,
            Err(e) => return (Ending::Failed(e), None),
        },
    };
    let ending = loop {
        // Dropping `stream` on stop closes the connection, which ends the
        // request at Anthropic too.
        let next = tokio::select! {
            biased;
            () = stop.notified() => break Ending::Stopped,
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
            Ok(Some(ChatChunk::Done(stats))) => break Ending::Done(stats),
            Ok(None) => break Ending::Failed(AiError::CloudInterrupted),
            Err(e) => break Ending::Failed(e),
        }
    };
    let reported = stream.usage_so_far();
    if reported.input == 0 {
        // Nothing reached the model, so nothing is billed.
        return (ending, None);
    }
    let finished = matches!(ending, Ending::Done(_)) || matches!(ending, Ending::Failed(AiError::CloudRefused));
    if finished {
        return (ending, Some((reported, false)));
    }
    // Cut off: the output count lags behind. Count what arrived, generously.
    let received = text.received() as u64;
    let usage = TokenUsage { output: reported.output.max(received.div_ceil(2)), ..reported };
    (ending, Some((usage, true)))
}

/// The permit must be for exactly this request body.
fn approved(permit: &Permit, request: PreparedRequest) -> Result<PreparedRequest, ChatError> {
    match permit.binding() {
        Some(hash) if hash == request.hash => Ok(request),
        Some(_) => Err(ChatError::ApprovalOutdated),
        None => Err(ChatError::NotAuthorized),
    }
}

fn check_outgoing(message: &Outgoing<'_>) -> Result<(), ChatError> {
    let text = message.text;
    if text.trim().is_empty() {
        return Err(ChatError::EmptyMessage);
    }
    let chars = text.chars().count();
    if chars > MAX_MESSAGE_CHARS {
        return Err(ChatError::MessageTooLong { chars });
    }
    if message.attachments.len() > MAX_ATTACHMENTS {
        return Err(ChatError::TooManyAttachments);
    }
    if !message.attachments.is_empty() {
        let chars = model_text(text, &message.attachments).chars().count();
        if chars > MAX_SENT_CHARS {
            return Err(ChatError::AttachmentsTooLong { chars });
        }
    }
    Ok(())
}

/// What a model reads for a message: each attached note in a `<note>`
/// block, then the message itself. Without attachments, the text as typed.
pub fn model_text(text: &str, attachments: &[AttachmentRow]) -> String {
    if attachments.is_empty() {
        return text.to_owned();
    }
    let mut out = String::new();
    for a in attachments {
        let title = a.title.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
        out.push_str(&format!("<note title=\"{title}\">\n{}\n</note>\n\n", a.body.trim_end()));
    }
    out.push_str(text);
    out
}

/// The saved messages a cloud request would carry, the same ones a local
/// model gets, each marked whether the user kept it.
fn planned_turns(messages: &[MessageRow], exclude: &[String]) -> Vec<PlannedTurn> {
    messages
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .map(|m| PlannedTurn {
            message_id: Some(m.id.clone()),
            role: role(m.role),
            text: model_text(&m.content, &m.attachments),
            attachments: m.attachments.iter().map(|a| a.title.clone()).collect(),
            included: !exclude.contains(&m.id),
        })
        .collect()
}

/// The request asking the model to go on with a cut-off reply.
fn continue_turn() -> PlannedTurn {
    PlannedTurn {
        message_id: None,
        role: Role::User,
        text: CONTINUE_PROMPT.into(),
        attachments: Vec::new(),
        included: true,
    }
}

fn plan(model: &str, length: ReplyLength, turns: Vec<PlannedTurn>) -> CloudPlan {
    let sent: Vec<ChatTurn> =
        turns.iter().filter(|t| t.included).map(|t| ChatTurn { role: t.role, content: t.text.clone() }).collect();
    CloudPlan { request: anthropic::prepare_with(model, length, &sent), turns }
}

fn role(role: MessageRole) -> Role {
    match role {
        MessageRole::User => Role::User,
        MessageRole::Assistant => Role::Assistant,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// What is sent to the model: every message with text, in order, user
/// messages with their attached notes. Reasoning is not sent back, and
/// empty failed replies are skipped.
fn history(messages: &[MessageRow]) -> Vec<ChatTurn> {
    messages
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .map(|m| ChatTurn { role: role(m.role), content: model_text(&m.content, &m.attachments) })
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
        AiError::NoKey => "no_key",
        AiError::Credential(_) => "credential_error",
        AiError::UnknownModel { .. } => "unknown_model",
        AiError::CloudUnreachable => "cloud_unreachable",
        AiError::CloudAuth => "cloud_auth",
        AiError::CloudForbidden { .. } => "cloud_forbidden",
        AiError::CloudRateLimited { .. } => "cloud_rate_limited",
        AiError::CloudOverloaded => "cloud_overloaded",
        AiError::CloudRejected { .. } => "cloud_rejected",
        AiError::CloudError { .. } => "cloud_error",
        AiError::CloudStalled { .. } => "cloud_stalled",
        AiError::CloudInterrupted => "interrupted",
        AiError::CloudRefused => "cloud_refused",
        AiError::PayloadMismatch => "payload_mismatch",
    }
}

/// What the model is asked to write a title from. Long messages are cut:
/// their start says what the conversation is about.
fn title_prompt(question: &str, reply: &str) -> String {
    let start = |text: &str| -> String { text.chars().take(TITLE_SOURCE_CHARS).collect() };
    format!(
        "Write a title for this conversation in at most six words, in the language of the message. \
         Reply with the title only, without quotes or punctuation at the end.\n\n\
         Message:\n{}\n\nReply:\n{}",
        start(question),
        start(reply)
    )
}

/// The model's title as a sidebar label: its first line, without the
/// quotes, markdown or "Title:" models add, shortened like any title.
fn clean_title(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let line = line.trim_start_matches('#').trim();
    let line = line.strip_prefix("Title:").or_else(|| line.strip_prefix("title:")).unwrap_or(line);
    let wrapping: &[char] = &['"', '\'', '`', '*', '_', '“', '”', '«', '»', ' '];
    let line = line.trim_matches(wrapping).trim_end_matches(['.', ':']).trim_matches(wrapping);
    if line.is_empty() {
        return None;
    }
    Some(auto_title(line))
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
    fn attached_notes_come_before_the_message_with_their_titles_escaped() {
        assert_eq!(model_text("Plain", &[]), "Plain");
        let note = |title: &str, body: &str| AttachmentRow {
            note_id: "n".into(),
            title: title.into(),
            revision: 1,
            body: body.into(),
        };
        let text = model_text("Summarise", &[note("Plan \"A\" <draft>", "Step one\n\n"), note("B & C", "Two")]);
        assert_eq!(
            text,
            "<note title=\"Plan &quot;A&quot; &lt;draft>\">\nStep one\n</note>\n\n\
             <note title=\"B &amp; C\">\nTwo\n</note>\n\nSummarise"
        );
    }

    #[test]
    fn too_many_or_too_long_attachments_are_refused() {
        let note = |body: String| AttachmentRow { note_id: "n".into(), title: "T".into(), revision: 1, body };
        let many = Outgoing { text: "hi", attachments: (0..=MAX_ATTACHMENTS).map(|_| note("x".into())).collect() };
        assert!(matches!(check_outgoing(&many), Err(ChatError::TooManyAttachments)));
        let long = Outgoing { text: "hi", attachments: vec![note("x".repeat(MAX_SENT_CHARS))] };
        assert!(matches!(check_outgoing(&long), Err(ChatError::AttachmentsTooLong { .. })));
        let fine = Outgoing { text: "hi", attachments: vec![note("x".repeat(1000))] };
        assert!(check_outgoing(&fine).is_ok());
    }

    #[test]
    fn model_titles_lose_quotes_markdown_and_labels() {
        assert_eq!(clean_title("\"Paris trip plan\"\n").as_deref(), Some("Paris trip plan"));
        assert_eq!(clean_title("\n## **Rust lifetimes explained**.").as_deref(), Some("Rust lifetimes explained"));
        assert_eq!(clean_title("Title: Weekly budget").as_deref(), Some("Weekly budget"));
        assert_eq!(clean_title("  \n \"\" ").as_deref(), None);
        assert!(clean_title(&"word ".repeat(40)).unwrap().chars().count() <= AUTO_TITLE_CHARS);
    }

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
