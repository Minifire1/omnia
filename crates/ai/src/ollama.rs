//! Client for the Ollama HTTP API (`/api/version`, `/api/tags`, `/api/chat`).

use std::collections::VecDeque;
use std::time::Duration;

use omnia_kernel::{Egress, Url};
use serde::{Deserialize, Serialize};

use crate::{AiError, ReplyLength};

/// Loading a large model from disk can take minutes before the first token.
const DEFAULT_RESPONSE_TIMEOUT: Duration = Duration::from_secs(300);
/// Once a reply is streaming, a long silence means Ollama is stuck.
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// Quick requests (version, model list) answer at once or not at all.
const QUICK_TIMEOUT: Duration = Duration::from_secs(10);
/// Error bodies are short JSON; never buffer an unbounded one.
const MAX_ERROR_BODY: usize = 16 * 1024;
/// The context OMNIA asks Ollama for, in tokens. Without it Ollama uses its
/// own setting, which its app lets people raise to 128k: every model is then
/// loaded with memory for 128k tokens, which on a 12 GB card pushes layers
/// off the GPU and makes the first token take minutes.
const MIN_CONTEXT: u64 = 8_192;
const MAX_CONTEXT: u64 = 32_768;
/// Room kept for the reply when its length has no token limit.
const REPLY_ROOM: u64 = 8_192;
/// The chat template's own tokens around the messages.
const TEMPLATE_ROOM: u64 = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// One message of the conversation history sent to the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatTurn {
    pub role: Role,
    pub content: String,
}

/// A model installed in Ollama.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub name: String,
    pub size_bytes: u64,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
}

/// Figures a provider reports when a reply finishes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplyStats {
    pub done_reason: Option<String>,
    /// Tokens generated.
    pub eval_count: Option<u64>,
    pub eval_duration_ms: Option<u64>,
    /// What a cloud provider counted for billing.
    pub usage: Option<TokenUsage>,
}

/// Tokens a cloud request used, as the provider counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

/// One piece of a streamed reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatChunk {
    /// Reasoning text from a thinking model (e.g. qwen3), shown apart from the answer.
    Thinking(String),
    /// Answer text.
    Content(String),
    /// The last chunk.
    Done(ReplyStats),
}

/// A handle to one Ollama server. Cheap to clone.
#[derive(Clone)]
pub struct Ollama {
    egress: Egress,
    base: Url,
    response_timeout: Duration,
    idle_timeout: Duration,
}

impl Ollama {
    /// Where Ollama listens unless the user changed it.
    pub const DEFAULT_URL: &'static str = "http://127.0.0.1:11434";

    pub fn new(egress: Egress, mut base: Url) -> Self {
        // `Url::join` replaces the last path segment unless the path ends in '/'.
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        Self { egress, base, response_timeout: DEFAULT_RESPONSE_TIMEOUT, idle_timeout: DEFAULT_IDLE_TIMEOUT }
    }

    /// Shorter waits, for tests of the stall handling.
    pub fn with_timeouts(mut self, response: Duration, idle: Duration) -> Self {
        self.response_timeout = response;
        self.idle_timeout = idle;
        self
    }

    pub fn base_url(&self) -> &Url {
        &self.base
    }

    fn address(&self) -> String {
        self.base.as_str().trim_end_matches('/').to_owned()
    }

    fn endpoint(&self, path: &str) -> Url {
        self.base.join(path).expect("API paths are valid relative URLs")
    }

    /// Ollama's version. Also the cheapest way to tell whether it is running.
    pub async fn version(&self) -> Result<String, AiError> {
        #[derive(Deserialize)]
        struct Version {
            version: String,
        }
        let body: Version = self.get_json("api/version").await?;
        Ok(body.version)
    }

