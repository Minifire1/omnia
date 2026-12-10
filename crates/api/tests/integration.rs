//! M5 through the command API: notes attached to messages (local and under
//! cloud consent), saving a reply as a note, the welcome screen, the full
//! export and diagnostics.

use std::io::Read;

use omnia_ai::MemoryStore;
use omnia_ai::testing::{MockAnthropic, MockOllama};
use omnia_api::{Api, ApiError, ApprovalAnswer, AuditFilter, CloudConfig, ErrorCode, Scope, Tier};
use omnia_kernel::DataDir;

const MODEL: &str = "claude-sonnet-5-5";
const PLANTED_TEXT: &str = "planted-note-text-7f3a";
const PLANTED_TITLE: &str = "Planted title 91c2";

struct Fixture {
    tmp: tempfile::TempDir,
    api: Api,
    cloud: MockAnthropic,
    local: MockOllama,
}

async fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let cloud = MockAnthropic::start().await;
    let local = MockOllama::start().await;
    let config = CloudConfig { secrets: Box::new(MemoryStore::default()), anthropic_base: Some(cloud.url()) };
    let api = Api::open_with(DataDir::at(tmp.path().join("data")), "0.0.0-test", config).unwrap();
    api.set_ollama_url(local.url().as_str()).unwrap();
    Fixture { tmp, api, cloud, local }
}

fn allow_once(api: &Api, err: ApiError) {
    assert_eq!(err.code, ErrorCode::ApprovalRequired, "{err:?}");
    api.answer_approval(&err.approval.unwrap().id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
}

fn note_with(api: &Api, title: &str, body: &str) -> omnia_api::Note {
    let note = api.create_note(None, title).unwrap();
    api.save_note(&note.id, note.revision, title, body).unwrap()
}

fn audit(api: &Api) -> Vec<(String, String, Option<String>, String)> {
    let mut rows: Vec<_> = api
        .audit_log(AuditFilter::default())
        .unwrap()
        .entries
        .into_iter()
        .map(|e| (e.action, e.resource, e.conversation, e.decision))
        .collect();
    rows.reverse();
    rows
}

#[tokio::test]
async fn a_note_attached_to_a_local_message_is_sent_saved_and_recorded() {
    let f = fixture().await;
    let note = note_with(&f.api, "Trip plan", "Fly to Rome on Friday.");
    let reply = f
        .api
        .send_message(None, "ollama", "qwen3:8b", "When do I leave?", &[note.id.clone(), note.id.clone()], &[], |_| {})
        .await
        .unwrap();

    let sent = &f.local.chat_requests()[0]["messages"][0]["content"];
    assert_eq!(sent, "<note title=\"Trip plan\">\nFly to Rome on Friday.\n</note>\n\nWhen do I leave?");

    let messages = f.api.messages(&reply.conversation_id).unwrap();
    let attached = &messages[0].attachments;
    assert_eq!(attached.len(), 1, "the same note twice is attached once");
    assert_eq!((attached[0].note_id.as_str(), attached[0].title.as_str()), (note.id.as_str(), "Trip plan"));
    assert_eq!((attached[0].revision, attached[0].chars), (note.revision, 22));
    assert_eq!(messages[0].content, "When do I leave?");

    let rows = audit(&f.api);
    let shared: Vec<_> = rows.iter().filter(|r| r.0 == "note.share").collect();
    assert_eq!(shared.len(), 1);
    assert_eq!((shared[0].1.as_str(), shared[0].3.as_str()), (note.id.as_str(), "allow"));

    // Editing the note later leaves what was sent as it was.
    f.api.save_note(&note.id, note.revision, "Trip plan", "Changed").unwrap();
    assert_eq!(f.api.messages(&reply.conversation_id).unwrap()[0].attachments[0].chars, 22);

    // A note in the trash, or one that does not exist, cannot be attached;
    // nothing is saved or sent.
    let trashed = note_with(&f.api, "Old", "x");
    f.api.trash_note(&trashed.id).unwrap();
    let err = f.api.send_message(None, "ollama", "qwen3:8b", "Hi", &[trashed.id], &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidInput);
    let err = f.api.send_message(None, "ollama", "qwen3:8b", "Hi", &["missing".into()], &[], |_| {}).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(f.api.conversations("").unwrap().len(), 1);
    assert_eq!(f.local.chat_requests().len(), 1);
}

#[tokio::test]
async fn a_note_attached_to_a_cloud_message_is_shown_on_the_consent_screen_and_bound_to_it() {
    let f = fixture().await;
    f.api.save_anthropic_key(MockAnthropic::KEY).await.unwrap();
    allow_once(&f.api, f.api.set_spend_cap(500).unwrap_err());
    f.api.set_spend_cap(500).unwrap();
    let note = note_with(&f.api, "Budget", PLANTED_TEXT);
    let notes = [note.id.clone()];

    let err = f.api.send_message(None, "anthropic", MODEL, "Check this", &notes, &[], |_| {}).await.unwrap_err();
    let request = err.approval.clone().unwrap();
    assert_eq!(request.tier, Tier::Critical);
    let consent = request.consent.clone().unwrap();
    assert!(consent.body.contains(PLANTED_TEXT), "the exact body carries the note");
    assert_eq!(consent.messages[0].attachments, ["Budget"]);
    assert!(consent.messages[0].text.starts_with("<note title=\"Budget\">"));
    assert!(audit(&f.api).iter().all(|r| r.0 != "note.share"), "nothing is shared before the approval");

    // The note changes after the screen was shown: the approved bytes are
    // no longer what would be sent, so it asks again and sends nothing.
    allow_once(&f.api, err);
    f.api.save_note(&note.id, note.revision, "Budget", "Different text").unwrap();
    let again = f.api.send_message(None, "anthropic", MODEL, "Check this", &notes, &[], |_| {}).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::ApprovalRequired);
    assert!(f.cloud.message_requests().is_empty());

    allow_once(&f.api, again);
    let reply = f.api.send_message(None, "anthropic", MODEL, "Check this", &notes, &[], |_| {}).await.unwrap();
    assert_eq!(f.cloud.message_requests().len(), 1);
    let body = String::from_utf8(f.cloud.message_requests()[0].body.clone()).unwrap();
    assert!(body.contains("Different text") && !body.contains(PLANTED_TEXT));
    let shared: Vec<_> = audit(&f.api).into_iter().filter(|r| r.0 == "note.share").collect();
    assert_eq!(shared.len(), 1);
    assert_eq!(f.api.messages(&reply.conversation_id).unwrap()[0].attachments[0].title, "Budget");
}

