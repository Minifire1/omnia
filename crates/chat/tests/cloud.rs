//! Cloud replies end to end against the fake Anthropic API, which records
//! every request byte for byte, and the fake Ollama server.

use std::sync::Arc;

use omnia_ai::anthropic::{self, PROVIDER};
use omnia_ai::testing::{ChatScript, CloudScript, MockAnthropic, MockOllama};
use omnia_ai::{Anthropic, Ollama, Role};
use omnia_chat::router::{self, CloudState, RouteInput};
use omnia_chat::{Backend, Chat, ChatError, CloudCall, Route, Spending, Update};
use omnia_kernel::Egress;
use omnia_security::{Action, Answer, Permit, Request, Scope, Security, SecurityError, Subject};
use omnia_store::{MessageStatus, Store};

const MODEL: &str = "claude-sonnet-5-5";
const READY: CloudState = CloudState { key_saved: true, online: Some(true), cap_reached: false };
/// $5, far above what one test request can cost.
const CAP: i64 = 500 * omnia_chat::spend::NANO_PER_CENT;

struct Fixture {
    cloud: MockAnthropic,
    local: MockOllama,
    chat: Chat,
    store: Arc<Store>,
    security: Security,
    spending: Spending,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::open_in_memory().unwrap());
    Fixture {
        cloud: MockAnthropic::start().await,
        local: MockOllama::start().await,
        chat: Chat::new(store.clone()).unwrap(),
        security: Security::open(store.clone()).unwrap(),
        spending: Spending::default(),
        store,
    }
}

impl Fixture {
    fn client(&self) -> Anthropic {
        Anthropic::with_base(Egress::new(), self.cloud.url())
    }
    fn ollama(&self) -> Ollama {
        Ollama::new(Egress::new(), self.local.url())
    }

    /// Asks for approval of exactly `hash` and gives it once, as the
    /// consent screen does.
    fn approve(&self, hash: &str) -> Permit {
        let request = || Request::new(Subject::User, Action::ProviderSend, PROVIDER).bound_to(hash).recording_ask();
        match self.security.authorize(request()) {
            Err(SecurityError::NeedsApproval(r)) => {
                self.security.answer(&r.id, Answer::Allow(Scope::Once)).unwrap();
            }
            other => panic!("a cloud send must ask first: {other:?}"),
        }
        self.security.authorize(request()).unwrap()
    }

    fn call<'a>(&'a self, client: &'a Anthropic, exclude: &'a [String]) -> CloudCall<'a> {
        let reservation = self.spending.reserve(&self.store, CAP, now_ms(), 1_000_000).unwrap().unwrap();
        CloudCall { client, key: MockAnthropic::KEY, exclude, reservation }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64
}

fn cloud_route(escalation: bool) -> Route {
    router::route(&RouteInput {
        provider: PROVIDER,
        model: MODEL,
        new_conversation: false,
        local_default: None,
        escalation,
        cloud: READY,
    })
    .unwrap()
}

fn local_permit() -> Permit {
    let security = Security::open(Arc::new(Store::open_in_memory().unwrap())).unwrap();
    security.authorize(Request::new(Subject::User, Action::ProviderSend, "ollama")).unwrap()
}

fn sink() -> impl FnMut(Update) + Send {
    |_| {}
}

#[tokio::test]
async fn an_approved_request_sends_exactly_the_bytes_shown_and_records_its_cost() {
    let f = fixture().await;
    let client = f.client();
    let plan = f.chat.plan_send(None, MODEL, "What is a lifetime?", &[]).unwrap();
    assert_eq!(plan.turns.len(), 1);
    assert!(f.cloud.requests().is_empty(), "planning sends nothing");

    let permit = f.approve(&plan.request.hash);
    let reply = f
        .chat
        .send_with(
            Backend::Cloud(f.call(&client, &[])),
            &permit,
            None,
            &cloud_route(false),
            "What is a lifetime?",
            &mut sink(),
        )
        .await
        .unwrap();

    assert_eq!(reply.status, MessageStatus::Complete);
    assert_eq!(reply.content, "Hello from Claude.");
    assert_eq!(reply.provider.as_deref(), Some(PROVIDER));
    assert_eq!(
        reply.route_reason.as_deref(),
        Some("Cloud: claude-sonnet-5-5, chosen for this conversation, approved by you")
    );
    let sent = f.cloud.message_requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].body, plan.request.body.as_bytes(), "the bytes sent are the bytes approved");

    let conversation = f.chat.conversation(&reply.conversation_id).unwrap();
    assert_eq!((conversation.provider.as_str(), conversation.model.as_deref()), (PROVIDER, Some(MODEL)));

    let usage = f.store.conversation_usage(&reply.conversation_id).unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!((usage[0].input_tokens, usage[0].output_tokens), (1_200, 300));
    let expected = anthropic::model(MODEL).unwrap().cost(&omnia_ai::TokenUsage {
        input: 1_200,
        output: 300,
        ..Default::default()
    });
    assert_eq!(usage[0].cost_nano_usd, expected);
    assert!(!usage[0].estimated);
    assert_eq!(usage[0].message_id.as_deref(), Some(reply.id.as_str()));
    assert_eq!(f.spending.budget(&f.store, CAP, now_ms()).unwrap().reserved_nano, 0, "the hold is released");
}