    /// The models installed in Ollama, sorted by name.
    pub async fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        #[derive(Deserialize)]
        struct Tags {
            models: Vec<Tag>,
        }
        #[derive(Deserialize)]
        struct Tag {
            name: String,
            #[serde(default)]
            size: u64,
            #[serde(default)]
            details: Details,
        }
        #[derive(Deserialize, Default)]
        struct Details {
            parameter_size: Option<String>,
            quantization_level: Option<String>,
        }
        let tags: Tags = self.get_json("api/tags").await?;
        let mut models: Vec<ModelInfo> = tags
            .models
            .into_iter()
            .map(|t| ModelInfo {
                name: t.name,
                size_bytes: t.size,
                parameter_size: t.details.parameter_size.filter(|s| !s.is_empty()),
                quantization: t.details.quantization_level.filter(|s| !s.is_empty()),
            })
            .collect();
        models.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(models)
    }

    /// Starts a streamed chat reply at the default reply length. See
    /// [`Ollama::chat_with`].
    pub async fn chat(&self, model: &str, history: &[ChatTurn]) -> Result<ReplyStream, AiError> {
        self.chat_with(model, ReplyLength::default(), history).await
    }

    /// Starts a streamed chat reply with the reply length's instruction (as
    /// a system message) and token limit. Dropping the returned stream
    /// closes the connection, which makes Ollama stop generating.
    pub async fn chat_with(
        &self,
        model: &str,
        length: ReplyLength,
        history: &[ChatTurn],
    ) -> Result<ReplyStream, AiError> {
        let system = length.instruction().map(|content| Message { role: "system", content });
        let messages = system.into_iter().chain(history.iter().map(Message::from)).collect();
        let options = Options { num_ctx: context_window(length, history), num_predict: length.local_max_tokens() };
        self.start(&Request { model, messages, stream: true, think: None, options }).await
    }

    /// A short answer, without thinking, for small jobs such as naming a
    /// conversation. `num_ctx` should match the conversation's last request
    /// (see [`context_window`]) so that Ollama keeps the loaded model
    /// instead of loading it again with another context size.
    pub async fn quick_reply(
        &self,
        model: &str,
        prompt: &[ChatTurn],
        num_ctx: u64,
        max_tokens: u64,
    ) -> Result<String, AiError> {
        let messages = prompt.iter().map(Message::from).collect();
        let options = Options { num_ctx, num_predict: Some(max_tokens) };
        let mut stream = self.start(&Request { model, messages, stream: true, think: Some(false), options }).await?;
        let mut text = String::new();
        while let Some(chunk) = stream.next().await? {
            if let ChatChunk::Content(c) = chunk {
                text.push_str(&c);
            }
        }
        Ok(text)
    }

    async fn start(&self, body: &Request<'_>) -> Result<ReplyStream, AiError> {
        let request = self
            .egress
            .post(&self.endpoint("api/chat"))?
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(serde_json::to_vec(body).expect("serializable"));

        let response = self.send(request, self.response_timeout).await?;
        if !response.status().is_success() {
            let status = response.status();
            let message = error_message(response).await;
            if status == reqwest::StatusCode::NOT_FOUND && message.contains("not found") {
                return Err(AiError::ModelNotFound { model: body.model.to_owned() });
            }
            return Err(self.status_error(status, message));
        }
        Ok(ReplyStream {
            response,
            buffer: Vec::new(),
            pending: VecDeque::new(),
            idle_timeout: self.idle_timeout,
            finished: false,
        })
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, AiError> {
        let request = self.egress.get(&self.endpoint(path))?;
        let response = self.send(request, QUICK_TIMEOUT).await?;
        let status = response.status();
        if !status.is_success() {
            let message = error_message(response).await;
            return Err(self.status_error(status, message));
        }
        let bytes = tokio::time::timeout(QUICK_TIMEOUT, response.bytes())
            .await
            .map_err(|_| AiError::Stalled { seconds: QUICK_TIMEOUT.as_secs() })?
            .map_err(|_| AiError::Interrupted)?;
        serde_json::from_slice(&bytes).map_err(|e| AiError::NotOllama {
            address: self.address(),
            detail: format!("unexpected reply to {path}: {e}"),
        })
    }

    async fn send(&self, request: reqwest::RequestBuilder, wait: Duration) -> Result<reqwest::Response, AiError> {
        match tokio::time::timeout(wait, request.send()).await {
            Err(_) => Err(AiError::Stalled { seconds: wait.as_secs() }),
            Ok(Err(e)) if e.is_connect() => Err(AiError::Unreachable { address: self.address() }),
            Ok(Err(e)) if e.is_timeout() => Err(AiError::Stalled { seconds: wait.as_secs() }),
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "request to Ollama failed");
                Err(AiError::Interrupted)
            }
            Ok(Ok(response)) => Ok(response),
        }
    }

    fn status_error(&self, status: reqwest::StatusCode, message: String) -> AiError {
        if status.is_redirection() {
            return AiError::NotOllama {
                address: self.address(),
                detail: "it redirected the request elsewhere, which OMNIA never follows".into(),
            };
        }
        if message.is_empty() {
            return AiError::NotOllama { address: self.address(), detail: format!("HTTP {status}") };
        }
        AiError::Ollama { message }
    }
}

/// The body of an `/api/chat` request.
#[derive(Serialize)]
struct Request<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    stream: bool,
    /// `Some(false)` turns a thinking model's reasoning off.
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
    options: Options,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a str,
}

impl<'a> From<&'a ChatTurn> for Message<'a> {
    fn from(turn: &'a ChatTurn) -> Self {
        let role = match turn.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        Self { role, content: &turn.content }
    }
}

#[derive(Serialize)]
struct Options {
    num_ctx: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_predict: Option<u64>,
}

/// The context to load the model with: the conversation plus room for the
/// reply, rounded up to a power of two so that a growing chat rarely makes
/// Ollama reload the model, between [`MIN_CONTEXT`] and [`MAX_CONTEXT`].
/// Past the maximum Ollama drops the oldest messages, as it always has.
pub fn context_window(length: ReplyLength, history: &[ChatTurn]) -> u64 {
    // About 4 characters per token in English; 3 leaves a margin for other
    // languages and code.
    let chars: usize =
        length.instruction().map_or(0, str::len) + history.iter().map(|t| t.content.len()).sum::<usize>();
    let prompt = chars as u64 / 3 + TEMPLATE_ROOM;
    let reply = length.local_max_tokens().unwrap_or(REPLY_ROOM);
    (prompt + reply).next_power_of_two().clamp(MIN_CONTEXT, MAX_CONTEXT)
}

