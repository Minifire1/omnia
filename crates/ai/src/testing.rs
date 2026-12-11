//! Fake Ollama and Anthropic servers for tests (feature `test-support`).
//!
//! They speak just enough HTTP/1.1 for the clients. [`MockOllama`] serves
//! `/api/version`, `/api/tags` and a streamed `/api/chat`; [`MockAnthropic`]
//! serves `/v1/models` and a streamed `/v1/messages`, and records every
//! request byte for byte, like a recording proxy. Each test scripts the
//! replies. Streaming uses chunked encoding, so a dropped connection is
//! distinguishable from a finished body, as it is with the real servers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use omnia_kernel::Url;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// What the next `/api/chat` request gets.
#[derive(Debug, Clone)]
pub enum ChatScript {
    /// A normal streamed reply.
    Reply { thinking: Vec<String>, content: Vec<String>, chunk_delay: Duration },
    /// 404 with Ollama's "model not found" error.
    ModelMissing,
    /// A non-streamed HTTP 500 with this error.
    ServerError(String),
    /// These content chunks, then an `{"error": ...}` line.
    ErrorAfter(Vec<String>, String),
    /// These content chunks, then the connection is cut.
    DropAfter(Vec<String>),
    /// These content chunks, then silence with the connection held open.
    StallAfter(Vec<String>),
    /// A 302 to another host.
    Redirect(String),
    /// These content chunks, then `done_reason: length`: the reply reached
    /// its token limit.
    CutOff(Vec<String>),
}

impl ChatScript {
    pub fn reply(content: &[&str]) -> Self {
        Self::Reply {
            thinking: Vec::new(),
            content: content.iter().map(|s| (*s).to_owned()).collect(),
            chunk_delay: Duration::ZERO,
        }
    }
}

#[derive(Default)]
struct State {
    models: Vec<String>,
    scripts: VecDeque<ChatScript>,
    chat_requests: Vec<Value>,
    /// Chat replies whose client hung up before the reply was complete.
    abandoned_replies: usize,
}

