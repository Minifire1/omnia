//! M2 through the command API: approvals, grants, the audit log and its
//! export, the way the UI uses them.

use omnia_api::{Api, ApiError, ApprovalAnswer, ApprovalRequest, AuditFilter, ErrorCode, Scope, Tier};
use omnia_kernel::DataDir;

/// Text planted in a conversation; it must never reach the audit log.
const PLANTED: &str = "Planted-Text-7f3a only for this test";

fn dir(tmp: &tempfile::TempDir) -> DataDir {
    DataDir::at(tmp.path().join("data"))
}

async fn api_with_conversation(tmp: &tempfile::TempDir) -> (Api, omnia_ai::testing::MockOllama, String) {
    let mock = omnia_ai::testing::MockOllama::start().await;
    let api = Api::open(dir(tmp), "0.0.0-test").unwrap();
    api.set_ollama_url(mock.url().as_str()).unwrap();
    let reply = api.send_message(None, "ollama", "qwen3:8b", PLANTED, &[], &[], |_| {}).await.unwrap();
    (api, mock, reply.conversation_id)
}

fn approval(err: ApiError) -> ApprovalRequest {
    assert_eq!(err.code, ErrorCode::ApprovalRequired, "{err:?}");
    let json = serde_json::to_value(&err).unwrap();
    assert_eq!(json["code"], "approval_required");
    assert_eq!(json["approval"]["id"], err.approval.as_ref().unwrap().id.as_str());
    *err.approval.unwrap()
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
async fn deleting_asks_and_a_denial_keeps_the_conversation() {
    let tmp = tempfile::tempdir().unwrap();
    let (api, _mock, id) = api_with_conversation(&tmp).await;

    let request = approval(api.delete_conversation(&id).unwrap_err());
    assert_eq!(request.action, "conversation.delete");
    assert_eq!(request.tier, Tier::Sensitive);
    assert!(request.summary.contains("Planted-Text-7f3a"), "the prompt names the conversation");
    let labels: Vec<_> = request.choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["Allow once", "Always allow deleting conversations"]);

    assert_eq!(api.answer_approval(&request.id, ApprovalAnswer::Deny).unwrap(), None);
    assert_eq!(api.messages(&id).unwrap().len(), 2, "still there");
    assert_eq!(audit(&api).last().unwrap(), &("conversation.delete".into(), "deny".into(), "denied by user".into()));
}

#[tokio::test]
async fn a_standing_grant_skips_the_question_until_it_is_revoked() {
    let tmp = tempfile::tempdir().unwrap();
    let (api, _mock, first) = api_with_conversation(&tmp).await;
    let second =
        api.send_message(None, "ollama", "qwen3:8b", "another", &[], &[], |_| {}).await.unwrap().conversation_id;
    let third =
        api.send_message(None, "ollama", "qwen3:8b", "and one more", &[], &[], |_| {}).await.unwrap().conversation_id;

    let request = approval(api.delete_conversation(&first).unwrap_err());
    let grant = api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Always }).unwrap().unwrap();
    assert_eq!(grant.label, "Delete conversations");
    api.delete_conversation(&first).unwrap();
    api.delete_conversation(&second).unwrap();
    assert_eq!(api.grants().unwrap(), std::slice::from_ref(&grant));

    api.revoke_grant(&grant.id).unwrap();
    approval(api.delete_conversation(&third).unwrap_err());
    assert!(api.grants().unwrap().is_empty());
    assert_eq!(api.revoke_grant(&grant.id).unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn answers_can_only_use_what_the_request_offered() {
    let tmp = tempfile::tempdir().unwrap();
    let (api, _mock, id) = api_with_conversation(&tmp).await;

    let missing = api.answer_approval("made-up-id", ApprovalAnswer::Allow { scope: Scope::Always }).unwrap_err();
    assert_eq!(missing.code, ErrorCode::NotFound);

    let request = approval(api.delete_conversation(&id).unwrap_err());
    let refused = api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Conversation }).unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
    assert!(api.grants().unwrap().is_empty());
    assert_eq!(audit(&api).last().unwrap().2, "refused scope conversation");
    approval(api.delete_conversation(&id).unwrap_err());
}

#[tokio::test]
async fn every_decision_is_recorded_without_message_text() {
    let tmp = tempfile::tempdir().unwrap();
    let (api, _mock, id) = api_with_conversation(&tmp).await;
    api.retry_reply(&id, None, None, &[], |_| {}).await.unwrap_err(); // nothing to retry: refused before sending

    let rows = audit(&api);
    assert_eq!(
        rows,
        [
            ("settings.write".into(), "allow".into(), "ordinary".into()), // Ollama address
            ("provider.send".into(), "allow".into(), "ordinary".into()),
            ("settings.write".into(), "allow".into(), "ordinary".into()), // model remembered
            ("provider.send".into(), "allow".into(), "ordinary".into()),  // the retry attempt
        ]
    );
    // Sending again with the same model does not record a settings change.
    api.send_message(Some(&id), "ollama", "qwen3:8b", PLANTED, &[], &[], |_| {}).await.unwrap();
    assert_eq!(audit(&api).len(), 5);

    let page = api.audit_log(AuditFilter { action: Some("provider.send".into()), ..Default::default() }).unwrap();
    assert_eq!(page.entries.len(), 3);
    assert!(page.entries.iter().all(|e| e.resource == "ollama"));
    assert_eq!(page.actions, ["provider.send", "settings.write"]);
    assert!(page.entries.windows(2).all(|w| w[0].seq > w[1].seq), "newest first");

    let json = serde_json::to_string(&api.audit_log(AuditFilter::default()).unwrap()).unwrap();
    assert!(!json.contains("Planted-Text-7f3a"));
}

#[tokio::test]
async fn export_asks_then_writes_a_new_csv_file_each_time() {
    let tmp = tempfile::tempdir().unwrap();
    let (api, _mock, _) = api_with_conversation(&tmp).await;
    let request = approval(api.export_audit_log().unwrap_err());
    assert_eq!(request.action, "data.export");
    api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Always }).unwrap();

    let first = api.export_audit_log().unwrap();
    let second = api.export_audit_log().unwrap();
    assert_ne!(first.path, second.path, "an export never replaces an earlier one");
    let csv = std::fs::read_to_string(&second.path).unwrap();
    assert!(second.path.starts_with(&tmp.path().join("data").join("exports").display().to_string()));
    assert_eq!(csv.lines().count() as i64, second.rows + 1);
    assert!(csv.contains("data.export"));
    assert!(!csv.contains("Planted-Text-7f3a"));
    assert!(std::path::Path::new(&first.path).is_file());
}

#[tokio::test]
async fn an_edited_audit_row_is_reported_on_the_next_start() {
    let tmp = tempfile::tempdir().unwrap();
    {
        let (api, _mock, _) = api_with_conversation(&tmp).await;
        assert!(api.app_info().unwrap().audit_chain.intact);
    }
    {
        // Someone edits the database by hand while OMNIA is closed.
        let store = omnia_store::Store::open(&dir(&tmp).database_path()).unwrap();
        store
            .tamper("DROP TRIGGER audit_log_no_update; UPDATE audit_log SET decision = 'deny' WHERE seq = 2;")
            .unwrap();
    }
    let api = Api::open(dir(&tmp), "0.0.0-test").unwrap();
    let chain = api.app_info().unwrap().audit_chain;
    assert!(!chain.intact);
    assert_eq!(chain.problem_seq, Some(2));
    assert!(chain.problem.unwrap().contains("Entry 2"));
    assert!(!api.verify_audit_log().unwrap().intact, "still broken when checked again");
}