/// Reads Ollama's `{"error": "..."}` body, or the start of whatever came back.
async fn error_message(mut response: reqwest::Response) -> String {
    let mut body = Vec::new();
    while body.len() < MAX_ERROR_BODY {
        match tokio::time::timeout(QUICK_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    body.truncate(MAX_ERROR_BODY);
    #[derive(Deserialize)]
    struct ErrorBody {
        error: String,
    }
    match serde_json::from_slice::<ErrorBody>(&body) {
        Ok(parsed) => parsed.error,
        Err(_) => String::from_utf8_lossy(&body).trim().chars().take(300).collect(),
    }
}

/// A reply arriving from Ollama as newline-delimited JSON.
pub struct ReplyStream {
    response: reqwest::Response,
    buffer: Vec<u8>,
    pending: VecDeque<ChatChunk>,
    idle_timeout: Duration,
    finished: bool,
}

impl ReplyStream {
    /// The next piece of the reply; `Ok(None)` after [`ChatChunk::Done`].
    pub async fn next(&mut self) -> Result<Option<ChatChunk>, AiError> {
        loop {
            if let Some(chunk) = self.pending.pop_front() {
                if matches!(chunk, ChatChunk::Done(_)) {
                    self.finished = true;
                    self.pending.clear();
                }
                return Ok(Some(chunk));
            }
            if self.finished {
                return Ok(None);
            }
            let read = tokio::time::timeout(self.idle_timeout, self.response.chunk())
                .await
                .map_err(|_| AiError::Stalled { seconds: self.idle_timeout.as_secs() })?;
            match read {
                Ok(Some(bytes)) => {
                    self.buffer.extend_from_slice(&bytes);
                    self.parse_complete_lines()?;
                }
                // The body ended without a `done` line, or the connection broke.
                Ok(None) => {
                    self.parse_trailing_line()?;
                    if self.pending.is_empty() {
                        return Err(AiError::Interrupted);
                    }
                }
                Err(_) => return Err(AiError::Interrupted),
            }
        }
    }

    fn parse_complete_lines(&mut self) -> Result<(), AiError> {
        while let Some(end) = self.buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            self.parse_line(&line)?;
        }
        Ok(())
    }

    fn parse_trailing_line(&mut self) -> Result<(), AiError> {
        let rest = std::mem::take(&mut self.buffer);
        self.parse_line(&rest)
    }

    fn parse_line(&mut self, line: &[u8]) -> Result<(), AiError> {
        #[derive(Deserialize)]
        struct Line {
            message: Option<Message>,
            #[serde(default)]
            done: bool,
            done_reason: Option<String>,
            eval_count: Option<u64>,
            eval_duration: Option<u64>,
            error: Option<String>,
        }
        #[derive(Deserialize)]
        struct Message {
            #[serde(default)]
            content: String,
            #[serde(default)]
            thinking: Option<String>,
        }

        let text = line.trim_ascii();
        if text.is_empty() {
            return Ok(());
        }
        let parsed: Line = serde_json::from_slice(text).map_err(|e| AiError::NotOllama {
            address: "the configured address".into(),
            detail: format!("a reply line was not valid JSON: {e}"),
        })?;
        if let Some(message) = parsed.error {
            return Err(AiError::Ollama { message });
        }
        if let Some(message) = parsed.message {
            if let Some(thinking) = message.thinking.filter(|t| !t.is_empty()) {
                self.pending.push_back(ChatChunk::Thinking(thinking));
            }
            if !message.content.is_empty() {
                self.pending.push_back(ChatChunk::Content(message.content));
            }
        }
        if parsed.done {
            self.pending.push_back(ChatChunk::Done(ReplyStats {
                done_reason: parsed.done_reason,
                eval_count: parsed.eval_count,
                eval_duration_ms: parsed.eval_duration.map(|ns| ns / 1_000_000),
                usage: None,
            }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turns(chars: usize) -> Vec<ChatTurn> {
        vec![ChatTurn { role: Role::User, content: "x".repeat(chars) }]
    }

    #[test]
    fn the_context_grows_with_the_chat_in_a_few_steps() {
        assert_eq!(context_window(ReplyLength::Short, &turns(10)), 8_192, "short replies need less room");
        assert_eq!(context_window(ReplyLength::Normal, &turns(10)), 16_384);
        assert_eq!(context_window(ReplyLength::Normal, &turns(20_000)), 16_384);
        assert_eq!(context_window(ReplyLength::Normal, &turns(30_000)), 32_768);
        assert_eq!(context_window(ReplyLength::Long, &turns(10_000_000)), 32_768);
    }
}
