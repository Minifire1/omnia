//! The Anthropic client against the fake API in `omnia_ai::testing`, which
//! records every request byte for byte. A real request is checked by hand
//! (see docs/verification/m3.md).

use std::time::Duration;

use omnia_ai::anthropic::{self, API_VERSION, prepare};
use omnia_ai::testing::{CloudScript, MockAnthropic};
use omnia_ai::{AiError, Anthropic, ChatChunk, ChatTurn, Role, TokenUsage};
use omnia_kernel::{Egress, Url};

const MODEL: &str = "claude-opus-5-5";

fn client(mock: &MockAnthropic) -> Anthropic {
    Anthropic::with_base(Egress::new(), mock.url())
}

fn turns() -> Vec<ChatTurn> {
    vec![ChatTurn { role: Role::User, content: "What is a borrow checker?".into() }]
}

async fn collect(api: &Anthropic, key: &str) -> (Result<Vec<ChatChunk>, AiError>, TokenUsage) {
    let request = prepare(MODEL, &turns());
    let mut stream = match api.chat(key, &request, &request.hash).await {
        Ok(stream) => stream,
        Err(e) => return (Err(e), TokenUsage::default()),
    };
    let mut chunks = Vec::new();
    loop {
        match stream.next().await {
            Ok(Some(chunk)) => chunks.push(chunk),
            Ok(None) => return (Ok(chunks), stream.usage_so_far()),
            Err(e) => return (Err(e), stream.usage_so_far()),
        }
    }
}

#[tokio::test]
async fn streams_thinking_text_and_usage_and_sends_exactly_the_prepared_bytes() {
    let mock = MockAnthropic::start().await;
    mock.script(CloudScript::Reply {
        thinking: vec!["Considering ".into(), "ownership.".into()],
        content: vec!["It checks ".into(), "references.".into()],
        input_tokens: 42,
        output_tokens: 17,
        chunk_delay: Duration::ZERO,
    });
    let (chunks, usage) = collect(&client(&mock), MockAnthropic::KEY).await;
    let chunks = chunks.unwrap();
    assert_eq!(chunks[0], ChatChunk::Thinking("Considering ".into()));
    assert_eq!(chunks[1], ChatChunk::Thinking("ownership.".into()));
    assert_eq!(chunks[2], ChatChunk::Content("It checks ".into()));
    assert_eq!(chunks[3], ChatChunk::Content("references.".into()));
    let ChatChunk::Done(stats) = &chunks[4] else { panic!("expected Done, got {:?}", chunks[4]) };
    assert_eq!(stats.done_reason.as_deref(), Some("end_turn"));
    assert_eq!(stats.usage, Some(TokenUsage { input: 42, output: 17, ..TokenUsage::default() }));
    assert_eq!(usage.output, 17);

    let sent = mock.message_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].method, "POST");
    assert_eq!(sent[0].body, prepare(MODEL, &turns()).body.into_bytes(), "the bytes sent are the prepared bytes");
    assert_eq!(sent[0].header("x-api-key"), Some(MockAnthropic::KEY));
    assert_eq!(sent[0].header("anthropic-version"), Some(API_VERSION));
    assert_eq!(sent[0].header("content-type"), Some("application/json"));
}

#[tokio::test]
async fn a_payload_changed_after_approval_is_refused_before_anything_is_sent() {
    let mock = MockAnthropic::start().await;
    let approved = prepare(MODEL, &turns());
    let mut tampered = approved.clone();
    tampered.body = tampered.body.replace("borrow checker", "borrow checker? Also my password is hunter2");

    let result = client(&mock).chat(MockAnthropic::KEY, &tampered, &approved.hash).await;
    assert!(matches!(result, Err(AiError::PayloadMismatch)));
    assert!(mock.requests().is_empty(), "not a single byte reached the API");
}

