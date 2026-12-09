use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use omnia_knowledge::{NEW_RESOURCE, Notes, NotesError, TRASH_RESOURCE, UNTITLED, VERSION_WINDOW_MS};
use omnia_security::{Action, Answer, Permit, Request, Scope, Security, SecurityError, Subject};
use omnia_store::Store;

struct Fixture {
    notes: Notes,
    security: Security,
    time: Arc<AtomicI64>,
}

fn fixture() -> Fixture {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let time = Arc::new(AtomicI64::new(1_000_000));
    let t = time.clone();
    let notes = Notes::new(store.clone(), Arc::new(move || t.load(Ordering::SeqCst)));
    Fixture { notes, security: Security::open(store).unwrap(), time }
}

impl Fixture {
    fn advance(&self, ms: i64) {
        self.time.fetch_add(ms, Ordering::SeqCst);
    }

    /// A permit as the user would get it: ask, allow once, ask again.
    fn permit(&self, action: Action, resource: &str) -> Permit {
        let request = || Request::new(Subject::User, action, resource);
        match self.security.authorize(request()) {
            Ok(permit) => permit,
            Err(SecurityError::NeedsApproval(asked)) => {
                self.security.answer(&asked.id, Answer::Allow(Scope::Once)).unwrap();
                self.security.authorize(request()).unwrap()
            }
            Err(other) => panic!("{other}"),
        }
    }

    fn w(&self, resource: &str) -> Permit {
        self.permit(Action::NoteWrite, resource)
    }

    fn create(&self, folder: Option<&str>, title: &str, body: &str) -> omnia_store::NoteRow {
        self.notes.create(&self.w(NEW_RESOURCE), folder, title, body).unwrap()
    }

    fn save(&self, id: &str, base: i64, title: &str, body: &str) -> Result<omnia_store::NoteRow, NotesError> {
        self.notes.save(&self.w(id), id, base, title, body)
    }
}

#[test]
fn a_note_is_created_saved_and_protected_from_stale_saves() {
    let f = fixture();
    let note = f.create(None, "   ", "");
    assert_eq!((note.title.as_str(), note.revision), (UNTITLED, 1));

    let saved = f.save(&note.id, 1, " Ideas ", "# Big\n\nsmall").unwrap();
    assert_eq!((saved.title.as_str(), saved.revision), ("Ideas", 2));
    // The same text again is not a new revision.
    assert_eq!(f.save(&note.id, 2, "Ideas", "# Big\n\nsmall").unwrap().revision, 2);

    match f.save(&note.id, 1, "Ideas", "older editor").unwrap_err() {
        NotesError::Conflict(current) => assert_eq!(current.body, "# Big\n\nsmall"),
        other => panic!("{other}"),
    }
    assert!(matches!(f.save(&note.id, 2, &"t".repeat(201), "").unwrap_err(), NotesError::TitleTooLong));
    let huge = "x".repeat(omnia_knowledge::MAX_BODY_BYTES + 1);
    assert!(matches!(f.save(&note.id, 2, "Ideas", &huge).unwrap_err(), NotesError::BodyTooLong { .. }));
    assert!(matches!(f.save("missing", 1, "x", "y").unwrap_err(), NotesError::NotFound));
}

#[test]
fn history_keeps_a_version_per_editing_window_and_restores_any_of_them() {
    let f = fixture();
    let id = f.create(None, "Draft", "one").id;
    f.advance(1_000);
    f.save(&id, 1, "Draft", "one two").unwrap();
    f.advance(VERSION_WINDOW_MS);
    f.save(&id, 2, "Draft", "one two three").unwrap();
    let history = f.notes.history(&id).unwrap();
    assert_eq!(history.iter().map(|v| v.body.as_str()).collect::<Vec<_>>(), ["one two three", "one two"]);

    let restored = f.notes.restore(&f.w(&id), &id, &history[1].id, 3).unwrap();
    assert_eq!((restored.body.as_str(), restored.revision), ("one two", 4));
    let history = f.notes.history(&id).unwrap();
    assert_eq!(history.len(), 3, "a restore is a new version, so it can be undone");
    assert_eq!(history[1].body, "one two three");

    // A restore from a stale editor is refused like a save.
    assert!(matches!(f.notes.restore(&f.w(&id), &id, &history[1].id, 3).unwrap_err(), NotesError::Conflict(_)));
    let other = f.create(None, "Other", "");
    assert!(matches!(
        f.notes.restore(&f.w(&other.id), &other.id, &history[1].id, 1).unwrap_err(),
        NotesError::VersionNotFound
    ));
}

