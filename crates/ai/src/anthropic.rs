//! Client for the Anthropic Messages API (`POST /v1/messages`, streamed).
//!
//! There is no official Rust SDK, so this speaks the documented HTTP API
//! directly. A request is built once by [`prepare`] into the exact bytes that
//! will be sent; the consent screen shows those bytes and the user approves
//! their BLAKE3 digest. [`Anthropic::chat`] refuses to send a body whose
//! digest differs from the approved one, so nothing can be added after
//! consent.
//!
//! Prices come from a table shipped with the app (checked against
//! <https://platform.claude.com/docs/en/about-claude/pricing> on
//! [`PRICES_AS_OF`]); there is no pricing API.

use std::collections::VecDeque;
use std::time::Duration;

use omnia_kernel::{Egress, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{AiError, ChatChunk, ChatTurn, ReplyLength, ReplyStats, TokenUsage};

/// The provider id the security policy and the database use.
pub const PROVIDER: &str = "anthropic";
/// Where requests go. Egress allows this host over HTTPS only.
pub const API_BASE: &str = "https://api.anthropic.com/";
/// The `anthropic-version` header sent with every request.
pub const API_VERSION: &str = "2026-10-21";
/// The longest reply a request may ask for, thinking included. It bounds the
/// worst-case cost shown on the consent screen and checked against the cap.
pub const MAX_OUTPUT_TOKENS: u64 = 16_000;
/// When the price table below was last checked against Anthropic's page.
pub const PRICES_AS_OF: &str = "2026-12-09";

/// Waiting for the first event: the model may think for a while first.
const DEFAULT_RESPONSE_TIMEOUT: Duration = Duration::from_secs(120);
/// Anthropic sends `ping` events while a reply is open, so a long silence
/// means the connection is dead.
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const QUICK_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ERROR_BODY: usize = 16 * 1024;

/// Prices in billionths of a US dollar per token ($1 per million tokens is
/// 1,000 here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prices {
    pub input: i64,
    pub output: i64,
    pub cache_write: i64,
    pub cache_read: i64,
}

/// A Claude model OMNIA offers, with its prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudModel {
    pub id: &'static str,
    pub label: &'static str,
    pub prices: Prices,
    /// Higher prices for prompts over this many input tokens, if the model
    /// has them.
    pub long_prompt: Option<(u64, Prices)>,
}

/// The models offered, best first. The first is the default for "Try with
/// Claude". Prices from Anthropic's pricing page on [`PRICES_AS_OF`].
pub const MODELS: &[CloudModel] = &[
    CloudModel {
        id: "claude-opus-5-5",
        label: "Claude Opus 5.5",
        prices: Prices { input: 4_000, output: 20_000, cache_write: 5_000, cache_read: 200 },
        long_prompt: None,
    },
    CloudModel {
        id: "claude-sonnet-5-5",
        label: "Claude Sonnet 5.5",
        prices: Prices { input: 2_000, output: 10_000, cache_write: 2_500, cache_read: 100 },
        long_prompt: None,
    },
    CloudModel {
        id: "claude-haiku-5-5",
        label: "Claude Haiku 5.5",
        prices: Prices { input: 100, output: 500, cache_write: 125, cache_read: 10 },
        long_prompt: Some((100_000, Prices { input: 500, output: 2_500, cache_write: 625, cache_read: 50 })),
    },
];

pub fn model(id: &str) -> Option<&'static CloudModel> {
    MODELS.iter().find(|m| m.id == id)
}

impl CloudModel {
    fn prices_for(&self, prompt_tokens: u64) -> Prices {
        match self.long_prompt {
            Some((threshold, long)) if prompt_tokens > threshold => long,
            _ => self.prices,
        }
    }