#[tokio::test]
async fn an_approval_covers_one_request_only() {
    let f = fixture().await;
    let client = f.client();
    let first = f.chat.plan_send(None, MODEL, "One", &[]).unwrap();
    let permit = f.approve(&first.request.hash);
    let reply = f
        .chat
        .send_with(Backend::Cloud(f.call(&client, &[])), &permit, None, &cloud_route(false), "One", &mut sink())
        .await
        .unwrap();
    let id = reply.conversation_id.clone();

    // The next message builds a different body, so the old approval does not fit it.
    let sent = f
        .chat
        .send_with(Backend::Cloud(f.call(&client, &[])), &permit, Some(&id), &cloud_route(false), "Two", &mut sink())
        .await;
    assert!(matches!(sent, Err(ChatError::ApprovalOutdated)), "{sent:?}");
    // And asking again for the new body asks the user again.
    let second = f.chat.plan_send(Some(&id), MODEL, "Two", &[]).unwrap();
    assert_ne!(second.request.hash, first.request.hash);
    assert!(matches!(
        f.security
            .authorize(Request::new(Subject::User, Action::ProviderSend, PROVIDER).bound_to(&second.request.hash)),
        Err(SecurityError::NeedsApproval(_))
    ));
    assert_eq!(f.cloud.message_requests().len(), 1, "nothing more was sent");
    assert_eq!(f.chat.messages(&id).unwrap().len(), 2, "nothing more was saved");
}

#[tokio::test]
async fn a_cloud_reply_needs_a_permit_bound_to_its_payload() {
    let f = fixture().await;
    let client = f.client();
    let unbound = f.security.authorize(Request::new(Subject::User, Action::ProviderSend, "ollama")).unwrap();
    let sent = f
        .chat
        .send_with(Backend::Cloud(f.call(&client, &[])), &unbound, None, &cloud_route(false), "Hi", &mut sink())
        .await;
    assert!(matches!(sent, Err(ChatError::NotAuthorized)), "{sent:?}");

    let tampered = f.approve(&anthropic::payload_hash(b"something else"));
    let sent = f
        .chat
        .send_with(Backend::Cloud(f.call(&client, &[])), &tampered, None, &cloud_route(false), "Hi", &mut sink())
        .await;
    assert!(matches!(sent, Err(ChatError::ApprovalOutdated)), "{sent:?}");
    assert!(f.cloud.requests().is_empty());
    assert!(f.chat.conversations("").unwrap().is_empty());
}

#[tokio::test]
async fn messages_left_out_on_the_consent_screen_are_not_sent() {
    let f = fixture().await;
    let first =
        f.chat.send(&f.ollama(), &local_permit(), None, "qwen3:8b", "My secret plan", &mut sink()).await.unwrap();
    let id = first.conversation_id.clone();
    let messages = f.chat.messages(&id).unwrap();
    let exclude = vec![messages[0].id.clone(), messages[1].id.clone()];

    let plan = f.chat.plan_send(Some(&id), MODEL, "Public question", &exclude).unwrap();
    assert_eq!(plan.turns.len(), 3, "the consent screen still lists every message");
    assert_eq!(plan.turns.iter().filter(|t| t.included).count(), 1);
    assert!(!plan.request.body.contains("secret plan"));

    let client = f.client();
    let permit = f.approve(&plan.request.hash);
    f.chat
        .send_with(
            Backend::Cloud(f.call(&client, &exclude)),
            &permit,
            Some(&id),
            &cloud_route(false),
            "Public question",
            &mut sink(),
        )
        .await
        .unwrap();
    let body = String::from_utf8(f.cloud.message_requests()[0].body.clone()).unwrap();
    assert!(!body.contains("secret plan"));
    assert!(body.contains("Public question"));
}