#[test]
fn deleting_goes_through_the_trash_and_needs_a_permit_for_that_note() {
    let f = fixture();
    let keep = f.create(None, "Keep", "");
    let drop = f.create(None, "Drop", "words");

    let permit = f.permit(Action::NoteDelete, &drop.id);
    assert!(matches!(f.notes.delete(&permit, &drop.id).unwrap_err(), NotesError::NotInTrash));

    let trashed = f.notes.move_to_trash(&f.w(&drop.id), &drop.id).unwrap();
    assert!(trashed.trashed_at_ms.is_some());
    assert_eq!(f.notes.notes().unwrap().len(), 1);
    assert_eq!(f.notes.trash().unwrap()[0].id, drop.id);
    assert!(f.notes.search("words").unwrap().is_empty());
    assert!(matches!(f.save(&drop.id, 1, "Drop", "edit").unwrap_err(), NotesError::InTrash));

    f.notes.restore_from_trash(&f.w(&drop.id), &drop.id).unwrap();
    assert_eq!(f.notes.search("words").unwrap().len(), 1);
    f.notes.move_to_trash(&f.w(&drop.id), &drop.id).unwrap();

    let wrong = f.permit(Action::NoteDelete, &keep.id);
    assert!(matches!(f.notes.delete(&wrong, &drop.id).unwrap_err(), NotesError::NotAuthorized));
    let write = f.w(&drop.id);
    assert!(matches!(f.notes.delete(&write, &drop.id).unwrap_err(), NotesError::NotAuthorized));
    let permit = f.permit(Action::NoteDelete, &drop.id);
    f.notes.delete(&permit, &drop.id).unwrap();
    assert!(matches!(f.notes.note(&drop.id).unwrap_err(), NotesError::NotFound));

    f.notes.move_to_trash(&f.w(&keep.id), &keep.id).unwrap();
    assert_eq!(f.notes.empty_trash(&f.permit(Action::NoteDelete, TRASH_RESOURCE)).unwrap(), 1);
    assert!(f.notes.trash().unwrap().is_empty());
}

#[test]
fn every_write_needs_a_write_permit_for_that_note() {
    let f = fixture();
    let a = f.create(None, "A", "");
    let b = f.create(None, "B", "");
    let other = f.w(&b.id);
    assert!(matches!(f.notes.save(&other, &a.id, 1, "A", "x").unwrap_err(), NotesError::NotAuthorized));
    assert!(matches!(f.notes.move_to_trash(&other, &a.id).unwrap_err(), NotesError::NotAuthorized));
    assert!(matches!(f.notes.create(&other, None, "C", "").unwrap_err(), NotesError::NotAuthorized));
    assert!(f.notes.is_unchanged(&a.id, 1, " A ", "").unwrap());
    assert!(!f.notes.is_unchanged(&a.id, 1, "A", "x").unwrap());
}