pub struct MockOllama {
    url: Url,
    state: Arc<Mutex<State>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for MockOllama {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockOllama {
    /// Starts on a free port on 127.0.0.1, with one model installed.
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock Ollama");
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let state = Arc::new(Mutex::new(State { models: vec!["qwen3:8b".into()], ..State::default() }));
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, shared.clone()));
            }
        });
        Self { url, state, task }
    }

    pub fn url(&self) -> Url {
        self.url.clone()
    }

    pub fn set_models(&self, names: &[&str]) {
        self.lock().models = names.iter().map(|s| (*s).to_owned()).collect();
    }

    /// Queues the behaviour of the next chat request. Without a script, chat
    /// answers "Hello from the mock."
    pub fn script(&self, script: ChatScript) {
        self.lock().scripts.push_back(script);
    }

    /// The JSON bodies of every chat request received so far.
    pub fn chat_requests(&self) -> Vec<Value> {
        self.lock().chat_requests.clone()
    }

    pub fn abandoned_replies(&self) -> usize {
        self.lock().abandoned_replies
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

async fn serve(mut socket: TcpStream, state: Arc<Mutex<State>>) {
    let Some(Request { method, path, body, .. }) = read_request(&mut socket).await else { return };
    let _ = match (method.as_str(), path.as_str()) {
        ("GET", "/api/version") => respond_json(&mut socket, 200, &json!({ "version": "0.0.0-mock" })).await,
        ("GET", "/api/tags") => {
            let models: Vec<Value> = state
                .lock()
                .unwrap()
                .models
                .iter()
                .map(|name| {
                    json!({
                        "name": name, "model": name, "size": 5_200_000_000u64,
                        "details": { "parameter_size": "8.2B", "quantization_level": "Q4_K_M" }
                    })
                })
                .collect();
            respond_json(&mut socket, 200, &json!({ "models": models })).await
        }
        ("POST", "/api/chat") => {
            let request: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let model = request["model"].as_str().unwrap_or_default().to_owned();
            let script = {
                let mut s = state.lock().unwrap();
                s.chat_requests.push(request);
                s.scripts.pop_front().unwrap_or_else(|| ChatScript::reply(&["Hello ", "from the mock."]))
            };
            if stream_chat(&mut socket, &model, script).await.is_err() {
                state.lock().unwrap().abandoned_replies += 1;
            }
            Ok(())
        }
        _ => respond_json(&mut socket, 404, &json!({ "error": "404 page not found" })).await,
    };
}

async fn stream_chat(socket: &mut TcpStream, model: &str, script: ChatScript) -> std::io::Result<()> {
    let line = |message: Value| json!({ "model": model, "message": message, "done": false }).to_string() + "\n";
    match script {
        ChatScript::ModelMissing => {
            respond_json(socket, 404, &json!({ "error": format!("model '{model}' not found") })).await
        }
        ChatScript::ServerError(message) => respond_json(socket, 500, &json!({ "error": message })).await,
        ChatScript::Redirect(to) => {
            let head =
                format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            socket.write_all(head.as_bytes()).await
        }
        ChatScript::Reply { thinking, content, chunk_delay } => {
            start_stream(socket).await?;
            for t in thinking {
                write_chunk(socket, &line(json!({ "role": "assistant", "content": "", "thinking": t }))).await?;
                tokio::time::sleep(chunk_delay).await;
            }
            for c in &content {
                write_chunk(socket, &line(json!({ "role": "assistant", "content": c }))).await?;
                tokio::time::sleep(chunk_delay).await;
            }
            let done = json!({
                "model": model, "message": { "role": "assistant", "content": "" }, "done": true,
                "done_reason": "stop", "eval_count": content.len() * 3, "eval_duration": 250_000_000u64
            });
            write_chunk(socket, &(done.to_string() + "\n")).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        ChatScript::CutOff(content) => {
            start_stream(socket).await?;
            for c in &content {
                write_chunk(socket, &line(json!({ "role": "assistant", "content": c }))).await?;
            }
            let done = json!({
                "model": model, "message": { "role": "assistant", "content": "" }, "done": true,
                "done_reason": "length", "eval_count": content.len() * 3, "eval_duration": 250_000_000u64
            });
            write_chunk(socket, &(done.to_string() + "\n")).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        ChatScript::ErrorAfter(content, message) => {
            start_stream(socket).await?;
            for c in &content {
                write_chunk(socket, &line(json!({ "role": "assistant", "content": c }))).await?;
            }
            write_chunk(socket, &(json!({ "error": message }).to_string() + "\n")).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        ChatScript::DropAfter(content) => {
            start_stream(socket).await?;
            for c in &content {
                write_chunk(socket, &line(json!({ "role": "assistant", "content": c }))).await?;
            }
            socket.shutdown().await
        }
        ChatScript::StallAfter(content) => {
            start_stream(socket).await?;
            for c in &content {
                write_chunk(socket, &line(json!({ "role": "assistant", "content": c }))).await?;
            }
            // Hold the connection until the client gives up.
            let mut buf = [0u8; 1];
            let _ = socket.read(&mut buf).await;
            Err(std::io::ErrorKind::ConnectionAborted.into())
        }
    }
}

struct Request {
    method: String,
    path: String,
    /// Lower-cased names.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

async fn read_request(socket: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    let header_end = loop {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
        if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&data[..header_end]).to_string();
    let mut parts = head.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let length: usize = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
        .unwrap_or(0);
    let headers = head
        .lines()
        .skip(1)
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let mut body = data[header_end..].to_vec();
    while body.len() < length {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    Some(Request { method, path, headers, body })
}

async fn respond_json(socket: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    socket.write_all(head.as_bytes()).await?;
    socket.write_all(body.as_bytes()).await
}

async fn start_stream(socket: &mut TcpStream) -> std::io::Result<()> {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        )
        .await
}

async fn write_chunk(socket: &mut TcpStream, data: &str) -> std::io::Result<()> {
    socket.write_all(format!("{:x}\r\n{data}\r\n", data.len()).as_bytes()).await?;
    socket.flush().await
}

// ---- Anthropic ---------------------------------------------------------------

/// What the next `/v1/messages` request gets.
#[derive(Debug, Clone)]
pub enum CloudScript {
    /// A normal streamed reply with this usage.
    Reply { thinking: Vec<String>, content: Vec<String>, input_tokens: u64, output_tokens: u64, chunk_delay: Duration },
    /// A non-streamed error: HTTP status, Anthropic error type and message.
    Status { status: u16, kind: String, message: String, retry_after: Option<u64> },
    /// These content pieces, then the connection is cut.
    DropAfter(Vec<String>),
    /// These content pieces, then `stop_reason: refusal`.
    Refusal(Vec<String>),
    /// These content pieces, then an `error` event of this type.
    ErrorEvent(Vec<String>, String),
    /// These content pieces, then silence with the connection held open.
    StallAfter(Vec<String>),
    /// These content pieces, then `stop_reason: max_tokens`.
    MaxTokens(Vec<String>),
}

impl CloudScript {
    pub fn reply(content: &[&str]) -> Self {
        Self::Reply {
            thinking: Vec::new(),
            content: content.iter().map(|s| (*s).to_owned()).collect(),
            input_tokens: 1_200,
            output_tokens: 300,
            chunk_delay: Duration::ZERO,
        }
    }
    pub fn status(status: u16, kind: &str, message: &str) -> Self {
        Self::Status { status, kind: kind.into(), message: message.into(), retry_after: None }
    }
}

/// One request as it reached the fake API.
#[derive(Debug, Clone)]
pub struct RecordedRequest {
    pub method: String,
    pub path: String,
    /// Lower-cased names.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RecordedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct CloudState {
    valid_key: String,
    scripts: VecDeque<CloudScript>,
    requests: Vec<RecordedRequest>,
    abandoned_replies: usize,
}

pub struct MockAnthropic {
    url: Url,
    state: Arc<Mutex<CloudState>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for MockAnthropic {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockAnthropic {
    /// The key the fake accepts unless changed with [`Self::set_valid_key`].
    pub const KEY: &'static str = "sk-ant-test-0123456789abcdef";

    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock Anthropic");
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let state = Arc::new(Mutex::new(CloudState { valid_key: Self::KEY.into(), ..CloudState::default() }));
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve_cloud(socket, shared.clone()));
            }
        });
        Self { url, state, task }
    }

    pub fn url(&self) -> Url {
        self.url.clone()
    }

    pub fn set_valid_key(&self, key: &str) {
        self.lock().valid_key = key.into();
    }

    /// Queues the behaviour of the next `/v1/messages` request. Without a
    /// script it answers "Hello from Claude."
    pub fn script(&self, script: CloudScript) {
        self.lock().scripts.push_back(script);
    }

    /// Every request received, in order, byte for byte.
    pub fn requests(&self) -> Vec<RecordedRequest> {
        self.lock().requests.clone()
    }

    /// Only the `/v1/messages` requests: the ones that carry content.
    pub fn message_requests(&self) -> Vec<RecordedRequest> {
        self.requests().into_iter().filter(|r| r.path == "/v1/messages").collect()
    }

    pub fn abandoned_replies(&self) -> usize {
        self.lock().abandoned_replies
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CloudState> {
        self.state.lock().unwrap()
    }
}

async fn serve_cloud(mut socket: TcpStream, state: Arc<Mutex<CloudState>>) {
    let Some(request) = read_request(&mut socket).await else { return };
    let recorded = RecordedRequest {
        method: request.method.clone(),
        path: request.path.clone(),
        headers: request.headers.clone(),
        body: request.body.clone(),
    };
    let key_ok = {
        let mut s = state.lock().unwrap();
        s.requests.push(recorded.clone());
        recorded.header("x-api-key") == Some(s.valid_key.as_str())
    };
    let error = |kind: &str, message: &str| json!({ "type": "error", "error": { "type": kind, "message": message } });
    let _ = match (request.method.as_str(), request.path.as_str()) {
        ("HEAD", _) => respond_json(&mut socket, 404, &json!({})).await,
        ("GET", "/v1/models?limit=1") if key_ok => {
            respond_json(&mut socket, 200, &json!({ "data": [{ "id": "claude-opus-5-5", "type": "model" }] })).await
        }
        ("POST", "/v1/messages") if key_ok => {
            let script = state
                .lock()
                .unwrap()
                .scripts
                .pop_front()
                .unwrap_or_else(|| CloudScript::reply(&["Hello ", "from Claude."]));
            if stream_cloud(&mut socket, script).await.is_err() {
                state.lock().unwrap().abandoned_replies += 1;
            }
            Ok(())
        }
        ("GET", "/v1/models?limit=1") | ("POST", "/v1/messages") => {
            respond_json(&mut socket, 401, &error("authentication_error", "invalid x-api-key")).await
        }
        _ => respond_json(&mut socket, 404, &error("not_found_error", "Not found")).await,
    };
}

async fn stream_cloud(socket: &mut TcpStream, script: CloudScript) -> std::io::Result<()> {
    let event = |name: &str, data: Value| format!("event: {name}\ndata: {data}\n\n");
    let start = |input: u64| {
        event(
            "message_start",
            json!({ "type": "message_start", "message": {
                "id": "msg_mock", "type": "message", "role": "assistant", "content": [], "model": "claude-mock",
                "stop_reason": null, "usage": { "input_tokens": input, "output_tokens": 1,
                "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0 } } }),
        )
    };
    let text_block = |content: &[String]| {
        let mut out = event(
            "content_block_start",
            json!({ "type": "content_block_start", "index": 1, "content_block": { "type": "text", "text": "" } }),
        );
        for c in content {
            out += &event(
                "content_block_delta",
                json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": c } }),
            );
        }
        out
    };
    let finish = |reason: &str, output: u64| {
        event("content_block_stop", json!({ "type": "content_block_stop", "index": 1 }))
            + &event(
                "message_delta",
                json!({ "type": "message_delta", "delta": { "stop_reason": reason }, "usage": { "output_tokens": output } }),
            )
            + &event("message_stop", json!({ "type": "message_stop" }))
    };
    match script {
        CloudScript::Status { status, kind, message, retry_after } => {
            let body = json!({ "type": "error", "error": { "type": kind, "message": message } }).to_string();
            let retry = retry_after.map(|s| format!("retry-after: {s}\r\n")).unwrap_or_default();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{retry}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await?;
            socket.write_all(body.as_bytes()).await
        }
        CloudScript::Reply { thinking, content, input_tokens, output_tokens, chunk_delay } => {
            start_sse(socket).await?;
            write_chunk(socket, &start(input_tokens)).await?;
            write_chunk(socket, &event("ping", json!({ "type": "ping" }))).await?;
            if !thinking.is_empty() {
                write_chunk(
                    socket,
                    &event(
                        "content_block_start",
                        json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "thinking", "thinking": "" } }),
                    ),
                )
                .await?;
                for t in &thinking {
                    let delta = json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "thinking_delta", "thinking": t } });
                    write_chunk(socket, &event("content_block_delta", delta)).await?;
                    tokio::time::sleep(chunk_delay).await;
                }
                write_chunk(socket, &event("content_block_stop", json!({ "type": "content_block_stop", "index": 0 })))
                    .await?;
            }
            write_chunk(socket, &text_block(&[])).await?;
            for c in &content {
                let delta =
                    json!({ "type": "content_block_delta", "index": 1, "delta": { "type": "text_delta", "text": c } });
                write_chunk(socket, &event("content_block_delta", delta)).await?;
                tokio::time::sleep(chunk_delay).await;
            }
            write_chunk(socket, &finish("end_turn", output_tokens)).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        CloudScript::MaxTokens(content) => {
            start_sse(socket).await?;
            write_chunk(socket, &(start(500) + &text_block(&content) + &finish("max_tokens", 200))).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        CloudScript::Refusal(content) => {
            start_sse(socket).await?;
            write_chunk(socket, &(start(500) + &text_block(&content) + &finish("refusal", 20))).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        CloudScript::ErrorEvent(content, kind) => {
            start_sse(socket).await?;
            let error = event("error", json!({ "type": "error", "error": { "type": kind, "message": "Overloaded" } }));
            write_chunk(socket, &(start(500) + &text_block(&content) + &error)).await?;
            socket.write_all(b"0\r\n\r\n").await
        }
        CloudScript::DropAfter(content) => {
            start_sse(socket).await?;
            write_chunk(socket, &(start(500) + &text_block(&content))).await?;
            socket.shutdown().await
        }
        CloudScript::StallAfter(content) => {
            start_sse(socket).await?;
            write_chunk(socket, &(start(500) + &text_block(&content))).await?;
            let mut buf = [0u8; 1];
            let _ = socket.read(&mut buf).await;
            Err(std::io::ErrorKind::ConnectionAborted.into())
        }
    }
}

async fn start_sse(socket: &mut TcpStream) -> std::io::Result<()> {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        )
        .await
}
