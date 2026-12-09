//! M4 through the command API: notes, folders, history, search and export,
//! the way the UI uses them.

use omnia_api::{Api, ApiError, ApprovalAnswer, ApprovalRequest, AuditFilter, ErrorCode, Scope, Tier};
use omnia_kernel::DataDir;

/// Text planted in a note; it must never reach the audit log.
const PLANTED_TITLE: &str = "Planted-Title-91c2";
const PLANTED_BODY: &str = "Planted-Body-4be8 with **bold** text";

fn open(tmp: &tempfile::TempDir) -> Api {
    Api::open(DataDir::at(tmp.path().join("data")), "0.0.0-test").unwrap()
}

fn approval(err: ApiError) -> ApprovalRequest {
    assert_eq!(err.code, ErrorCode::ApprovalRequired, "{err:?}");
    *err.approval.unwrap()
}

fn allow_once<T>(api: &Api, run: impl Fn() -> Result<T, ApiError>) -> T {
    let request = approval(run().err().expect("asks first"));
    api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
    run().unwrap()
}

#[test]
fn notes_survive_a_restart_with_their_folder_and_history() {
    let tmp = tempfile::tempdir().unwrap();
    let id;
    {
        let api = open(&tmp);
        let folder = api.create_folder(None, "Projects").unwrap();
        let note = api.create_note(Some(&folder.id), "").unwrap();
        assert_eq!((note.title.as_str(), note.revision, note.body.as_str()), ("Untitled", 1, ""));
        let saved = api.save_note(&note.id, 1, PLANTED_TITLE, PLANTED_BODY).unwrap();
        assert_eq!(saved.revision, 2);
        id = note.id;
    }
    let api = open(&tmp);
    let note = api.note(&id).unwrap();
    assert_eq!((note.title.as_str(), note.body.as_str(), note.revision), (PLANTED_TITLE, PLANTED_BODY, 2));
    assert_eq!(api.folders().unwrap()[0].notes, 1);
    assert_eq!(api.notes().unwrap()[0].id, id);
    assert_eq!(api.note_history(&id).unwrap().len(), 1, "saves close together are one version");
    assert_eq!(api.search_notes("planted-body").unwrap()[0].note.id, id);
    assert!(api.search_index_status().unwrap().in_step);

    let json = serde_json::to_value(api.note(&id).unwrap()).unwrap();
    assert_eq!(json["revision"], 2);
    assert!(json["updatedAt"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn a_stale_save_is_refused_with_conflict_and_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let api = open(&tmp);
    let note = api.create_note(None, "Shared").unwrap();
    api.save_note(&note.id, 1, "Shared", "from window one").unwrap();

    let err = api.save_note(&note.id, 1, "Shared", "from window two").unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert_eq!(serde_json::to_value(&err).unwrap()["code"], "conflict");
    assert_eq!(api.note(&note.id).unwrap().body, "from window one");

    let history = api.note_history(&note.id).unwrap();
    let restored = api.restore_note_version(&note.id, &history[0].id, 2).unwrap();
    assert_eq!(restored.revision, 3);
    assert_eq!(api.restore_note_version(&note.id, &history[0].id, 2).unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(api.note_version("missing").unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn deleting_goes_through_the_trash_asks_and_records_only_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let api = open(&tmp);
    let note = api.create_note(None, PLANTED_TITLE).unwrap();
    api.save_note(&note.id, 1, PLANTED_TITLE, PLANTED_BODY).unwrap();

    assert_eq!(api.delete_note(&note.id).unwrap_err().code, ErrorCode::InvalidInput, "only from the trash");
    let trashed = api.trash_note(&note.id).unwrap();
    assert!(trashed.trashed_at.is_some());
    assert!(api.notes().unwrap().is_empty());
    assert_eq!(api.trashed_notes().unwrap()[0].id, note.id);
    assert!(api.search_notes("planted").unwrap().is_empty());
    api.restore_note(&note.id).unwrap();
    assert_eq!(api.search_notes("planted").unwrap().len(), 1);
    api.trash_note(&note.id).unwrap();

    let request = approval(api.delete_note(&note.id).unwrap_err());
    assert_eq!((request.action.as_str(), request.tier), ("note.delete", Tier::Sensitive));
    assert!(request.summary.contains(PLANTED_TITLE), "the prompt names the note");
    let labels: Vec<_> = request.choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, ["Allow once", "Always allow deleting notes"]);
    api.answer_approval(&request.id, ApprovalAnswer::Deny).unwrap();
    assert!(api.note(&note.id).is_ok(), "a denial keeps the note");

    allow_once(&api, || api.delete_note(&note.id));
    assert_eq!(api.note(&note.id).unwrap_err().code, ErrorCode::NotFound);

    let other = api.create_note(None, "Other").unwrap();
    api.trash_note(&other.id).unwrap();
    let request = approval(api.empty_trash().unwrap_err());
    assert!(request.summary.contains("1 notes"));
    api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
    assert_eq!(api.empty_trash().unwrap(), 1);
    assert_eq!(api.empty_trash().unwrap(), 0, "an empty trash does not ask");

    let entries = api.audit_log(AuditFilter::default()).unwrap().entries;
    let writes = entries.iter().filter(|e| e.action == "note.write").count();
    assert!(writes >= 4, "creating, saving, trashing and restoring are recorded");
    let deletes: Vec<_> = entries.iter().filter(|e| e.action == "note.delete").collect();
    let decisions: Vec<_> = deletes.iter().rev().map(|e| e.decision.as_str()).collect();
    assert_eq!(decisions.first(), Some(&"deny"));
    assert!(deletes.iter().all(|e| e.resource == note.id || e.resource == "trash"));
    let all = serde_json::to_string(&entries).unwrap();
    assert!(!all.contains("Planted"), "no note text or title in the audit log: {all}");
}

#[test]
fn a_save_that_changes_nothing_records_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let api = open(&tmp);
    let note = api.create_note(None, "Same").unwrap();
    let rows = || api.audit_log(AuditFilter::default()).unwrap().entries.len();
    let before = rows();
    assert_eq!(api.save_note(&note.id, 1, "Same", "").unwrap().revision, 1);
    assert_eq!(rows(), before);
    api.save_note(&note.id, 1, "Same", "changed").unwrap();
    assert_eq!(rows(), before + 1);
}

#[test]
fn folders_are_deleted_only_when_empty_and_the_deletion_is_recorded() {
    let tmp = tempfile::tempdir().unwrap();
    let api = open(&tmp);
    let folder = api.create_folder(None, "Old").unwrap();
    assert_eq!(api.create_folder(None, " old ").unwrap_err().code, ErrorCode::InvalidInput);
    let note = api.create_note(Some(&folder.id), "x").unwrap();
    assert_eq!(api.delete_folder(&folder.id).unwrap_err().code, ErrorCode::InvalidInput);
    api.move_note(&note.id, None).unwrap();
    api.delete_folder(&folder.id).unwrap();
    assert!(api.folders().unwrap().is_empty());
    assert_eq!(api.delete_folder(&folder.id).unwrap_err().code, ErrorCode::NotFound);
    let last = &api.audit_log(AuditFilter::default()).unwrap().entries[0];
    assert_eq!((last.action.as_str(), last.resource.as_str()), ("folder.delete", folder.id.as_str()));
}

#[test]
fn exports_ask_first_and_never_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let api = open(&tmp);
    let work = api.create_folder(None, "Work: 2027").unwrap();
    let a = api.create_note(Some(&work.id), "Plan").unwrap();
    api.save_note(&a.id, 1, "Plan", "- ship M4").unwrap();
    let b = api.create_note(None, "Plan").unwrap();

    let request = approval(api.export_note(&a.id).unwrap_err());
    assert_eq!((request.action.as_str(), request.resource.as_str()), ("data.export", "notes"));
    api.answer_approval(&request.id, ApprovalAnswer::Allow { scope: Scope::Once }).unwrap();
    let first = api.export_note(&a.id).unwrap();
    assert!(first.path.ends_with("Plan.md"), "{}", first.path);
    assert_eq!(std::fs::read_to_string(&first.path).unwrap(), "# Plan\n\n- ship M4\n");

    let second = allow_once(&api, || api.export_note(&b.id));
    assert!(second.path.ends_with("Plan-2.md"), "{}", second.path);
    assert_eq!(std::fs::read_to_string(&first.path).unwrap(), "# Plan\n\n- ship M4\n", "the first file is untouched");

    let sub = api.create_folder(Some(&work.id), "Sub").unwrap();
    let c = api.create_note(Some(&sub.id), "Deep").unwrap();
    api.save_note(&c.id, 1, "Deep", "down here").unwrap();
    let trashed = api.create_note(None, "Gone").unwrap();
    api.trash_note(&trashed.id).unwrap();

    let all = allow_once(&api, || api.export_notes(None));
    assert_eq!(all.notes, 3, "notes in the trash are left out");
    let root = std::path::Path::new(&all.path);
    assert_eq!(
        std::fs::read_to_string(root.join("Work 2027").join("Sub").join("Deep.md")).unwrap(),
        "# Deep\n\ndown here\n"
    );

    let one = allow_once(&api, || api.export_notes(Some(&sub.id)));
    assert_eq!(one.notes, 1);
    assert!(std::path::Path::new(&one.path).join("Sub").join("Deep.md").is_file());
    let root = std::path::Path::new(&all.path);
    assert_eq!(std::fs::read_to_string(root.join("Work 2027").join("Plan.md")).unwrap(), "# Plan\n\n- ship M4\n");
    assert_eq!(std::fs::read_to_string(root.join("Plan.md")).unwrap(), "# Plan\n");
}

#[test]
fn the_search_index_rebuilds_on_request() {
    let tmp = tempfile::tempdir().unwrap();
    let api = open(&tmp);
    api.create_note(None, "Alpha").unwrap();
    api.create_note(None, "Beta").unwrap();
    let status = api.rebuild_search_index().unwrap();
    assert_eq!((status.notes, status.indexed, status.in_step), (2, 2, true));
    assert!(tmp.path().join("data").join("index.db").is_file());
}