#[tokio::test]
async fn a_failed_local_reply_can_be_retried_with_claude_once() {
    let f = fixture().await;
    f.local.script(ChatScript::ModelMissing);
    let failed =
        f.chat.send(&f.ollama(), &local_permit(), None, "qwen3:8b", "Explain monads", &mut sink()).await.unwrap();
    assert_eq!(failed.status, MessageStatus::Failed);
    let id = failed.conversation_id.clone();

    let plan = f.chat.plan_retry(&id, MODEL, &[]).unwrap();
    assert_eq!(plan.turns.len(), 1, "the failed reply is not sent");
    assert_eq!(plan.turns[0].role, Role::User);
    let client = f.client();
    let permit = f.approve(&plan.request.hash);
    let reply = f
        .chat
        .retry_with(Backend::Cloud(f.call(&client, &[])), &permit, &id, &cloud_route(true), &mut sink())
        .await
        .unwrap();
    assert_eq!(reply.status, MessageStatus::Complete);
    assert_eq!(
        reply.route_reason.as_deref(),
        Some("Cloud: claude-sonnet-5-5, proposed after the local reply failed, approved by you")
    );
    assert_eq!(f.chat.messages(&id).unwrap().len(), 2, "the failed reply was replaced");
    let conversation = f.chat.conversation(&id).unwrap();
    assert_eq!(conversation.provider, "ollama", "the conversation stays local");
    assert_eq!(conversation.model.as_deref(), Some("qwen3:8b"));
}

#[tokio::test]
async fn cloud_failures_are_saved_and_only_billed_requests_are_counted() {
    let f = fixture().await;
    let client = f.client();

    f.cloud.script(CloudScript::status(401, "authentication_error", "invalid x-api-key"));
    let plan = f.chat.plan_send(None, MODEL, "Hi", &[]).unwrap();
    let reply = f
        .chat
        .send_with(
            Backend::Cloud(f.call(&client, &[])),
            &f.approve(&plan.request.hash),
            None,
            &cloud_route(false),
            "Hi",
            &mut sink(),
        )
        .await
        .unwrap();
    assert_eq!(reply.status, MessageStatus::Failed);
    assert_eq!(reply.error_code.as_deref(), Some("cloud_auth"));
    assert!(!reply.error_message.unwrap_or_default().contains(MockAnthropic::KEY));
    assert!(f.store.conversation_usage(&reply.conversation_id).unwrap().is_empty(), "a refused request costs nothing");

    f.cloud.script(CloudScript::DropAfter(vec!["Partial ".into(), "answer".into()]));
    let plan = f.chat.plan_send(None, MODEL, "Again", &[]).unwrap();
    let reply = f
        .chat
        .send_with(
            Backend::Cloud(f.call(&client, &[])),
            &f.approve(&plan.request.hash),
            None,
            &cloud_route(false),
            "Again",
            &mut sink(),
        )
        .await
        .unwrap();
    assert_eq!(reply.status, MessageStatus::Failed);
    assert_eq!(reply.content, "Partial answer");
    let usage = f.store.conversation_usage(&reply.conversation_id).unwrap();
    assert_eq!(usage.len(), 1);
    assert!(usage[0].estimated, "a cut-off reply's cost is an estimate");
    assert!(usage[0].cost_nano_usd > 0);
    assert_eq!(f.spending.budget(&f.store, CAP, now_ms()).unwrap().reserved_nano, 0);
}

#[tokio::test]
async fn the_cap_holds_worst_cases_while_replies_run() {
    let f = fixture().await;
    let held = f.spending.reserve(&f.store, CAP, now_ms(), CAP - 10).unwrap().unwrap();
    assert!(f.spending.reserve(&f.store, CAP, now_ms(), 11).unwrap().is_err());
    let last = f.spending.reserve(&f.store, CAP, now_ms(), 10).unwrap();
    assert!(last.is_ok(), "an estimate equal to what is left is allowed");
    drop((held, last));
    assert_eq!(f.spending.budget(&f.store, CAP, now_ms()).unwrap().left_nano(), CAP);
}
