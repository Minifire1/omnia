//! M3 through the command API, the way the UI uses it: the key, the cap,
//! the consent screen, "Try with Claude", usage and the audit trail. The
//! fake Anthropic API records every byte it receives.

use omnia_ai::MemoryStore;
use omnia_ai::testing::{ChatScript, MockAnthropic, MockOllama};
use omnia_api::{Api, ApiError, ApprovalAnswer, AuditFilter, CloudConfig, CloudConsent, ErrorCode, Scope, Tier};
use omnia_kernel::{DataDir, Url};

const MODEL: &str = "claude-sonnet-5-5";
const KEY: &str = MockAnthropic::KEY;

struct Fixture {
    _tmp: tempfile::TempDir,
    api: Api,
    cloud: MockAnthropic,
    local: MockOllama,
}

async fn fixture_at(base: Option<Url>) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = MockAnthropic::start().await;
    let local = MockOllama::start().await;
    let config = CloudConfig {
        secrets: Box::new(MemoryStore::default()),
        anthropic_base: Some(base.unwrap_or_else(|| cloud.url())),
    };
    let api = Api::open_with(DataDir::at(tmp.path().join("data")), "0.0.0-test", config).unwrap();
    api.set_ollama_url(local.url().as_str()).unwrap();
    Fixture { _tmp: tmp, api, cloud, local }
}

async fn fixture() -> Fixture {
    fixture_at(None).await
}

/// A fixture with a key saved and a $5 cap.
async fn ready() -> Fixture {
    let f = fixture().await;
    f.api.save_anthropic_key(KEY).await.unwrap();
    set_cap(&f.api, 500);
    f
}

fn set_cap(api: &Api, cents: u32) {
    match api.set_spend_cap(cents) {
        Ok(_) => {}
        Err(err) => {
            let request = approval(err);
            assert_eq!(request.tier, Tier::Critical);
            api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
            assert_eq!(api.set_spend_cap(cents).unwrap().budget.cap_cents, cents);
        }
    }
}

fn approval(err: ApiError) -> omnia_api::ApprovalRequest {
    assert_eq!(err.code, ErrorCode::ApprovalRequired, "{err:?}");
    *err.approval.unwrap()
}

fn consent(err: ApiError) -> (String, CloudConsent) {
    let request = approval(err);
    assert_eq!(request.tier, Tier::Critical);
    assert_eq!(request.choices.len(), 1, "a cloud request can only be allowed once");
    let consent = *request.consent.expect("a cloud request shows the consent screen");
    (request.id, consent)
}

fn allow(api: &Api, id: &str) {
    api.answer_approval(id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
}

fn audit(api: &Api) -> Vec<(String, String, String)> {
    let mut rows: Vec<_> = api
        .audit_log(AuditFilter::default())
        .unwrap()
        .entries
        .into_iter()
        .map(|e| (e.action, e.decision, e.reason))
        .collect();
    rows.reverse();
    rows
}

#[tokio::test]
async fn without_a_key_cloud_models_are_not_offered_and_nothing_is_contacted() {
    let f = fixture().await;
    let status = f.api.cloud_status().await.unwrap();
    assert!(!status.key_saved && !status.available);
    assert!(status.unavailable_reason.unwrap().contains("Add an Anthropic API key"));
    assert_eq!(status.online, None, "no key: api.anthropic.com is not even checked");

    let err = f.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::CloudUnavailable);
    assert!(f.cloud.requests().is_empty());

    // Local models are untouched.
    let reply = f.api.send_message(None, "ollama", "qwen3:8b", "Hi", &[], &[], |_| {}).await.unwrap();
    assert_eq!(reply.route_reason.as_deref(), Some("Local: qwen3:8b, picked for this new conversation"));
}

#[tokio::test]
async fn the_key_is_validated_saved_checked_and_never_shown_again() {
    let f = fixture().await;
    assert_eq!(f.api.save_anthropic_key("not a key").await.unwrap_err().code, ErrorCode::InvalidInput);

    let status = f.api.save_anthropic_key(&format!("  {KEY}\n")).await.unwrap();
    assert!(status.key_saved);
    assert_eq!(status.online, Some(true));
    assert!(!serde_json::to_string(&status).unwrap().contains(KEY));

    let check = f.api.check_anthropic_key().await.unwrap();
    assert!(check.ok, "{check:?}");
    let sent = f.cloud.requests();
    let models = sent.iter().find(|r| r.path.starts_with("/v1/models")).unwrap();
    assert_eq!(models.header("x-api-key"), Some(KEY));
    assert!(models.body.is_empty(), "a key check sends no content");

    f.cloud.set_valid_key("sk-ant-some-other-key-000000");
    let check = f.api.check_anthropic_key().await.unwrap();
    assert!(!check.ok);
    assert_eq!(check.error_code.as_deref(), Some("cloud_auth"));
    assert!(!check.message.contains(KEY));

    let removed = f.api.remove_anthropic_key().unwrap();
    assert!(!removed.key_saved && !removed.available);

    let log = serde_json::to_string(&f.api.audit_log(AuditFilter::default()).unwrap()).unwrap();
    assert!(!log.contains(KEY), "the key never reaches the audit log");
    let actions: Vec<_> = audit(&f.api).into_iter().map(|(a, d, _)| format!("{a}:{d}")).collect();
    assert!(actions.contains(&"credential.write:allow".to_owned()));
    assert!(actions.contains(&"provider.check:allow".to_owned()));
}