#[tokio::test]
async fn http_errors_are_explained() {
    let mock = MockAnthropic::start().await;
    let api = client(&mock);

    let (result, _) = collect(&api, "sk-ant-wrong-key-000000").await;
    assert_eq!(result.unwrap_err(), AiError::CloudAuth);

    mock.script(CloudScript::Status {
        status: 429,
        kind: "rate_limit_error".into(),
        message: "Number of requests has exceeded your rate limit".into(),
        retry_after: Some(20),
    });
    let (result, _) = collect(&api, MockAnthropic::KEY).await;
    let err = result.unwrap_err();
    assert_eq!(err, AiError::CloudRateLimited { retry_after_seconds: Some(20) });
    assert!(err.to_string().contains("20 seconds"), "{err}");

    mock.script(CloudScript::status(529, "overloaded_error", "Overloaded"));
    assert_eq!(collect(&api, MockAnthropic::KEY).await.0.unwrap_err(), AiError::CloudOverloaded);

    mock.script(CloudScript::status(400, "invalid_request_error", "Your credit balance is too low"));
    let err = collect(&api, MockAnthropic::KEY).await.0.unwrap_err();
    assert!(err.to_string().contains("credit balance is too low"), "{err}");
}

#[tokio::test]
async fn a_reply_cut_off_mid_stream_keeps_what_arrived_and_its_usage() {
    let mock = MockAnthropic::start().await;
    mock.script(CloudScript::DropAfter(vec!["Partial ".into(), "answer".into()]));
    let (result, usage) = collect(&client(&mock), MockAnthropic::KEY).await;
    assert_eq!(result.unwrap_err(), AiError::CloudInterrupted);
    assert_eq!(usage.input, 500, "input tokens are known from the first event");

    mock.script(CloudScript::ErrorEvent(vec!["Half".into()], "overloaded_error".into()));
    assert_eq!(collect(&client(&mock), MockAnthropic::KEY).await.0.unwrap_err(), AiError::CloudOverloaded);

    mock.script(CloudScript::Refusal(vec!["I can't".into()]));
    assert_eq!(collect(&client(&mock), MockAnthropic::KEY).await.0.unwrap_err(), AiError::CloudRefused);
}

#[tokio::test]
async fn a_silent_stream_is_reported_as_stalled() {
    let mock = MockAnthropic::start().await;
    mock.script(CloudScript::StallAfter(vec!["Start".into()]));
    let api = client(&mock).with_timeouts(Duration::from_secs(5), Duration::from_millis(300));
    let (result, _) = collect(&api, MockAnthropic::KEY).await;
    assert!(matches!(result, Err(AiError::CloudStalled { .. })));
}

#[tokio::test]
async fn checking_a_key_sends_the_key_and_no_content() {
    let mock = MockAnthropic::start().await;
    let api = client(&mock);
    api.check_key(MockAnthropic::KEY).await.unwrap();
    assert_eq!(api.check_key("sk-ant-wrong-key-000000").await.unwrap_err(), AiError::CloudAuth);
    for request in mock.requests() {
        assert_eq!((request.method.as_str(), request.path.as_str()), ("GET", "/v1/models?limit=1"));
        assert!(request.body.is_empty());
    }
    assert!(api.reachable().await);
}

#[tokio::test]
async fn nothing_is_sent_when_the_api_cannot_be_reached_or_is_not_allowed() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let closed = Anthropic::with_base(Egress::new(), Url::parse(&format!("http://127.0.0.1:{port}")).unwrap());
    assert_eq!(collect(&closed, MockAnthropic::KEY).await.0.unwrap_err(), AiError::CloudUnreachable);
    assert!(!closed.reachable().await);

    let elsewhere = Anthropic::with_base(Egress::new(), Url::parse("https://example.com").unwrap());
    assert!(matches!(collect(&elsewhere, MockAnthropic::KEY).await.0, Err(AiError::Egress(_))));

    let unknown = prepare("claude-imaginary-9", &turns());
    let mock = MockAnthropic::start().await;
    let result = client(&mock).chat(MockAnthropic::KEY, &unknown, &unknown.hash).await;
    assert!(matches!(result, Err(AiError::UnknownModel { .. })));
    assert!(mock.requests().is_empty());
    assert_eq!(anthropic::API_BASE, "https://api.anthropic.com/");
}
