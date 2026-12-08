//! A fake Ollama server for tests (feature `test-support`).
//!
//! It speaks just enough HTTP/1.1 for the client: `/api/version`,
//! `/api/tags` and a streamed `/api/chat` whose behaviour each test scripts.
//! Streaming uses chunked encoding, so a dropped connection is
//! distinguishable from a finished body, as it is with the real server.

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
    let Some((method, path, body)) = read_request(&mut socket).await else { return };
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

async fn read_request(socket: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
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
    let mut body = data[header_end..].to_vec();
    while body.len() < length {
        let n = socket.read(&mut buf).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    Some((method, path, body))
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