#[tokio::test]
async fn raising_the_cap_asks_every_time_and_lowering_it_does_not() {
    let f = fixture().await;
    assert_eq!(f.api.cloud_status().await.unwrap().budget.cap_cents, 0, "no spending until a cap is set");

    let asked = approval(f.api.set_spend_cap(1_000).unwrap_err());
    assert_eq!(asked.tier, Tier::Critical);
    assert!(asked.summary.contains("from $0.00 to $10.00"), "{}", asked.summary);
    // An approval for $10 does not cover $20.
    allow(&f.api, &asked.id);
    assert_eq!(f.api.set_spend_cap(2_000).unwrap_err().code, ErrorCode::ApprovalRequired);
    assert_eq!(f.api.set_spend_cap(1_000).unwrap().budget.cap_cents, 1_000);

    assert_eq!(f.api.set_spend_cap(300).unwrap().budget.cap_cents, 300, "lowering needs no approval");
    assert_eq!(f.api.set_spend_cap(400).unwrap_err().code, ErrorCode::ApprovalRequired, "raising again asks again");
    assert_eq!(f.api.set_spend_cap(2_000_000).unwrap_err().code, ErrorCode::InvalidInput);
}

#[tokio::test]
async fn a_cloud_message_is_sent_only_as_approved_and_each_one_asks() {
    let f = ready().await;
    let err = f.api.send_message(None, "anthropic", MODEL, "What is ownership?", &[], &[], |_| {}).await.unwrap_err();
    let (id, shown) = consent(err);
    assert!(f.cloud.message_requests().is_empty(), "asking sends nothing");
    assert_eq!(shown.model, MODEL);
    assert_eq!(shown.endpoint, f.cloud.url().join("v1/messages").unwrap().to_string());
    assert_eq!(shown.messages.len(), 1);
    assert!(shown.body.contains("What is ownership?"));
    assert!(shown.cost_low_nano_usd > 0 && shown.cost_high_nano_usd > shown.cost_low_nano_usd);
    assert!(shown.cost_high_nano_usd <= shown.budget.left_nano_usd);
    assert!(!shown.body.contains(KEY));

    allow(&f.api, &id);
    let mut events = Vec::new();
    let reply =
        f.api.send_message(None, "anthropic", MODEL, "What is ownership?", &[], &[], |e| events.push(e)).await.unwrap();
    assert_eq!(reply.content, "Hello from Claude.");
    assert_eq!(reply.provider.as_deref(), Some("anthropic"));
    assert!(reply.route_reason.as_deref().unwrap().starts_with("Cloud: claude-sonnet-5-5"));
    let usage = reply.usage.expect("the cost is shown under the reply");
    assert_eq!((usage.input_tokens, usage.output_tokens), (1_200, 300));

    let sent = f.cloud.message_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].body, shown.body.as_bytes(), "the consent screen showed every byte that was sent");

    // The approval was for that request only.
    let conversation = reply.conversation_id.clone();
    let err = f.api.send_message(Some(&conversation), "anthropic", MODEL, "And borrowing?", &[], &[], |_| {}).await;
    let (_, second) = consent(err.unwrap_err());
    assert_eq!(second.messages.len(), 3);
    assert_eq!(f.cloud.message_requests().len(), 1);

    let messages = f.api.messages(&conversation).unwrap();
    assert!(messages[1].usage.is_some(), "usage is shown when the conversation is opened again");
    let usage = f.api.cloud_usage().unwrap();
    assert_eq!(usage.requests_this_month, 1);
    assert_eq!(usage.recent[0].cost_nano_usd, usage.budget.spent_nano_usd);

    let trail: Vec<_> = audit(&f.api).into_iter().filter(|(a, _, _)| a == "provider.send").map(|(_, d, _)| d).collect();
    assert_eq!(trail, ["ask", "allow", "ask"], "every proposal and approval is recorded");
}