    /// What a request with this usage costs, in billionths of a dollar.
    pub fn cost(&self, usage: &TokenUsage) -> i64 {
        let prompt = usage.input + usage.cache_read + usage.cache_write;
        let p = self.prices_for(prompt);
        let n = |tokens: u64| i64::try_from(tokens).unwrap_or(i64::MAX);
        n(usage.input)
            .saturating_mul(p.input)
            .saturating_add(n(usage.output).saturating_mul(p.output))
            .saturating_add(n(usage.cache_write).saturating_mul(p.cache_write))
            .saturating_add(n(usage.cache_read).saturating_mul(p.cache_read))
    }

    /// The cost range of a request with about `input_tokens` of prompt:
    /// from a one-token reply to the longest reply it allows.
    pub fn estimate(&self, input_tokens: u64, max_output_tokens: u64) -> (i64, i64) {
        let usage = |output| TokenUsage { input: input_tokens, output, ..TokenUsage::default() };
        (self.cost(&usage(1)), self.cost(&usage(max_output_tokens)))
    }
}

/// A request built and frozen: the exact bytes that will be sent and their
/// digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedRequest {
    pub model: String,
    /// The request body exactly as it will be sent (pretty-printed JSON, so
    /// the consent screen can show it as is).
    pub body: String,
    /// BLAKE3 of `body`, hex.
    pub hash: String,
    /// OMNIA's own estimate of the prompt's size. The exact count would
    /// need the text to be sent to Anthropic first, which consent forbids.
    pub estimated_input_tokens: u64,
    /// The `max_tokens` the body asks for.
    pub max_output_tokens: u64,
    /// The system prompt the body carries: the reply length's instruction.
    pub system: Option<String>,
}

/// BLAKE3 of a request body, hex. Approvals are bound to it.
pub fn payload_hash(body: &[u8]) -> String {
    blake3::hash(body).to_hex().to_string()
}

/// Builds the request for `model` with these turns, at the default reply
/// length. See [`prepare_with`].
pub fn prepare(model: &str, turns: &[ChatTurn]) -> PreparedRequest {
    prepare_with(model, ReplyLength::default(), turns)
}

/// Builds the request for `model` with these turns and the reply length's
/// instruction and limit. Deterministic: the same inputs always give the
/// same bytes, so the same request re-built after approval has the same
/// digest.
pub fn prepare_with(model: &str, length: ReplyLength, turns: &[ChatTurn]) -> PreparedRequest {
    #[derive(Serialize)]
    struct Thinking {
        r#type: &'static str,
        display: &'static str,
    }
    #[derive(Serialize)]
    struct Body<'a> {
        model: &'a str,
        max_tokens: u64,
        stream: bool,
        thinking: Thinking,
        #[serde(skip_serializing_if = "Option::is_none")]
        system: Option<&'a str>,
        messages: &'a [ChatTurn],
    }
    let instruction = length.instruction();
    let body = Body {
        model,
        max_tokens: length.cloud_max_tokens(),
        stream: true,
        // Adaptive thinking is the only mode current models accept; the
        // summary fills the same "Reasoning" panel local models use.
        thinking: Thinking { r#type: "adaptive", display: "summarized" },
        system: instruction,
        messages: turns,
    };
    let body = serde_json::to_string_pretty(&body).expect("serializable");
    let instruction_tokens = instruction.map_or(0, |i| (i.len() as u64).div_ceil(2));
    PreparedRequest {
        model: model.to_owned(),
        hash: payload_hash(body.as_bytes()),
        estimated_input_tokens: estimate_tokens(turns) + instruction_tokens,
        max_output_tokens: length.cloud_max_tokens(),
        system: instruction.map(Into::into),
        body,
    }
}

/// A deliberately generous estimate of the prompt's tokens: two bytes of
/// UTF-8 per token plus a little per message. Real English text is closer to
/// three or four bytes per token, so the cap check errs on the safe side.
pub fn estimate_tokens(turns: &[ChatTurn]) -> u64 {
    turns.iter().map(|t| (t.content.len() as u64).div_ceil(2) + 8).sum::<u64>() + 16
}

