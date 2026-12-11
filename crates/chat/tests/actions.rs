//! Actions on messages (v1.1.1): regenerate, edit and resend, continue a
//! cut-off reply, and the reply length setting, against the fake Ollama.

use std::sync::Arc;

use omnia_ai::testing::{ChatScript, MockOllama};
use omnia_ai::{Ollama, ReplyLength};
use omnia_chat::{CONTINUE_PROMPT, Chat, ChatError, REPLY_LENGTH_KEY, Route, Update};
use omnia_kernel::Egress;
use omnia_security::{Action, Answer, Permit, Request, Scope, Security, SecurityError, Subject};
use omnia_store::{AttachmentRow, MessageRole, MessageStatus, Store};

struct Fixture {
    mock: MockOllama,
    chat: Chat,
    store: Arc<Store>,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::open_in_memory().unwrap());
    Fixture { mock: MockOllama::start().await, chat: Chat::new(store.clone()).unwrap(), store }
}

fn permit() -> Permit {
    let security = Security::open(Arc::new(Store::open_in_memory().unwrap())).unwrap();
    let request = || Request::new(Subject::User, Action::ProviderSend, omnia_chat::OLLAMA_PROVIDER);
    match security.authorize(request()) {
        Ok(permit) => permit,
        Err(SecurityError::NeedsApproval(r)) => {
            security.answer(&r.id, Answer::Allow(Scope::Once)).unwrap();
            security.authorize(request()).unwrap()
        }
        Err(e) => panic!("{e}"),
    }
}

fn local() -> Route {
    Route {
        provider: omnia_chat::OLLAMA_PROVIDER.into(),
        model: "qwen3:8b".into(),
        reason: "Local: qwen3:8b, chosen for this conversation".into(),
        cloud: false,
    }
}

impl Fixture {
    fn ollama(&self) -> Ollama {
        Ollama::new(Egress::new(), self.mock.url())
    }

    /// Sends `text` (in a new conversation when `conversation` is None) and
    /// returns the conversation id.
    async fn send(&self, conversation: Option<&str>, text: &str) -> String {
        let reply =
            self.chat.send(&self.ollama(), &permit(), conversation, "qwen3:8b", text, &mut |_| {}).await.unwrap();
        reply.conversation_id
    }

    fn pairs(&self, request: usize) -> Vec<(String, String)> {
        self.mock.chat_requests()[request]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["role"].as_str().unwrap().to_owned(), m["content"].as_str().unwrap().to_owned()))
            .collect()
    }
}

fn pair(role: &str, content: &str) -> (String, String) {
    (role.to_owned(), content.to_owned())
}

#[tokio::test]
async fn editing_a_message_replaces_it_and_everything_after_it() {
    let f = fixture().await;
    let id = f.send(None, "First question").await;
    f.send(Some(&id), "Second question").await;
    let first = f.chat.messages(&id).unwrap()[0].clone();

    f.mock.script(ChatScript::reply(&["New answer."]));
    let mut updates = Vec::new();
    let reply = f
        .chat
        .edit_with(
            omnia_chat::Backend::Local(&f.ollama()),
            &permit(),
            &id,
            &first.id,
            &local(),
            "First question, reworded",
            &mut |u| updates.push(u),
        )
        .await
        .unwrap();

    assert_eq!(reply.content, "New answer.");
    let saved = f.chat.messages(&id).unwrap();
    let texts: Vec<_> = saved.iter().map(|m| m.content.as_str()).collect();
    assert_eq!(texts, ["First question, reworded", "New answer."], "the later turns are gone");
    assert_ne!(saved[0].id, first.id, "the edit is a new message");
    assert_eq!(f.pairs(2), [pair("user", "First question, reworded")], "only what came before is sent");
    let Update::Started { user, .. } = &updates[0] else { panic!("{:?}", updates[0]) };
    assert_eq!(user.as_ref().unwrap().content, "First question, reworded");
}

#[tokio::test]
async fn an_edited_message_keeps_its_attached_notes() {
    let f = fixture().await;
    let note =
        AttachmentRow { note_id: "n1".into(), title: "Plan".into(), revision: 3, body: "Ship on Friday.".into() };
    let outgoing = omnia_chat::Outgoing { text: "Summarize", attachments: vec![note.clone()] };
    let reply = f
        .chat
        .send_with(omnia_chat::Backend::Local(&f.ollama()), &permit(), None, &local(), outgoing, &mut |_| {})
        .await
        .unwrap();
    let id = reply.conversation_id;
    let mine = f.chat.messages(&id).unwrap()[0].clone();

    f.chat
        .edit_with(
            omnia_chat::Backend::Local(&f.ollama()),
            &permit(),
            &id,
            &mine.id,
            &local(),
            "Summarize in one line",
            &mut |_| {},
        )
        .await
        .unwrap();
    let saved = f.chat.messages(&id).unwrap();
    assert_eq!(saved[0].attachments, [note]);
    assert!(f.pairs(1)[0].1.contains("Ship on Friday."), "the note goes again");
}