#[tokio::test]
async fn editing_leaves_messages_out_and_asks_again() {
    let f = ready().await;
    let first = f.api.send_message(None, "ollama", "qwen3:8b", "My private notes", &[], &[], |_| {}).await.unwrap();
    let conversation = first.conversation_id;

    let err =
        f.api.send_message(Some(&conversation), "anthropic", MODEL, "Summarize", &[], &[], |_| {}).await.unwrap_err();
    let (id, shown) = consent(err);
    assert_eq!(shown.messages.len(), 3);
    f.api.answer_approval(&id, ApprovalAnswer::Edit).unwrap();

    let exclude: Vec<String> = shown.messages.iter().filter_map(|m| m.id.clone()).collect();
    let err = f.api.send_message(Some(&conversation), "anthropic", MODEL, "Summarize", &[], &exclude, |_| {}).await;
    let (id, edited) = consent(err.unwrap_err());
    assert_eq!(edited.messages.iter().filter(|m| m.included).count(), 1);
    assert!(!edited.body.contains("private notes"));
    assert_eq!(edited.exclude, exclude);
    allow(&f.api, &id);
    f.api.send_message(Some(&conversation), "anthropic", MODEL, "Summarize", &[], &exclude, |_| {}).await.unwrap();
    let body = String::from_utf8(f.cloud.message_requests()[0].body.clone()).unwrap();
    assert!(!body.contains("private notes"));
    assert_eq!(body, edited.body);

    let trail: Vec<_> = audit(&f.api).into_iter().filter(|(a, _, _)| a == "provider.send").collect();
    // The first row is the local message.
    let decisions: Vec<_> = trail.iter().map(|(_, d, _)| d.as_str()).collect();
    assert_eq!(decisions, ["allow", "ask", "deny", "ask", "allow"]);
    assert_eq!(trail[2].2, "changed before sending");
}

#[tokio::test]
async fn a_failed_local_reply_offers_claude_once_and_stays_local() {
    let f = ready().await;
    f.local.script(ChatScript::ModelMissing);
    let failed = f.api.send_message(None, "ollama", "qwen3:8b", "Explain monads", &[], &[], |_| {}).await.unwrap();
    let conversation = failed.conversation_id;

    let err = f.api.retry_reply(&conversation, Some("anthropic"), Some(MODEL), &[], |_| {}).await.unwrap_err();
    let (id, shown) = consent(err);
    assert_eq!(shown.messages.len(), 1, "the failed reply is not sent");
    assert!(shown.route_reason.contains("proposed after the local reply failed"));
    allow(&f.api, &id);
    let reply = f.api.retry_reply(&conversation, Some("anthropic"), Some(MODEL), &[], |_| {}).await.unwrap();
    assert_eq!(reply.provider.as_deref(), Some("anthropic"));

    let listed = f.api.conversations("").unwrap();
    assert_eq!((listed[0].provider.as_str(), listed[0].model.as_deref()), ("ollama", Some("qwen3:8b")));
}

#[tokio::test]
async fn the_cap_blocks_before_asking_and_local_models_keep_working() {
    let f = fixture().await;
    f.api.save_anthropic_key(KEY).await.unwrap();

    let err = f.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::SpendCap);
    assert!(err.message.contains("No monthly spending cap"), "{}", err.message);

    // One cent cannot cover the longest reply Sonnet may write.
    set_cap(&f.api, 1);
    let err = f.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::SpendCap);
    assert!(err.message.contains("only $0.01 is left"), "{}", err.message);
    assert!(err.approval.is_none(), "nothing on the consent screen can bypass the cap");
    assert!(f.cloud.requests().iter().all(|r| r.path != "/v1/messages"));

    assert!(f.api.send_message(None, "ollama", "qwen3:8b", "Hi", &[], &[], |_| {}).await.is_ok());
}

#[tokio::test]
async fn a_revoked_key_is_a_clear_failure_and_an_offline_pc_hides_the_cloud() {
    let f = ready().await;
    f.cloud.set_valid_key("sk-ant-revoked-replacement-0000");
    let (id, _) = consent(f.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {}).await.unwrap_err());
    allow(&f.api, &id);
    let reply = f.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {}).await.unwrap();
    assert_eq!(reply.error_code.as_deref(), Some("cloud_auth"));
    assert!(reply.error_message.as_deref().unwrap().contains("Settings"));
    assert!(reply.usage.is_none(), "a refused request costs nothing");

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let offline = fixture_at(Some(Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap())).await;
    offline.api.save_anthropic_key(KEY).await.unwrap();
    set_cap(&offline.api, 500);
    let status = offline.api.cloud_status().await.unwrap();
    assert_eq!(status.online, Some(false));
    assert!(status.unavailable_reason.unwrap().contains("offline"));
    let err = offline.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::CloudUnavailable);
    assert!(offline.api.send_message(None, "ollama", "qwen3:8b", "Hi", &[], &[], |_| {}).await.is_ok());
}
