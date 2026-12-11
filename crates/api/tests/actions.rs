//! v1.1.1 through the command API: regenerate, edit and resend, continue,
//! and the reply length, for local models and with Claude, where each of
//! them goes through the same consent screen and monthly cap as a send.

use omnia_ai::MemoryStore;
use omnia_ai::testing::{ChatScript, CloudScript, MockAnthropic, MockOllama};
use omnia_api::{Api, ApiError, ApprovalAnswer, CloudConfig, CloudConsent, ErrorCode, ReplyLength, Scope};
use omnia_kernel::DataDir;

const MODEL: &str = "claude-sonnet-5-5";

struct Fixture {
    _tmp: tempfile::TempDir,
    api: Api,
    cloud: MockAnthropic,
    local: MockOllama,
}

/// A key saved and a $5 cap.
async fn ready() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = MockAnthropic::start().await;
    let local = MockOllama::start().await;
    let config = CloudConfig { secrets: Box::new(MemoryStore::default()), anthropic_base: Some(cloud.url()) };
    let api = Api::open_with(DataDir::at(tmp.path().join("data")), "0.0.0-test", config).unwrap();
    api.set_ollama_url(local.url().as_str()).unwrap();
    api.save_anthropic_key(MockAnthropic::KEY).await.unwrap();
    let request = api.set_spend_cap(500).unwrap_err().approval.unwrap();
    api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
    api.set_spend_cap(500).unwrap();
    Fixture { _tmp: tmp, api, cloud, local }
}

fn consent(err: ApiError) -> (String, CloudConsent) {
    assert_eq!(err.code, ErrorCode::ApprovalRequired, "{err:?}");
    let request = *err.approval.unwrap();
    (request.id.clone(), *request.consent.expect("the consent screen"))
}

