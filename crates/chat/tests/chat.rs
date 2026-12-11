//! Conversations end to end against the fake Ollama server and an
//! in-memory database.

use std::sync::Arc;
use std::time::Duration;

use omnia_ai::Ollama;
use omnia_ai::testing::{ChatScript, MockOllama};
use omnia_chat::{Chat, ChatError, Update};
use omnia_kernel::{Egress, Url};
use omnia_security::{Action, Answer, Permit, Request, Scope, Security, SecurityError, Subject};
use omnia_store::{MessageRole, MessageStatus, Store};

struct Fixture {
    mock: MockOllama,
    chat: Arc<Chat>,
    store: Arc<Store>,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::open_in_memory().unwrap());
    Fixture { mock: MockOllama::start().await, chat: Arc::new(Chat::new(store.clone()).unwrap()), store }
}

impl Fixture {
    fn ollama(&self) -> Ollama {
        Ollama::new(Egress::new(), self.mock.url())
    }
}

/// Mints a permit the way the API does, on a throwaway database (the
/// security crate's own tests cover how permits are decided).
fn authorize(action: Action, resource: &str) -> Permit {
    let security = Security::open(Arc::new(Store::open_in_memory().unwrap())).unwrap();
    match security.authorize(Request::new(Subject::User, action, resource)) {
        Ok(permit) => permit,
        Err(SecurityError::NeedsApproval(r)) => {
            security.answer(&r.id, Answer::Allow(Scope::Once)).unwrap();
            security.authorize(Request::new(Subject::User, action, resource)).unwrap()
        }
        Err(e) => panic!("{e}"),
    }
}

fn permit() -> Permit {
    authorize(Action::ProviderSend, omnia_chat::OLLAMA_PROVIDER)
}

fn recorder() -> (Arc<std::sync::Mutex<Vec<Update>>>, impl FnMut(Update) + Send) {
    let updates = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink_updates = updates.clone();
    (updates, move |u| sink_updates.lock().unwrap().push(u))
}

#[tokio::test]
async fn first_message_creates_a_titled_conversation_and_streams_the_reply() {
    let f = fixture().await;
    f.mock.script(ChatScript::Reply {
        thinking: vec!["Short answer.".into()],
        content: vec!["Borrowing ".into(), "rules.".into()],
        chunk_delay: Duration::ZERO,
    });
    let (updates, mut sink) = recorder();
    let reply = f
        .chat
        .send(&f.ollama(), &permit(), None, "qwen3:8b", "What is borrowing?\nKeep it short.", &mut sink)
        .await
        .unwrap();

    assert_eq!(reply.status, MessageStatus::Complete);
    assert_eq!(reply.content, "Borrowing rules.");
    assert_eq!(reply.thinking.as_deref(), Some("Short answer."));
    assert_eq!(reply.model.as_deref(), Some("qwen3:8b"));
    assert_eq!(reply.eval_duration_ms, Some(250));

    let updates = updates.lock().unwrap();
    let Update::Started { conversation, user, reply: started } = &updates[0] else { panic!("{:?}", updates[0]) };
    assert_eq!(conversation.title, "What is borrowing?");
    assert_eq!(conversation.model.as_deref(), Some("qwen3:8b"));
    assert_eq!(user.as_ref().unwrap().content, "What is borrowing?\nKeep it short.");
    assert_eq!(started.status, MessageStatus::Streaming);
    assert_eq!(
        &updates[1..],
        [
            Update::Thinking("Short answer.".into()),
            Update::Content("Borrowing ".into()),
            Update::Content("rules.".into())
        ]
    );

    let saved = f.chat.messages(&conversation.id).unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[1], reply);
}