/// A handle to the Anthropic API. Cheap to clone.
#[derive(Clone)]
pub struct Anthropic {
    egress: Egress,
    base: Url,
    response_timeout: Duration,
    idle_timeout: Duration,
}

impl Anthropic {
    /// The real API at [`API_BASE`].
    pub fn new(egress: Egress) -> Self {
        Self::with_base(egress, Url::parse(API_BASE).expect("valid base"))
    }

    /// Another base address, for tests against a local fake server. Egress
    /// still refuses anything but this PC and the real API.
    pub fn with_base(egress: Egress, mut base: Url) -> Self {
        if !base.path().ends_with('/') {
            base.set_path(&format!("{}/", base.path()));
        }
        Self { egress, base, response_timeout: DEFAULT_RESPONSE_TIMEOUT, idle_timeout: DEFAULT_IDLE_TIMEOUT }
    }

    pub fn with_timeouts(mut self, response: Duration, idle: Duration) -> Self {
        self.response_timeout = response;
        self.idle_timeout = idle;
        self
    }

    pub fn base_url(&self) -> &Url {
        &self.base
    }

    fn endpoint(&self, path: &str) -> Url {
        self.base.join(path).expect("API paths are valid relative URLs")
    }

    /// True if anything answers at the API's address: tells whether this PC
    /// is online. Sends no key and no content.
    pub async fn reachable(&self) -> bool {
        self.egress.reachable(&self.base).await
    }

    /// Checks that `key` is accepted, by listing one model. Sends the key
    /// and nothing else.
    pub async fn check_key(&self, key: &str) -> Result<(), AiError> {
        let mut url = self.endpoint("v1/models");
        url.set_query(Some("limit=1"));
        let request = self.headers(self.egress.get(&url)?, key);
        let response = send(request, QUICK_TIMEOUT).await?;
        if response.status().is_success() {
            return Ok(());
        }
        Err(status_error(response).await)
    }

    /// Sends `request` and streams the reply. Refuses, before connecting,
    /// a body whose digest is not `approved_hash`.
    pub async fn chat(
        &self,
        key: &str,
        request: &PreparedRequest,
        approved_hash: &str,
    ) -> Result<CloudStream, AiError> {
        if payload_hash(request.body.as_bytes()) != approved_hash {
            return Err(AiError::PayloadMismatch);
        }
        if model(&request.model).is_none() {
            return Err(AiError::UnknownModel { model: request.model.clone() });
        }
        let http = self
            .headers(self.egress.post(&self.endpoint("v1/messages"))?, key)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(request.body.clone().into_bytes());
        let response = send(http, self.response_timeout).await?;
        if !response.status().is_success() {
            return Err(status_error(response).await);
        }
        Ok(CloudStream {
            response,
            buffer: Vec::new(),
            pending: VecDeque::new(),
            usage: TokenUsage::default(),
            stop_reason: None,
            idle_timeout: self.idle_timeout,
            finished: false,
        })
    }

    fn headers(&self, request: reqwest::RequestBuilder, key: &str) -> reqwest::RequestBuilder {
        request.header("x-api-key", key).header("anthropic-version", API_VERSION)
    }
}

async fn send(request: reqwest::RequestBuilder, wait: Duration) -> Result<reqwest::Response, AiError> {
    match tokio::time::timeout(wait, request.send()).await {
        Err(_) => Err(AiError::CloudStalled { seconds: wait.as_secs() }),
        Ok(Err(e)) if e.is_connect() => Err(AiError::CloudUnreachable),
        Ok(Err(e)) if e.is_timeout() => Err(AiError::CloudStalled { seconds: wait.as_secs() }),
        Ok(Err(e)) => {
            // reqwest's message names the URL, never the headers or body.
            tracing::warn!(error = %e, "request to Anthropic failed");
            Err(AiError::CloudUnreachable)
        }
        Ok(Ok(response)) => Ok(response),
    }
}