impl Fixture {
    fn allow(&self, id: &str) {
        self.api.answer_approval(id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
    }

    /// A conversation with Claude holding one approved exchange.
    async fn cloud_conversation(&self, script: CloudScript) -> String {
        let send = || self.api.send_message(None, "anthropic", MODEL, "Explain tides", &[], &[], |_| {});
        let (id, _) = consent(send().await.unwrap_err());
        self.allow(&id);
        self.cloud.script(script);
        send().await.unwrap().conversation_id
    }
}

#[tokio::test]
async fn the_reply_length_is_a_recorded_setting_and_shapes_the_consent_screen() {
    let f = ready().await;
    assert_eq!(f.api.preferences().unwrap().reply_length, ReplyLength::Normal);

    let ask = || f.api.send_message(None, "anthropic", MODEL, "Hi", &[], &[], |_| {});
    let (_, normal) = consent(ask().await.unwrap_err());
    assert_eq!(normal.instruction, None);
    assert_eq!(normal.max_output_tokens, 16_000);

    assert_eq!(f.api.set_reply_length(ReplyLength::Short).unwrap().reply_length, ReplyLength::Short);
    let (_, short) = consent(ask().await.unwrap_err());
    assert_eq!(short.instruction.as_deref(), omnia_ai::ReplyLength::Short.instruction());
    assert_eq!(short.max_output_tokens, 8_000);
    assert!(short.body.contains("\"system\""), "the instruction is part of the bytes shown");
    assert!(short.cost_high_nano_usd < normal.cost_high_nano_usd, "a shorter limit lowers the worst case");

    let rows = f.api.audit_log(omnia_api::AuditFilter::default()).unwrap().entries;
    assert!(rows.iter().any(|e| e.action == "settings.write" && e.resource == "chat.reply_length"));
}

#[tokio::test]
async fn continuing_a_cut_off_cloud_reply_asks_first_and_adds_to_the_same_reply() {
    let f = ready().await;
    let conversation = f.cloud_conversation(CloudScript::MaxTokens(vec!["Tides come from ".into()])).await;
    let cut = f.api.messages(&conversation).unwrap()[1].clone();
    assert!(cut.cut_off);

    let (id, shown) = consent(f.api.continue_reply(&conversation, &[], |_| {}).await.unwrap_err());
    assert_eq!(f.cloud.message_requests().len(), 1, "asking sends nothing");
    let last = shown.messages.last().unwrap();
    assert_eq!((last.id.as_deref(), last.text.as_str()), (None, omnia_chat::CONTINUE_PROMPT));
    assert_eq!(shown.messages[1].text, "Tides come from ");

    f.allow(&id);
    f.cloud.script(CloudScript::reply(&["the Moon's pull."]));
    let reply = f.api.continue_reply(&conversation, &[], |_| {}).await.unwrap();
    assert_eq!(reply.id, cut.id);
    assert_eq!(reply.content, "Tides come from the Moon's pull.");
    assert!(!reply.cut_off);
    assert_eq!(f.cloud.message_requests()[1].body, shown.body.as_bytes(), "exactly what was shown");

    // Both requests are counted, against the cap and under the reply.
    let usage = f.api.cloud_usage().unwrap();
    assert_eq!(usage.requests_this_month, 2);
    let shown_cost = f.api.messages(&conversation).unwrap()[1].usage.unwrap().cost_nano_usd;
    assert_eq!(shown_cost, usage.budget.spent_nano_usd);
}

#[tokio::test]
async fn regenerating_and_editing_with_claude_ask_like_a_send_and_keep_spending_counted() {
    let f = ready().await;
    let conversation = f.cloud_conversation(CloudScript::reply(&["First take."])).await;
    let spent_before = f.api.cloud_usage().unwrap().budget.spent_nano_usd;

    let (id, shown) = consent(f.api.retry_reply(&conversation, None, None, &[], |_| {}).await.unwrap_err());
    assert_eq!(shown.messages.len(), 1, "the reply being replaced is not sent");
    f.allow(&id);
    f.cloud.script(CloudScript::reply(&["Second take."]));
    let regenerated = f.api.retry_reply(&conversation, None, None, &[], |_| {}).await.unwrap();
    assert_eq!(regenerated.content, "Second take.");
    assert!(f.api.cloud_usage().unwrap().budget.spent_nano_usd > spent_before, "the replaced reply still counts");

    let mine = f.api.messages(&conversation).unwrap()[0].id.clone();
    let edit = |text: &'static str| f.api.edit_message(&conversation, &mine, text, &[], |_| {});
    let (id, shown) = consent(edit("Explain tides briefly").await.unwrap_err());
    assert_eq!(shown.messages.len(), 1);
    assert!(shown.body.contains("Explain tides briefly"));
    f.allow(&id);
    // An approval covers only the text it showed.
    let (_, other) = consent(edit("Something else").await.unwrap_err());
    assert!(other.body.contains("Something else"));
    f.cloud.script(CloudScript::reply(&["Short take."]));
    let edited = edit("Explain tides briefly").await.unwrap();
    assert_eq!(edited.content, "Short take.");
    let texts: Vec<_> = f.api.messages(&conversation).unwrap().into_iter().map(|m| m.content).collect();
    assert_eq!(texts, ["Explain tides briefly", "Short take."]);
    assert_eq!(f.cloud.message_requests().len(), 3);
}

#[tokio::test]
async fn local_actions_need_no_consent() {
    let f = ready().await;
    f.local.script(ChatScript::CutOff(vec!["Part one".into()]));
    let reply = f.api.send_message(None, "ollama", "qwen3:8b", "Long story", &[], &[], |_| {}).await.unwrap();
    assert!(reply.cut_off);
    let conversation = reply.conversation_id;
    let continued = f.api.continue_reply(&conversation, &[], |_| {}).await.unwrap();
    assert_eq!(continued.content, "Part oneHello from the mock.");
    assert_eq!(
        f.api.continue_reply(&conversation, &[], |_| {}).await.unwrap_err().code,
        ErrorCode::InvalidInput,
        "nothing left to continue"
    );

    let mine = f.api.messages(&conversation).unwrap()[0].id.clone();
    let edited = f.api.edit_message(&conversation, &mine, "Short story", &[], |_| {}).await.unwrap();
    assert_eq!(edited.status, omnia_api::MessageStatus::Complete);
    let reply_id = edited.id.clone();
    let err = f.api.edit_message(&conversation, &reply_id, "Not mine", &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput, "a reply cannot be edited");
    assert!(f.cloud.message_requests().is_empty());
}