#[tokio::test]
async fn follow_ups_send_the_whole_history_without_reasoning() {
    let f = fixture().await;
    f.mock.script(ChatScript::Reply {
        thinking: vec!["private reasoning".into()],
        content: vec!["Four.".into()],
        chunk_delay: Duration::ZERO,
    });
    let (_, mut sink) = recorder();
    let first = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "2+2?", &mut sink).await.unwrap();
    f.chat.send(&f.ollama(), &permit(), Some(&first.conversation_id), "qwen3:8b", "Times 3?", &mut sink).await.unwrap();

    let second = &f.mock.chat_requests()[1];
    let messages = second["messages"].as_array().unwrap();
    let pairs: Vec<_> =
        messages.iter().map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap())).collect();
    assert_eq!(pairs, [("user", "2+2?"), ("assistant", "Four."), ("user", "Times 3?")]);
    assert!(!second.to_string().contains("private reasoning"));
}

#[tokio::test]
async fn the_model_is_chosen_per_conversation() {
    let f = fixture().await;
    let (_, mut sink) = recorder();
    let a = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "one", &mut sink).await.unwrap();
    let b = f.chat.send(&f.ollama(), &permit(), None, "llama3.2:3b", "two", &mut sink).await.unwrap();
    f.chat.send(&f.ollama(), &permit(), Some(&a.conversation_id), "mistral:7b", "three", &mut sink).await.unwrap();

    let model = |id: &str| f.store.conversation(id).unwrap().unwrap().model;
    assert_eq!(model(&a.conversation_id).as_deref(), Some("mistral:7b"));
    assert_eq!(model(&b.conversation_id).as_deref(), Some("llama3.2:3b"));
    let sent: Vec<_> = f.mock.chat_requests().iter().map(|r| r["model"].as_str().unwrap().to_owned()).collect();
    assert_eq!(sent, ["qwen3:8b", "llama3.2:3b", "mistral:7b"]);

    f.chat.set_model(&b.conversation_id, "ollama", "qwen3:8b").unwrap();
    assert_eq!(model(&b.conversation_id).as_deref(), Some("qwen3:8b"));
}