#[tokio::test]
async fn only_the_users_own_messages_can_be_edited_and_nothing_changes_when_refused() {
    let f = fixture().await;
    let id = f.send(None, "Hello").await;
    let other = f.send(None, "Elsewhere").await;
    let messages = f.chat.messages(&id).unwrap();
    let reply_id = messages[1].id.clone();
    let mine = messages[0].id.clone();
    let foreign = f.chat.messages(&other).unwrap()[0].id.clone();
    let edit = |message: String, text: &'static str| {
        let ollama = f.ollama();
        let chat = &f.chat;
        let id = id.clone();
        async move {
            chat.edit_with(omnia_chat::Backend::Local(&ollama), &permit(), &id, &message, &local(), text, &mut |_| {})
                .await
        }
    };
    assert!(matches!(edit(reply_id, "x").await, Err(ChatError::NotEditable)));
    assert!(matches!(edit(foreign, "x").await, Err(ChatError::NotEditable)));
    assert!(matches!(edit("missing".into(), "x").await, Err(ChatError::NotEditable)));
    assert!(matches!(edit(mine, "   ").await, Err(ChatError::EmptyMessage)));
    assert_eq!(f.chat.messages(&id).unwrap(), messages, "refused edits change nothing");
    assert_eq!(f.mock.chat_requests().len(), 2);
}

#[tokio::test]
async fn regenerate_writes_a_finished_or_stopped_reply_again() {
    let f = fixture().await;
    let id = f.send(None, "Tell me a joke").await;
    let before = f.chat.messages(&id).unwrap();

    f.mock.script(ChatScript::reply(&["A better joke."]));
    let again = f.chat.retry(&f.ollama(), &permit(), &id, &mut |_| {}).await.unwrap();
    assert_eq!(again.content, "A better joke.");
    let after = f.chat.messages(&id).unwrap();
    assert_eq!(after.len(), 2);
    assert_eq!(after[0], before[0], "the question is kept");
    assert_eq!(f.pairs(1), [pair("user", "Tell me a joke")], "the old reply is not sent");
}

#[tokio::test]
async fn a_reply_that_reaches_its_limit_is_marked_and_can_be_continued() {
    let f = fixture().await;
    f.mock.script(ChatScript::CutOff(vec!["The three ".into(), "laws are".into()]));
    let id = f.send(None, "Explain the laws of motion").await;
    let cut = f.chat.messages(&id).unwrap()[1].clone();
    assert_eq!(cut.status, MessageStatus::Complete);
    assert!(cut.cut_off);

    f.mock.script(ChatScript::reply(&[" inertia, ", "force and reaction."]));
    let mut updates = Vec::new();
    let continued = f
        .chat
        .continue_with(omnia_chat::Backend::Local(&f.ollama()), &permit(), &id, &local(), &mut |u| updates.push(u))
        .await
        .unwrap();

    assert_eq!(continued.id, cut.id, "the same reply grows");
    assert_eq!(continued.content, "The three laws are inertia, force and reaction.");
    assert!(!continued.cut_off);
    assert_eq!(continued.eval_count, Some(6 + 6), "figures cover both parts");
    assert_eq!(f.chat.messages(&id).unwrap().len(), 2, "nothing new is saved");
    assert_eq!(
        f.pairs(1),
        [
            pair("user", "Explain the laws of motion"),
            pair("assistant", "The three laws are"),
            pair("user", CONTINUE_PROMPT),
        ]
    );
    let Update::Started { user, reply, .. } = &updates[0] else { panic!("{:?}", updates[0]) };
    assert!(user.is_none());
    assert_eq!((reply.status, reply.content.as_str()), (MessageStatus::Streaming, "The three laws are"));
    assert_eq!(updates[1], Update::Content(" inertia, ".into()));

    let again =
        f.chat.continue_with(omnia_chat::Backend::Local(&f.ollama()), &permit(), &id, &local(), &mut |_| {}).await;
    assert!(matches!(again, Err(ChatError::NothingToContinue)), "a finished reply cannot be continued");
}

#[tokio::test]
async fn the_reply_length_setting_goes_with_every_local_request() {
    let f = fixture().await;
    let id = f.send(None, "Default").await;
    let first = &f.mock.chat_requests()[0];
    assert!(first["options"].get("num_predict").is_none(), "normal leaves Ollama's limit alone");
    assert_eq!(first["messages"][0]["role"], "user", "and sends no instruction");

    f.store.set_setting(REPLY_LENGTH_KEY, "short").unwrap();
    assert_eq!(f.chat.reply_length().unwrap(), ReplyLength::Short);
    f.send(Some(&id), "Briefly").await;
    let short = &f.mock.chat_requests()[1];
    assert_eq!(short["options"]["num_predict"], ReplyLength::Short.local_max_tokens().unwrap());
    assert_eq!(short["messages"][0]["role"], "system");
    assert_eq!(short["messages"][0]["content"], ReplyLength::Short.instruction().unwrap());
    assert_eq!(short["messages"].as_array().unwrap().len(), 4, "the instruction is not saved in the history");
    assert!(f.chat.messages(&id).unwrap().iter().all(|m| m.role != MessageRole::User || !m.content.contains("Keep")));

    f.store.set_setting(REPLY_LENGTH_KEY, "nonsense").unwrap();
    assert_eq!(f.chat.reply_length().unwrap(), ReplyLength::Normal, "an unknown value falls back");
}