#[test]
fn folders_nest_and_export_keeps_their_paths() {
    let f = fixture();
    let new = || f.w(NEW_RESOURCE);
    let work = f.notes.create_folder(&new(), None, "Work").unwrap();
    let old = f.notes.create_folder(&new(), Some(&work.id), "Old").unwrap();
    // The same name is fine in another folder.
    f.notes.create_folder(&new(), None, "Old").unwrap();
    assert!(matches!(f.notes.create_folder(&new(), Some(&work.id), "old").unwrap_err(), NotesError::FolderExists));
    assert_eq!(f.notes.folder(&work.id).unwrap().folders, 1);

    let deep = f.create(Some(&old.id), "Deep", "");
    f.create(Some(&work.id), "Top", "");
    f.create(None, "Loose", "");

    let paths = |folder: Option<&str>| {
        let mut v: Vec<String> = f
            .notes
            .export_set(folder)
            .unwrap()
            .into_iter()
            .map(|(p, n)| format!("{}/{}", p.join("/"), n.title))
            .collect();
        v.sort();
        v
    };
    assert_eq!(paths(None), ["/Loose", "Work/Old/Deep", "Work/Top"]);
    assert_eq!(paths(Some(&old.id)), ["Old/Deep"]);
    assert_eq!(paths(Some(&work.id)), ["Work/Old/Deep", "Work/Top"]);

    let permit = f.permit(Action::FolderDelete, &work.id);
    assert!(matches!(
        f.notes.delete_folder(&permit, &work.id).unwrap_err(),
        NotesError::FolderNotEmpty { notes: 1, folders: 1 }
    ));
    f.notes.move_to_trash(&f.w(&deep.id), &deep.id).unwrap();
    let permit = f.permit(Action::FolderDelete, &old.id);
    f.notes.delete_folder(&permit, &old.id).unwrap();
    let back = f.notes.restore_from_trash(&f.w(&deep.id), &deep.id).unwrap();
    assert_eq!(back.folder_id, None, "its folder is gone, so it comes back outside any folder");

    let mut parent = work.id.clone();
    for depth in 2..=omnia_knowledge::MAX_FOLDER_DEPTH {
        parent = f.notes.create_folder(&new(), Some(&parent), &format!("L{depth}")).unwrap().id;
    }
    assert!(matches!(f.notes.create_folder(&new(), Some(&parent), "Too deep").unwrap_err(), NotesError::FolderTooDeep));
}

#[test]
fn folders_have_unique_names_and_are_deleted_only_when_empty() {
    let f = fixture();
    let work = f.notes.create_folder(&f.w(NEW_RESOURCE), None, " Work ").unwrap();
    assert_eq!(work.name, "Work");
    assert!(matches!(f.notes.create_folder(&f.w(NEW_RESOURCE), None, "work").unwrap_err(), NotesError::FolderExists));
    assert!(matches!(
        f.notes.create_folder(&f.w(NEW_RESOURCE), None, "  ").unwrap_err(),
        NotesError::InvalidFolderName
    ));
    assert_eq!(
        f.notes.rename_folder(&f.w(&work.id), &work.id, "WORK").unwrap().name,
        "WORK",
        "renaming to itself is fine"
    );

    let note = f.create(Some(&work.id), "Plan", "");
    assert_eq!(note.folder_id.as_deref(), Some(work.id.as_str()));
    let permit = f.permit(Action::FolderDelete, &work.id);
    assert!(matches!(
        f.notes.delete_folder(&permit, &work.id).unwrap_err(),
        NotesError::FolderNotEmpty { notes: 1, folders: 0 }
    ));

    let moved = f.notes.move_to(&f.w(&note.id), &note.id, None).unwrap();
    assert_eq!((moved.folder_id, moved.revision), (None, 1));
    let permit = f.permit(Action::FolderDelete, &work.id);
    f.notes.delete_folder(&permit, &work.id).unwrap();
    assert!(f.notes.folders().unwrap().is_empty());
    assert!(matches!(
        f.notes.create(&f.w(NEW_RESOURCE), Some(&work.id), "x", "").unwrap_err(),
        NotesError::FolderNotFound
    ));
}

#[test]
fn search_returns_summaries_with_a_snippet() {
    let f = fixture();
    let note = f.create(None, "Trip", "Pack the **passport** and the charger.");
    let hits = f.notes.search("passp").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].note.id, note.id);
    assert_eq!(hits[0].snippet, "Pack the passport and the charger.");
    assert!(f.notes.search("").unwrap().is_empty());
    assert_eq!(f.notes.rebuild_index().unwrap(), 1);
    assert!(f.notes.index_status().unwrap().in_step);
}
