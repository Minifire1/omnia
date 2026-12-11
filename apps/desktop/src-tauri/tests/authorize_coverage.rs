//! Every command the webview can call is classified here, and every one
//! that changes settings, sends to a provider, deletes or writes files is
//! run and must leave a row in the audit log, which only `authorize()`
//! writes. A new command in `build.rs` that is missing from this table fails
//! the test, and so does a sensitive command that stops calling the checker.
//!
//! The commands in `src/commands.rs` are one-line forwards to the `Api`
//! method of the same name, so the methods are called directly here.

use omnia_api::{Api, ApprovalAnswer, AuditFilter, CloudConfig, Scope};
use omnia_kernel::DataDir;

enum Effect {
    /// Must record a decision for this action.
    Audited(&'static str),
    /// Touches no file, network or setting on its own; the reason says why.
    Exempt(&'static str),
}
use Effect::*;

const EFFECTS: &[(&str, Effect)] = &[
    ("app_info", Exempt("reads installation facts")),
    ("preferences", Exempt("reads settings")),
    ("set_theme", Audited("settings.write")),
    ("set_ollama_url", Audited("settings.write")),
    (
        "ollama_status",
        Exempt(
            "asks the local Ollama for its version and models; sends no user content, and Egress refuses non-local hosts",
        ),
    ),
    ("conversations", Exempt("reads the database")),
    ("messages", Exempt("reads the database")),
    ("send_message", Audited("provider.send")),
    ("retry_reply", Audited("provider.send")),
    ("edit_message", Audited("provider.send")),
    ("continue_reply", Audited("provider.send")),
    ("stop_reply", Exempt("stops a reply that was already authorized; sends nothing")),
    ("name_conversation", Audited("provider.send")),
    ("rename_conversation", Exempt("changes a title in the database only")),
    ("set_conversation_model", Audited("settings.write")),
    ("delete_conversation", Audited("conversation.delete")),
    ("answer_approval", Audited("conversation.delete")),
    ("grants", Exempt("reads the database")),
    ("revoke_grant", Audited("permission.revoke")),
    ("audit_log", Exempt("reads the database")),
    ("verify_audit_log", Exempt("reads the database")),
    ("export_audit_log", Audited("data.export")),
    (
        "cloud_status",
        Exempt(
            "reads settings and the credential store; while a key is saved, a HEAD request checks that api.anthropic.com answers, carrying no key and no content",
        ),
    ),
    ("save_anthropic_key", Audited("credential.write")),
    ("check_anthropic_key", Audited("provider.check")),
    ("remove_anthropic_key", Audited("credential.write")),
    ("set_spend_cap", Audited("spend_cap.raise")),
    ("cloud_usage", Exempt("reads the database")),
    ("folders", Exempt("reads the database")),
    ("create_folder", Audited("note.write")),
    ("rename_folder", Audited("note.write")),
    ("delete_folder", Audited("folder.delete")),
    ("notes", Exempt("reads the database")),
    ("note", Exempt("reads the database")),
    ("create_note", Audited("note.write")),
    ("save_note", Audited("note.write")),
    ("move_note", Audited("note.write")),
    ("delete_note", Audited("note.delete")),
    ("note_history", Exempt("reads the database")),
    ("note_version", Exempt("reads the database")),
    ("restore_note_version", Audited("note.write")),
    ("search_notes", Exempt("reads the database and the search index")),
    ("search_index_status", Exempt("reads the database and the search index")),
    ("rebuild_search_index", Exempt("rewrites the derived search index from the database; nothing leaves the PC")),
    ("export_note", Audited("data.export")),
    ("export_notes", Audited("data.export")),
    ("trashed_notes", Exempt("reads the database")),
    ("trash_note", Audited("note.write")),
    ("restore_note", Audited("note.write")),
    ("empty_trash", Audited("note.delete")),
    ("finish_welcome", Audited("settings.write")),
    ("set_reply_length", Audited("settings.write")),
    ("save_reply_as_note", Audited("note.write")),
    ("export_all_data", Audited("data.export")),
    (
        "diagnostics",
        Exempt(
            "reads the database, file sizes and the local Ollama's status; writes nothing and sends no user content",
        ),
    ),
    ("save_diagnostics", Audited("data.export")),
];

/// The command names declared in build.rs.
fn declared_commands() -> Vec<String> {
    let build = include_str!("../build.rs");
    let start = build.find("const COMMANDS").expect("build.rs declares COMMANDS");
    let list = &build[start..build[start..].find("];").unwrap() + start];
    list.split('"').skip(1).step_by(2).map(str::to_owned).collect()
}

#[test]
fn every_declared_command_is_classified() {
    let declared = declared_commands();
    assert!(declared.len() >= 52, "parsed {declared:?}");
    for name in &declared {
        assert!(EFFECTS.iter().any(|(n, _)| n == name), "{name} is not classified in EFFECTS");
    }
    for (name, effect) in EFFECTS {
        if let Exempt(reason) = effect {
            assert!(!reason.is_empty(), "{name} needs a reason to be exempt");
        }
        assert!(declared.iter().any(|d| d == name), "{name} is classified but not declared");
    }
}

fn last_row(api: &Api) -> Option<(i64, String)> {
    api.audit_log(AuditFilter::default()).unwrap().entries.first().map(|e| (e.seq, e.action.clone()))
}

#[tokio::test]
async fn every_sensitive_command_records_a_decision() {
    let tmp = tempfile::tempdir().unwrap();
    let mock = omnia_ai::testing::MockOllama::start().await;
    let cloud = omnia_ai::testing::MockAnthropic::start().await;
    let api = Api::open_with(DataDir::at(tmp.path()), "0.0.0-test", CloudConfig::in_memory(cloud.url())).unwrap();
    let url = mock.url().as_str().to_owned();
    api.set_ollama_url(&url).unwrap();
    let id = api.send_message(None, "ollama", "qwen3:8b", "setup", &[], &[], |_| {}).await.unwrap().conversation_id;
    let spare = api.send_message(None, "ollama", "qwen3:8b", "spare", &[], &[], |_| {}).await.unwrap().conversation_id;

    for (name, effect) in EFFECTS {
        let Audited(action) = effect else { continue };
        let before = last_row(&api).map(|r| r.0).unwrap_or(0);
        match *name {
            "set_theme" => drop(api.set_theme(omnia_api::ThemePreference::Dark).unwrap()),
            "set_ollama_url" => drop(api.set_ollama_url(&url).unwrap()),
            "send_message" => {
                drop(api.send_message(Some(&id), "ollama", "qwen3:8b", "hi", &[], &[], |_| {}).await.unwrap())
            }
            "retry_reply" => drop(api.retry_reply(&id, None, None, &[], |_| {}).await),
            "edit_message" => {
                let messages = api.messages(&id).unwrap();
                let mine = messages.iter().rev().find(|m| m.role == omnia_api::MessageRole::User).unwrap();
                drop(api.edit_message(&id, &mine.id, "edited", &[], |_| {}).await.unwrap());
            }
            "continue_reply" => {
                mock.script(omnia_ai::testing::ChatScript::CutOff(vec!["Half".into()]));
                drop(api.send_message(Some(&id), "ollama", "qwen3:8b", "long one", &[], &[], |_| {}).await.unwrap());
                let reply = api.continue_reply(&id, &[], |_| {}).await.unwrap();
                assert_eq!(reply.content, "Half".to_owned() + "Hello from the mock.");
            }
            "name_conversation" => {
                let named = api.name_conversation(&spare).await.unwrap().expect("titled");
                assert_eq!(named.title, "Hello from the mock");
            }
            "set_reply_length" => drop(api.set_reply_length(omnia_api::ReplyLength::Short).unwrap()),
            "set_conversation_model" => drop(api.set_conversation_model(&id, "ollama", "gemma3:4b").unwrap()),
            "save_anthropic_key" => drop(api.save_anthropic_key(omnia_ai::testing::MockAnthropic::KEY).await.unwrap()),
            "check_anthropic_key" => assert!(api.check_anthropic_key().await.unwrap().ok),
            "remove_anthropic_key" => drop(api.remove_anthropic_key().unwrap()),
            "set_spend_cap" => {
                let request = api.set_spend_cap(100).unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.set_spend_cap(100).unwrap();
            }
            "delete_conversation" => {
                let request = api.delete_conversation(&spare).unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.delete_conversation(&spare).unwrap();
            }
            "answer_approval" => {
                let request = api.delete_conversation(&id).unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Deny).unwrap();
            }
            "revoke_grant" => {
                let request = api.export_audit_log().unwrap_err().approval.unwrap();
                let grant =
                    api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Always }).unwrap().unwrap();
                api.revoke_grant(&grant.id).unwrap();
            }
            "delete_folder" => {
                let folder = api.create_folder(None, "Empty").unwrap();
                api.delete_folder(&folder.id).unwrap();
            }
            "create_folder" => drop(api.create_folder(None, "Made").unwrap()),
            "rename_folder" => {
                let folder = api.create_folder(None, "Before").unwrap();
                api.rename_folder(&folder.id, "After").unwrap();
            }
            "create_note" => drop(api.create_note(None, "Made").unwrap()),
            "save_note" => {
                let note = api.create_note(None, "Saved").unwrap();
                api.save_note(&note.id, 1, "Saved", "text").unwrap();
            }
            "move_note" => {
                let note = api.create_note(None, "Moved").unwrap();
                api.move_note(&note.id, None).unwrap();
            }
            "restore_note_version" => {
                let note = api.create_note(None, "Restored").unwrap();
                let version = api.note_history(&note.id).unwrap()[0].id.clone();
                api.restore_note_version(&note.id, &version, 1).unwrap();
            }
            "trash_note" => {
                let note = api.create_note(None, "Trashed").unwrap();
                api.trash_note(&note.id).unwrap();
            }
            "restore_note" => {
                let note = api.create_note(None, "Back").unwrap();
                api.trash_note(&note.id).unwrap();
                api.restore_note(&note.id).unwrap();
            }
            "empty_trash" => {
                let note = api.create_note(None, "Emptied").unwrap();
                api.trash_note(&note.id).unwrap();
                let request = api.empty_trash().unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.empty_trash().unwrap();
            }
            "delete_note" => {
                let note = api.create_note(None, "Doomed").unwrap();
                api.trash_note(&note.id).unwrap();
                let request = api.delete_note(&note.id).unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.delete_note(&note.id).unwrap();
            }
            "export_note" => {
                let note = api.create_note(None, "Exported").unwrap();
                let request = api.export_note(&note.id).unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.export_note(&note.id).unwrap();
            }
            "export_notes" => {
                let request = api.export_notes(None).unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.export_notes(None).unwrap();
            }
            "finish_welcome" => drop(api.finish_welcome().unwrap()),
            "save_reply_as_note" => {
                let reply =
                    api.send_message(Some(&id), "ollama", "qwen3:8b", "save me", &[], &[], |_| {}).await.unwrap();
                api.save_reply_as_note(&reply.id, None).unwrap();
            }
            "export_all_data" => {
                let request = api.export_all_data().unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.export_all_data().unwrap();
            }
            "save_diagnostics" => {
                let request = api.save_diagnostics().await.unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.save_diagnostics().await.unwrap();
            }
            "export_audit_log" => {
                let request = api.export_audit_log().unwrap_err().approval.unwrap();
                api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
                api.export_audit_log().unwrap();
            }
            other => panic!("no scenario for audited command {other}"),
        }
        let (seq, last) = last_row(&api).expect("a row was written");
        assert!(seq > before, "{name} wrote no audit row");
        assert_eq!(last, *action, "{name} must record {action}");
    }
}