#[tokio::test]
async fn stop_keeps_the_text_so_far_and_hangs_up_on_ollama() {
    let f = fixture().await;
    f.mock.script(ChatScript::Reply {
        thinking: vec![],
        content: (0..200).map(|i| format!("w{i} ")).collect(),
        chunk_delay: Duration::from_millis(10),
    });
    let chat = f.chat.clone();
    let conversation = Arc::new(std::sync::Mutex::new(None::<String>));
    let seen = conversation.clone();
    let mut pieces = 0;
    let mut sink = move |u: Update| match u {
        Update::Started { conversation, .. } => *seen.lock().unwrap() = Some(conversation.id),
        Update::Content(_) => {
            pieces += 1;
            if pieces == 3 {
                let id = seen.lock().unwrap().clone().unwrap();
                assert!(chat.stop(&id), "a reply is running");
            }
        }
        Update::Thinking(_) => {}
    };
    let reply = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Count", &mut sink).await.unwrap();

    assert_eq!(reply.status, MessageStatus::Stopped);
    assert_eq!(reply.content, "w0 w1 w2 ");
    let id = conversation.lock().unwrap().clone().unwrap();
    assert!(!f.chat.stop(&id), "nothing is running any more");
    for _ in 0..100 {
        if f.mock.abandoned_replies() == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("Ollama kept generating after stop");
}

#[tokio::test]
async fn failures_are_saved_in_the_transcript_and_can_be_retried() {
    let f = fixture().await;
    f.mock.script(ChatScript::ModelMissing);
    let (_, mut sink) = recorder();
    let failed = f.chat.send(&f.ollama(), &permit(), None, "mistral:7b", "Hello", &mut sink).await.unwrap();
    assert_eq!(failed.status, MessageStatus::Failed);
    assert_eq!(failed.error_code.as_deref(), Some("model_not_found"));
    assert!(failed.error_message.as_deref().unwrap().contains("is not installed"));

    let id = failed.conversation_id.clone();
    let retried = f.chat.retry(&f.ollama(), &permit(), &id, &mut sink).await.unwrap();
    assert_eq!(retried.status, MessageStatus::Complete);
    let saved = f.chat.messages(&id).unwrap();
    assert_eq!(saved.iter().map(|m| m.role).collect::<Vec<_>>(), [MessageRole::User, MessageRole::Assistant]);
    assert_eq!(saved[1].id, retried.id, "the failed reply was replaced");

    // The retry sent the original question again, and only once.
    let retry_request = &f.mock.chat_requests()[1];
    assert_eq!(retry_request["messages"].as_array().unwrap().len(), 1);
    // A finished reply can be written again too ("Regenerate").
    let regenerated = f.chat.retry(&f.ollama(), &permit(), &id, &mut sink).await.unwrap();
    assert_ne!(regenerated.id, retried.id);
    assert_eq!(f.chat.messages(&id).unwrap().len(), 2, "replaced, not added");
}

#[tokio::test]
async fn ollama_not_running_is_a_failed_reply_with_an_explanation() {
    let f = fixture().await;
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let down = Ollama::new(Egress::new(), Url::parse(&format!("http://127.0.0.1:{port}")).unwrap());
    let (_, mut sink) = recorder();
    let reply = f.chat.send(&down, &permit(), None, "qwen3:8b", "Anyone there?", &mut sink).await.unwrap();
    assert_eq!(reply.status, MessageStatus::Failed);
    assert_eq!(reply.error_code.as_deref(), Some("ollama_unreachable"));
    assert!(reply.error_message.unwrap().contains("Ollama is not running"));
}

#[tokio::test]
async fn a_cut_reply_keeps_its_partial_text() {
    let f = fixture().await;
    f.mock.script(ChatScript::DropAfter(vec!["Half".into()]));
    let (_, mut sink) = recorder();
    let reply = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Go", &mut sink).await.unwrap();
    assert_eq!(reply.status, MessageStatus::Failed);
    assert_eq!(reply.content, "Half");
    assert_eq!(reply.error_code.as_deref(), Some("interrupted"));
}

#[tokio::test]
async fn one_reply_at_a_time_per_conversation() {
    let f = fixture().await;
    let (_, mut sink) = recorder();
    let first = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Hi", &mut sink).await.unwrap();
    let id = first.conversation_id.clone();

    f.mock.script(ChatScript::Reply {
        thinking: vec![],
        content: (0..100).map(|i| format!("{i} ")).collect(),
        chunk_delay: Duration::from_millis(10),
    });
    let chat = f.chat.clone();
    let ollama = f.ollama();
    let busy_id = id.clone();
    let slow = tokio::spawn(async move {
        let mut sink = |_| {};
        chat.send(&ollama, &permit(), Some(&busy_id), "qwen3:8b", "Long one", &mut sink).await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let second = f.chat.send(&f.ollama(), &permit(), Some(&id), "qwen3:8b", "Me too", &mut sink).await;
    assert!(matches!(second, Err(ChatError::Busy)), "{second:?}");
    // Another conversation is not blocked.
    f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Elsewhere", &mut sink).await.unwrap();

    f.chat.stop(&id);
    assert_eq!(slow.await.unwrap().unwrap().status, MessageStatus::Stopped);
    // Free again.
    f.chat.send(&f.ollama(), &permit(), Some(&id), "qwen3:8b", "Now?", &mut sink).await.unwrap();
}

#[tokio::test]
async fn invalid_input_is_rejected_before_anything_is_saved() {
    let f = fixture().await;
    let (_, mut sink) = recorder();
    let ollama = f.ollama();
    assert!(matches!(
        f.chat.send(&ollama, &permit(), None, "qwen3:8b", "  \n ", &mut sink).await,
        Err(ChatError::EmptyMessage)
    ));
    assert!(matches!(f.chat.send(&ollama, &permit(), None, " ", "Hi", &mut sink).await, Err(ChatError::NoModel)));
    let huge = "x".repeat(omnia_chat::MAX_MESSAGE_CHARS + 1);
    assert!(matches!(
        f.chat.send(&ollama, &permit(), None, "qwen3:8b", &huge, &mut sink).await,
        Err(ChatError::MessageTooLong { .. })
    ));
    assert!(matches!(
        f.chat.send(&ollama, &permit(), Some("nope"), "qwen3:8b", "Hi", &mut sink).await,
        Err(ChatError::NotFound)
    ));
    assert!(f.chat.conversations("").unwrap().is_empty());
    assert!(f.mock.chat_requests().is_empty());
}

#[tokio::test]
async fn rename_search_and_delete() {
    let f = fixture().await;
    let (_, mut sink) = recorder();
    let reply =
        f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Plan a trip to Lisbon", &mut sink).await.unwrap();
    let id = reply.conversation_id;
    f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Rust question", &mut sink).await.unwrap();

    assert_eq!(f.chat.rename(&id, "  Lisbon in May  ").unwrap().title, "Lisbon in May");
    assert!(matches!(f.chat.rename(&id, "   "), Err(ChatError::InvalidTitle)));
    assert!(matches!(f.chat.rename(&id, &"t".repeat(201)), Err(ChatError::InvalidTitle)));
    assert!(matches!(f.chat.rename("nope", "x"), Err(ChatError::NotFound)));

    let found: Vec<_> = f.chat.conversations(" lisbon ").unwrap().into_iter().map(|c| c.title).collect();
    assert_eq!(found, ["Lisbon in May"]);

    let wrong = authorize(Action::ConversationDelete, "another");
    assert!(matches!(f.chat.delete(&wrong, &id), Err(ChatError::NotAuthorized)));
    assert!(matches!(f.chat.delete(&permit(), &id), Err(ChatError::NotAuthorized)));
    f.chat.delete(&authorize(Action::ConversationDelete, &id), &id).unwrap();
    assert!(matches!(f.chat.messages(&id), Err(ChatError::NotFound)));
    assert_eq!(f.chat.conversations("").unwrap().len(), 1);
}

#[tokio::test]
async fn replies_cut_off_by_a_restart_become_retryable() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    store.create_conversation("c1", "t", "ollama", Some("qwen3:8b")).unwrap();
    store.insert_message("u1", "c1", MessageRole::User, "Hi", None, MessageStatus::Complete).unwrap();
    store.insert_message("a1", "c1", MessageRole::Assistant, "", Some("qwen3:8b"), MessageStatus::Streaming).unwrap();

    let chat = Chat::new(store.clone()).unwrap();
    assert_eq!(chat.messages("c1").unwrap()[1].status, MessageStatus::Interrupted);

    let mock = MockOllama::start().await;
    let mut sink = |_| {};
    let reply = chat.retry(&Ollama::new(Egress::new(), mock.url()), &permit(), "c1", &mut sink).await.unwrap();
    assert_eq!(reply.status, MessageStatus::Complete);
}

#[tokio::test]
async fn attached_notes_are_sent_with_the_message_and_stay_in_the_history() {
    let f = fixture().await;
    let attachment = omnia_store::AttachmentRow {
        note_id: "n1".into(),
        title: "Trip plan".into(),
        revision: 4,
        body: "Fly to Rome on Friday.".into(),
    };
    let route = omnia_chat::Route {
        provider: omnia_chat::OLLAMA_PROVIDER.into(),
        model: "qwen3:8b".into(),
        reason: "Local: qwen3:8b".into(),
        cloud: false,
    };
    let outgoing = omnia_chat::Outgoing { text: "When do I leave?", attachments: vec![attachment.clone()] };
    let ollama = f.ollama();
    let (updates, mut sink) = recorder();
    let reply = f
        .chat
        .send_with(omnia_chat::Backend::Local(&ollama), &permit(), None, &route, outgoing, &mut sink)
        .await
        .unwrap();
    {
        let updates = updates.lock().unwrap();
        let Update::Started { user, .. } = &updates[0] else { panic!("{:?}", updates[0]) };
        let user = user.as_ref().unwrap();
        assert_eq!(user.content, "When do I leave?", "the message keeps the text as typed");
        assert_eq!(user.attachments, std::slice::from_ref(&attachment));
    }
    let expected = "<note title=\"Trip plan\">\nFly to Rome on Friday.\n</note>\n\nWhen do I leave?";
    let sent = &f.mock.chat_requests()[0]["messages"];
    assert_eq!(sent[0]["content"], expected);

    // A later message carries the note again, as part of the history.
    f.chat.send(&ollama, &permit(), Some(&reply.conversation_id), "qwen3:8b", "And back?", &mut |_| {}).await.unwrap();
    let sent = &f.mock.chat_requests()[1]["messages"];
    assert_eq!(sent[0]["content"], expected);
    assert_eq!(sent[2]["content"], "And back?");

    // Too many notes is refused before anything is saved.
    let many = omnia_chat::Outgoing {
        text: "hi",
        attachments: (0..=omnia_chat::MAX_ATTACHMENTS).map(|_| attachment.clone()).collect(),
    };
    let err = f
        .chat
        .send_with(omnia_chat::Backend::Local(&ollama), &permit(), None, &route, many, &mut |_| {})
        .await
        .unwrap_err();
    assert!(matches!(err, ChatError::TooManyAttachments), "{err:?}");
    assert_eq!(f.store.list_conversations("").unwrap().len(), 1);
}

#[tokio::test]
async fn only_a_finished_reply_with_text_can_be_saved_as_a_note() {
    let f = fixture().await;
    let reply = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Hello", &mut |_| {}).await.unwrap();
    let (conversation, found) = f.chat.reply(&reply.id).unwrap();
    assert_eq!((conversation.title.as_str(), found.content.as_str()), ("Hello", reply.content.as_str()));

    let user = &f.store.messages(&reply.conversation_id).unwrap()[0];
    assert!(matches!(f.chat.reply(&user.id), Err(ChatError::NotAReply)));
    assert!(matches!(f.chat.reply("missing"), Err(ChatError::NotFound)));
}

#[tokio::test]
async fn the_model_names_a_new_conversation_after_its_first_reply() {
    let f = fixture().await;
    let (_, mut sink) = recorder();
    let reply = f
        .chat
        .send(&f.ollama(), &permit(), None, "qwen3:8b", "how do i plan a trip to paris?", &mut sink)
        .await
        .unwrap();
    let id = reply.conversation_id;
    f.mock.script(ChatScript::reply(&["\"Planning a ", "Paris trip\"."]));

    let named = f.chat.name(&f.ollama(), &permit(), &id).await.unwrap().expect("renamed");
    assert_eq!(named.title, "Planning a Paris trip");
    let asked = &f.mock.chat_requests()[1];
    assert_eq!(asked["think"], false, "no reasoning for a title");
    assert_eq!(asked["options"]["num_predict"], 32);
    assert_eq!(
        asked["options"]["num_ctx"],
        f.mock.chat_requests()[0]["options"]["num_ctx"],
        "the same context as the reply, so Ollama does not load the model again"
    );
    assert!(asked["messages"][0]["content"].as_str().unwrap().contains("how do i plan a trip to paris?"));

    // Only once: the title is no longer the one taken from the message.
    assert!(f.chat.name(&f.ollama(), &permit(), &id).await.unwrap().is_none());
    assert_eq!(f.mock.chat_requests().len(), 2);
}

#[tokio::test]
async fn a_title_the_user_chose_or_a_failed_reply_is_left_alone() {
    let f = fixture().await;
    let (_, mut sink) = recorder();
    let reply = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Hello there", &mut sink).await.unwrap();
    f.chat.rename(&reply.conversation_id, "My own title").unwrap();
    assert!(f.chat.name(&f.ollama(), &permit(), &reply.conversation_id).await.unwrap().is_none());

    f.mock.script(ChatScript::ServerError("model crashed".into()));
    let failed = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Second chat", &mut sink).await.unwrap();
    assert_eq!(failed.status, MessageStatus::Failed);
    assert!(f.chat.name(&f.ollama(), &permit(), &failed.conversation_id).await.unwrap().is_none());

    // A model that cannot answer keeps the first-line title, without an error.
    let ok = f.chat.send(&f.ollama(), &permit(), None, "qwen3:8b", "Third chat", &mut sink).await.unwrap();
    f.mock.script(ChatScript::ServerError("busy".into()));
    assert!(f.chat.name(&f.ollama(), &permit(), &ok.conversation_id).await.unwrap().is_none());
    assert_eq!(f.chat.conversation(&ok.conversation_id).unwrap().title, "Third chat");
    assert_eq!(f.mock.chat_requests().len(), 4, "no title was asked for the renamed or failed chats");
}