/// Anthropic's error body: `{"type":"error","error":{"type":..,"message":..}}`.
#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}
#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    message: String,
}

async fn status_error(mut response: reqwest::Response) -> AiError {
    let status = response.status();
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    let mut body = Vec::new();
    while body.len() < MAX_ERROR_BODY {
        match tokio::time::timeout(QUICK_TIMEOUT, response.chunk()).await {
            Ok(Ok(Some(chunk))) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    let detail = serde_json::from_slice::<ErrorBody>(&body).ok().map(|b| b.error);
    if status.is_redirection() {
        return AiError::CloudError {
            message: format!("the API redirected the request (HTTP {status}), which OMNIA never follows"),
        };
    }
    classify(
        status.as_u16(),
        detail.as_ref().map(|d| d.kind.as_str()),
        detail.as_ref().map(|d| d.message.as_str()),
        retry_after,
    )
}

fn classify(status: u16, kind: Option<&str>, message: Option<&str>, retry_after: Option<u64>) -> AiError {
    let message = message.filter(|m| !m.is_empty()).map(|m| m.chars().take(300).collect::<String>());
    match (status, kind) {
        (401, _) | (_, Some("authentication_error")) => AiError::CloudAuth,
        (403, _) | (_, Some("permission_error")) => {
            AiError::CloudForbidden { message: message.unwrap_or_else(|| "permission denied".into()) }
        }
        (429, _) | (_, Some("rate_limit_error")) => AiError::CloudRateLimited { retry_after_seconds: retry_after },
        (529, _) | (_, Some("overloaded_error")) => AiError::CloudOverloaded,
        (400..=499, _) => AiError::CloudRejected { message: message.unwrap_or_else(|| format!("HTTP {status}")) },
        _ => AiError::CloudError { message: message.unwrap_or_else(|| format!("HTTP {status}")) },
    }
}

/// A reply arriving as server-sent events.
pub struct CloudStream {
    response: reqwest::Response,
    buffer: Vec<u8>,
    pending: VecDeque<ChatChunk>,
    usage: TokenUsage,
    stop_reason: Option<String>,
    idle_timeout: Duration,
    finished: bool,
}

impl CloudStream {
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
                .map_err(|_| AiError::CloudStalled { seconds: self.idle_timeout.as_secs() })?;
            match read {
                Ok(Some(bytes)) => {
                    self.buffer.extend_from_slice(&bytes);
                    self.parse_complete_events()?;
                }
                Ok(None) | Err(_) => {
                    // The stream ended without `message_stop`: cut off.
                    return Err(AiError::CloudInterrupted);
                }
            }
        }
    }

    /// Tokens the provider has reported so far. After a finished reply this
    /// is the final count; after a cut-off reply the output count may lag.
    pub fn usage_so_far(&self) -> TokenUsage {
        self.usage
    }

    fn parse_complete_events(&mut self) -> Result<(), AiError> {
        // Events end with a blank line; tolerate CRLF.
        loop {
            let text = &self.buffer;
            let end = text
                .windows(2)
                .position(|w| w == b"\n\n")
                .map(|p| (p, 2))
                .into_iter()
                .chain(text.windows(4).position(|w| w == b"\r\n\r\n").map(|p| (p, 4)))
                .min_by_key(|(p, _)| *p);
            let Some((pos, len)) = end else { return Ok(()) };
            let event: Vec<u8> = self.buffer.drain(..pos + len).collect();
            self.parse_event(&event)?;
        }
    }

    fn parse_event(&mut self, event: &[u8]) -> Result<(), AiError> {
        let text = String::from_utf8_lossy(event);
        let data: String = text
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(|d| d.strip_prefix(' ').unwrap_or(d))
            .collect::<Vec<_>>()
            .join("\n");
        if data.trim().is_empty() {
            return Ok(());
        }
        let value: Value = serde_json::from_str(&data)
            .map_err(|e| AiError::CloudError { message: format!("an event was not valid JSON: {e}") })?;
        match value["type"].as_str().unwrap_or_default() {
            "message_start" => self.read_usage(&value["message"]["usage"]),
            "content_block_start" => {
                let block = &value["content_block"];
                match block["type"].as_str() {
                    Some("thinking") => self.push_thinking(block["thinking"].as_str()),
                    Some("text") => self.push_content(block["text"].as_str()),
                    _ => {}
                }
            }
            "content_block_delta" => {
                let delta = &value["delta"];
                match delta["type"].as_str() {
                    Some("thinking_delta") => self.push_thinking(delta["thinking"].as_str()),
                    Some("text_delta") => self.push_content(delta["text"].as_str()),
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(reason) = value["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(reason.to_owned());
                }
                self.read_usage(&value["usage"]);
            }
            "message_stop" => {
                if self.stop_reason.as_deref() == Some("refusal") {
                    return Err(AiError::CloudRefused);
                }
                self.pending.push_back(ChatChunk::Done(ReplyStats {
                    done_reason: self.stop_reason.clone(),
                    eval_count: Some(self.usage.output),
                    eval_duration_ms: None,
                    usage: Some(self.usage),
                }));
            }
            "error" => {
                let error = &value["error"];
                return Err(classify(0, error["type"].as_str(), error["message"].as_str(), None));
            }
            // `ping` and anything newer.
            _ => {}
        }
        Ok(())
    }

    /// Usage objects are cumulative; later events only carry what changed.
    fn read_usage(&mut self, usage: &Value) {
        let get = |key: &str| usage[key].as_u64();
        if let Some(v) = get("input_tokens") {
            self.usage.input = v;
        }
        if let Some(v) = get("output_tokens") {
            self.usage.output = v;
        }
        if let Some(v) = get("cache_read_input_tokens") {
            self.usage.cache_read = v;
        }
        if let Some(v) = get("cache_creation_input_tokens") {
            self.usage.cache_write = v;
        }
    }

    fn push_thinking(&mut self, text: Option<&str>) {
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            self.pending.push_back(ChatChunk::Thinking(t.to_owned()));
        }
    }

    fn push_content(&mut self, text: Option<&str>) {
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            self.pending.push_back(ChatChunk::Content(t.to_owned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Role;

    fn turns() -> Vec<ChatTurn> {
        vec![
            ChatTurn { role: Role::User, content: "Hello".into() },
            ChatTurn { role: Role::Assistant, content: "Hi there".into() },
            ChatTurn { role: Role::User, content: "Explain \"lifetimes\" in Rust ✓".into() },
        ]
    }

    #[test]
    fn the_same_inputs_give_the_same_bytes_and_digest() {
        let a = prepare("claude-opus-5-5", &turns());
        let b = prepare("claude-opus-5-5", &turns());
        assert_eq!(a, b);
        assert_eq!(a.hash, payload_hash(a.body.as_bytes()));
        let body: Value = serde_json::from_str(&a.body).unwrap();
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["max_tokens"], MAX_OUTPUT_TOKENS);
        assert_eq!(body["stream"], true);
        assert_eq!(body["thinking"], serde_json::json!({ "type": "adaptive", "display": "summarized" }));
        assert_eq!(body["messages"][2]["content"], "Explain \"lifetimes\" in Rust ✓");
        assert!(body.get("temperature").is_none() && body.get("system").is_none());
    }

    #[test]
    fn the_reply_length_sets_the_instruction_and_the_limit() {
        let normal = prepare_with("claude-opus-5-5", ReplyLength::Normal, &turns());
        assert_eq!(normal, prepare("claude-opus-5-5", &turns()), "normal is the default request");
        assert_eq!(normal.max_output_tokens, MAX_OUTPUT_TOKENS);

        let short = prepare_with("claude-opus-5-5", ReplyLength::Short, &turns());
        let body: Value = serde_json::from_str(&short.body).unwrap();
        assert_eq!(body["max_tokens"], ReplyLength::Short.cloud_max_tokens());
        assert_eq!(body["system"], ReplyLength::Short.instruction().unwrap());
        assert_eq!(short.max_output_tokens, ReplyLength::Short.cloud_max_tokens());
        assert!(short.estimated_input_tokens > normal.estimated_input_tokens, "the instruction counts");
        assert_ne!(short.hash, normal.hash);

        let long = prepare_with("claude-opus-5-5", ReplyLength::Long, &turns());
        assert_eq!(long.max_output_tokens, 32_000);
    }

    #[test]
    fn the_digest_changes_when_anything_changes() {
        let base = prepare("claude-opus-5-5", &turns()).hash;
        let mut edited = turns();
        edited[0].content.push('!');
        assert_ne!(prepare("claude-opus-5-5", &edited).hash, base, "a message changed");
        assert_ne!(prepare("claude-opus-5-5", &turns()[1..]).hash, base, "a message dropped");
        assert_ne!(prepare("claude-sonnet-5-5", &turns()).hash, base, "another model");
    }

    #[test]
    fn costs_follow_the_price_table() {
        let opus = model("claude-opus-5-5").unwrap();
        // 1M input at $4 plus 100k output at $20/M = $4 + $2.
        let usage = TokenUsage { input: 1_000_000, output: 100_000, ..TokenUsage::default() };
        assert_eq!(opus.cost(&usage), 6_000_000_000);
        // Cache reads at $0.20/M.
        assert_eq!(opus.cost(&TokenUsage { cache_read: 1_000_000, ..TokenUsage::default() }), 200_000_000);

        let haiku = model("claude-haiku-5-5").unwrap();
        let short = TokenUsage { input: 100_000, output: 1_000, ..TokenUsage::default() };
        assert_eq!(haiku.cost(&short), 100_000 * 100 + 1_000 * 500, "at the threshold: short-prompt prices");
        let long = TokenUsage { input: 100_001, output: 1_000, ..TokenUsage::default() };
        assert_eq!(haiku.cost(&long), 100_001 * 500 + 1_000 * 2_500, "over it: long-prompt prices");

        let (low, high) = opus.estimate(1_000, MAX_OUTPUT_TOKENS);
        assert_eq!(low, 1_000 * 4_000 + 20_000);
        assert_eq!(high, 1_000 * 4_000 + MAX_OUTPUT_TOKENS as i64 * 20_000);
        assert_eq!(opus.estimate(1_000, 8_000).1, 1_000 * 4_000 + 8_000 * 20_000, "a shorter limit costs less");
        assert!(model("gpt-4").is_none());
    }

    #[test]
    fn the_token_estimate_errs_high() {
        // "Hello" is one or two real tokens.
        let one = [ChatTurn { role: Role::User, content: "Hello".into() }];
        assert!(estimate_tokens(&one) >= 2);
        // 4,000 bytes of English is roughly 1,000 real tokens.
        let long = [ChatTurn { role: Role::User, content: "word ".repeat(800) }];
        assert!(estimate_tokens(&long) >= 2_000);
    }

    #[test]
    fn errors_are_classified_by_status_and_type() {
        assert_eq!(classify(401, None, None, None), AiError::CloudAuth);
        assert_eq!(
            classify(429, Some("rate_limit_error"), None, Some(30)),
            AiError::CloudRateLimited { retry_after_seconds: Some(30) }
        );
        assert_eq!(classify(529, None, None, None), AiError::CloudOverloaded);
        assert_eq!(classify(0, Some("overloaded_error"), Some("Overloaded"), None), AiError::CloudOverloaded);
        assert_eq!(
            classify(400, Some("invalid_request_error"), Some("Your credit balance is too low"), None),
            AiError::CloudRejected { message: "Your credit balance is too low".into() }
        );
        assert_eq!(
            classify(500, Some("api_error"), Some(""), None),
            AiError::CloudError { message: "HTTP 500".into() }
        );
    }
}
