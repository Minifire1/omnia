//! The Ollama client against the fake server in `omnia_ai::testing`.
//! These tests do not need Ollama installed; the real server is checked by
//! hand (see docs/verification/m1.md).

use std::time::Duration;

use omnia_ai::testing::{ChatScript, MockOllama};
use omnia_ai::{AiError, ChatChunk, ChatTurn, Ollama, Role};
use omnia_kernel::{Egress, Url};

fn client(mock: &MockOllama) -> Ollama {
    Ollama::new(Egress::new(), mock.url())
}

fn hello() -> Vec<ChatTurn> {
    vec![ChatTurn { role: Role::User, content: "Hi".into() }]
}

async fn collect(ollama: &Ollama, model: &str) -> Result<Vec<ChatChunk>, AiError> {
    let mut stream = ollama.chat(model, &hello()).await?;
    let mut chunks = Vec::new();
    while let Some(chunk) = stream.next().await? {
        chunks.push(chunk);
    }
    Ok(chunks)
}

#[tokio::test]
async fn reports_version_and_installed_models() {
    let mock = MockOllama::start().await;
    mock.set_models(&["qwen3:8b", "llama3.2:3b"]);
    let ollama = client(&mock);

    assert_eq!(ollama.version().await.unwrap(), "0.0.0-mock");
    let models = ollama.models().await.unwrap();
    let names: Vec<_> = models.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["llama3.2:3b", "qwen3:8b"], "sorted by name");
    assert_eq!(models[0].parameter_size.as_deref(), Some("8.2B"));
}

#[tokio::test]
async fn streams_thinking_then_content_then_stats() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::Reply {
        thinking: vec!["Let me think.".into()],
        content: vec!["Hello".into(), ", world".into()],
        chunk_delay: Duration::ZERO,
    });
    let chunks = collect(&client(&mock), "qwen3:8b").await.unwrap();
    assert_eq!(chunks[0], ChatChunk::Thinking("Let me think.".into()));
    assert_eq!(chunks[1], ChatChunk::Content("Hello".into()));
    assert_eq!(chunks[2], ChatChunk::Content(", world".into()));
    let ChatChunk::Done(stats) = &chunks[3] else { panic!("expected Done, got {:?}", chunks[3]) };
    assert_eq!(stats.done_reason.as_deref(), Some("stop"));
    assert_eq!(stats.eval_duration_ms, Some(250));

    let sent = &mock.chat_requests()[0];
    assert_eq!(sent["model"], "qwen3:8b");
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["messages"][0]["role"], "user");
    assert_eq!(sent["messages"][0]["content"], "Hi");
}

#[tokio::test]
async fn nothing_listening_is_explained_as_ollama_not_running() {
    // Bind and release a port so nothing listens on it.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let ollama = Ollama::new(Egress::new(), Url::parse(&format!("http://127.0.0.1:{port}")).unwrap());
    let err = ollama.version().await.unwrap_err();
    assert!(matches!(err, AiError::Unreachable { .. }), "{err:?}");
    assert!(err.to_string().contains("Ollama is not running"), "{err}");
    assert!(matches!(ollama.chat("qwen3:8b", &hello()).await, Err(AiError::Unreachable { .. })));
}

#[tokio::test]
async fn missing_model_names_the_pull_command() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::ModelMissing);
    let err = collect(&client(&mock), "mistral:7b").await.unwrap_err();
    assert_eq!(err, AiError::ModelNotFound { model: "mistral:7b".into() });
    assert!(err.to_string().contains("ollama pull command"), "{err}");
}

#[tokio::test]
async fn ollama_errors_are_passed_on_before_and_during_a_reply() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::ServerError("model requires more system memory (9.1 GiB) than is available".into()));
    let err = collect(&client(&mock), "qwen3:8b").await.unwrap_err();
    assert!(err.to_string().contains("more system memory"), "{err}");

    mock.script(ChatScript::ErrorAfter(vec!["Partial".into()], "llama runner process has terminated".into()));
    let mut stream = client(&mock).chat("qwen3:8b", &hello()).await.unwrap();
    assert_eq!(stream.next().await.unwrap(), Some(ChatChunk::Content("Partial".into())));
    let err = stream.next().await.unwrap_err();
    assert_eq!(err, AiError::Ollama { message: "llama runner process has terminated".into() });
}

#[tokio::test]
async fn a_cut_connection_is_reported_as_interrupted() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::DropAfter(vec!["Half a sen".into()]));
    let mut stream = client(&mock).chat("qwen3:8b", &hello()).await.unwrap();
    assert_eq!(stream.next().await.unwrap(), Some(ChatChunk::Content("Half a sen".into())));
    assert_eq!(stream.next().await.unwrap_err(), AiError::Interrupted);
}

#[tokio::test]
async fn a_silent_server_is_reported_as_stalled() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::StallAfter(vec!["Start".into()]));
    let ollama = client(&mock).with_timeouts(Duration::from_secs(5), Duration::from_millis(300));
    let mut stream = ollama.chat("qwen3:8b", &hello()).await.unwrap();
    assert_eq!(stream.next().await.unwrap(), Some(ChatChunk::Content("Start".into())));
    assert!(matches!(stream.next().await.unwrap_err(), AiError::Stalled { .. }));
}

#[tokio::test]
async fn redirects_are_never_followed() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::Redirect("http://example.com/api/chat".into()));
    let err = collect(&client(&mock), "qwen3:8b").await.unwrap_err();
    assert!(matches!(err, AiError::NotOllama { .. }), "{err:?}");
    assert!(err.to_string().contains("never follows"), "{err}");
}

#[tokio::test]
async fn a_remote_address_is_refused_without_a_request() {
    let ollama = Ollama::new(Egress::new(), Url::parse("http://192.0.2.10:11434").unwrap());
    assert!(matches!(ollama.version().await, Err(AiError::Egress(_))));
    assert!(matches!(ollama.chat("qwen3:8b", &hello()).await, Err(AiError::Egress(_))));
}

#[tokio::test]
async fn dropping_the_stream_hangs_up_on_ollama() {
    let mock = MockOllama::start().await;
    mock.script(ChatScript::Reply {
        thinking: vec![],
        content: (0..50).map(|i| format!("word{i} ")).collect(),
        chunk_delay: Duration::from_millis(20),
    });
    let mut stream = client(&mock).chat("qwen3:8b", &hello()).await.unwrap();
    stream.next().await.unwrap();
    drop(stream);
    for _ in 0..100 {
        if mock.abandoned_replies() == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the server never saw the client hang up");
}

/// v1.1.2: Ollama's own context setting (up to 128k tokens in its app) used
/// to decide how much memory every model was loaded with. On a 12 GB card
/// that pushed layers off the GPU and the first token took minutes, so
/// OMNIA now always says how much context a reply needs.
#[tokio::test]
async fn every_request_sets_a_context_sized_to_the_conversation() {
    let mock = MockOllama::start().await;
    let ollama = client(&mock);
    collect(&ollama, "gemma4:latest").await.unwrap();
    let short_chat = &mock.chat_requests()[0];
    assert_eq!(short_chat["options"]["num_ctx"], 16_384, "a new chat gets room for a full reply");
    assert!(short_chat["options"].get("num_predict").is_none(), "normal length still leaves the reply limit alone");

    let long = vec![ChatTurn { role: Role::User, content: "word ".repeat(40_000) }];
    let mut stream = ollama.chat("gemma4:latest", &long).await.unwrap();
    while stream.next().await.unwrap().is_some() {}
    assert_eq!(mock.chat_requests()[1]["options"]["num_ctx"], 32_768, "never more than 32k, whatever the chat");
}