#[tokio::test]
async fn a_finished_reply_can_be_saved_as_a_note() {
    let f = fixture().await;
    let reply = f.api.send_message(None, "ollama", "qwen3:8b", "Say hello", &[], &[], |_| {}).await.unwrap();
    let folder = f.api.create_folder(None, "From chat").unwrap();
    let note = f.api.save_reply_as_note(&reply.id, Some(&folder.id)).unwrap();
    assert_eq!(note.title, "Say hello");
    assert_eq!(note.body, reply.content);
    assert_eq!(note.folder_id.as_deref(), Some(folder.id.as_str()));
    assert_eq!(audit(&f.api).last().unwrap().0, "note.write");
    assert_eq!(f.api.search_notes("mock").unwrap().len(), 1, "the new note is searchable");

    let user = f.api.messages(&reply.conversation_id).unwrap()[0].id.clone();
    assert_eq!(f.api.save_reply_as_note(&user, None).unwrap_err().code, ErrorCode::InvalidInput);
    assert_eq!(f.api.save_reply_as_note("missing", None).unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn the_welcome_screen_is_shown_until_it_is_closed_once() {
    let f = fixture().await;
    assert!(!f.api.preferences().unwrap().welcome_done);
    assert!(f.api.finish_welcome().unwrap().welcome_done);
    let writes = audit(&f.api).iter().filter(|r| r.1 == "app.welcome_done").count();
    f.api.finish_welcome().unwrap();
    assert_eq!(
        audit(&f.api).iter().filter(|r| r.1 == "app.welcome_done").count(),
        writes,
        "closing again writes nothing"
    );
    drop(f.api);
    let api = Api::open(DataDir::at(f.tmp.path().join("data")), "0.0.0-test").unwrap();
    assert!(api.preferences().unwrap().welcome_done);
}

fn read_zip(path: &str) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    (0..archive.len())
        .map(|i| {
            let mut file = archive.by_index(i).unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            (file.name().unwrap().into_owned(), bytes)
        })
        .collect()
}

#[tokio::test]
async fn everything_is_exported_as_one_zip_without_keys() {
    let f = fixture().await;
    f.api.save_anthropic_key(MockAnthropic::KEY).await.unwrap();
    let folder = f.api.create_folder(None, "Work").unwrap();
    let note = f.api.create_note(Some(&folder.id), PLANTED_TITLE).unwrap();
    f.api.save_note(&note.id, note.revision, PLANTED_TITLE, PLANTED_TEXT).unwrap();
    note_with(&f.api, "Twin", "one");
    note_with(&f.api, "twin", "two");
    let reply = f
        .api
        .send_message(None, "ollama", "qwen3:8b", "About my plan", std::slice::from_ref(&note.id), &[], |_| {})
        .await
        .unwrap();

    // Asks first; denying writes nothing.
    let err = f.api.export_all_data().unwrap_err();
    assert_eq!(err.code, ErrorCode::ApprovalRequired);
    let request = err.approval.unwrap();
    assert!(request.summary.contains("Provider keys are not included"), "{}", request.summary);
    f.api.answer_approval(&request.id, ApprovalAnswer::Deny).unwrap();
    let exports = f.tmp.path().join("data/exports");
    assert!(!exports.exists() || std::fs::read_dir(&exports).unwrap().next().is_none());

    allow_once(&f.api, f.api.export_all_data().unwrap_err());
    let export = f.api.export_all_data().unwrap();
    assert!(export.path.ends_with(".zip"));
    let files = read_zip(&export.path);
    assert_eq!(files.len() as u32, export.files);
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    for expected in ["README.txt", "omnia.db", "audit-log.csv", "manifest.json"] {
        assert!(names.contains(&expected), "{expected} missing from {names:?}");
    }
    assert!(names.contains(&format!("notes/Work/{PLANTED_TITLE}.md").as_str()), "{names:?}");
    assert!(names.contains(&"notes/Twin.md") && names.contains(&"notes/twin-2.md"), "{names:?}");
    let transcript = files.iter().find(|(n, _)| n.starts_with("conversations/")).unwrap();
    let transcript = String::from_utf8(transcript.1.clone()).unwrap();
    assert!(transcript.contains("About my plan") && transcript.contains(&reply.content));
    assert!(transcript.contains(&format!("Attached note: {PLANTED_TITLE}")));

    // The manifest lists every other file with its hash.
    let manifest: serde_json::Value =
        serde_json::from_slice(&files.iter().find(|(n, _)| n == "manifest.json").unwrap().1).unwrap();
    assert_eq!(manifest["format"], omnia_api::EXPORT_FORMAT);
    let listed = manifest["files"].as_array().unwrap();
    assert_eq!(listed.len(), files.len() - 1);
    for entry in listed {
        let (_, bytes) = files.iter().find(|(n, _)| n == entry["path"].as_str().unwrap()).unwrap();
        assert_eq!(entry["blake3"], blake3::hash(bytes).to_hex().to_string());
    }

    // The database copy is complete and opens on its own.
    let db = &files.iter().find(|(n, _)| n == "omnia.db").unwrap().1;
    let restored = tempfile::tempdir().unwrap();
    std::fs::write(restored.path().join("omnia.db"), db).unwrap();
    let copy = Api::open(DataDir::at(restored.path()), "0.0.0-test").unwrap();
    assert_eq!(copy.note(&note.id).unwrap().body, PLANTED_TEXT);
    assert_eq!(copy.messages(&reply.conversation_id).unwrap()[0].attachments.len(), 1);

    // No key anywhere in it, and no half-written files left beside it.
    for (name, bytes) in &files {
        let key = MockAnthropic::KEY.as_bytes();
        assert!(!bytes.windows(key.len()).any(|w| w == key), "{name} holds the key");
    }
    let left: Vec<_> = std::fs::read_dir(&exports).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(audit(&f.api).last().unwrap().1, "all");
}

#[tokio::test]
async fn diagnostics_report_states_and_counts_but_no_content() {
    let f = fixture().await;
    note_with(&f.api, PLANTED_TITLE, PLANTED_TEXT);
    f.api.send_message(None, "ollama", "qwen3:8b", PLANTED_TEXT, &[], &[], |_| {}).await.unwrap();

    let d = f.api.diagnostics().await.unwrap();
    assert!(d.database_ok && d.database_problems.is_empty());
    assert!(d.audit_chain.intact && d.search_index.in_step);
    assert_eq!((d.counts.conversations, d.counts.messages, d.counts.notes), (1, 2, 1));
    assert!(d.database_bytes > 0);
    assert!(d.report.contains("integrity ok") && d.report.contains("Conversations:  1 (2 messages)"), "{}", d.report);
    assert!(!d.report.contains(PLANTED_TEXT) && !d.report.contains(PLANTED_TITLE));

    allow_once(&f.api, f.api.save_diagnostics().await.unwrap_err());
    let saved = f.api.save_diagnostics().await.unwrap();
    let files = read_zip(&saved.path);
    assert_eq!(files[0].0, "report.txt");
    for (name, bytes) in &files {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains(PLANTED_TEXT) && !text.contains(PLANTED_TITLE), "{name} holds content");
    }
    assert_eq!(audit(&f.api).last().unwrap().1, "diagnostics");
}
