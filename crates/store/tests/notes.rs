use omnia_store::{NoteRow, SaveNote, SaveOutcome, Store};

fn new_note(store: &Store, id: &str, title: &str, body: &str, now: i64) -> NoteRow {
    let note = NoteRow {
        id: id.into(),
        folder_id: None,
        title: title.into(),
        body: body.into(),
        revision: 1,
        created_at_ms: now,
        updated_at_ms: now,
        trashed_at_ms: None,
    };
    store.create_note(&note, &format!("{id}-v1")).unwrap()
}

fn save<'a>(id: &'a str, base: i64, body: &'a str, now: i64, version: &'a str, fold_since: i64) -> SaveNote<'a> {
    SaveNote {
        id,
        base_revision: base,
        title: "Title",
        body,
        now_ms: now,
        version_id: version,
        fold_since_ms: fold_since,
    }
}

fn ids(store: &Store, query: &str) -> Vec<String> {
    store.search_notes(query, 50).unwrap().into_iter().map(|r| r.note.id).collect()
}

#[test]
fn saving_needs_the_current_revision() {
    let store = Store::open_in_memory().unwrap();
    new_note(&store, "n1", "Title", "first", 1_000);

    let SaveOutcome::Saved(saved) = store.save_note(save("n1", 1, "second", 2_000, "v2", 0)).unwrap() else {
        panic!("expected a save")
    };
    assert_eq!((saved.revision, saved.body.as_str(), saved.updated_at_ms), (2, "second", 2_000));

    // An editor still on revision 1 cannot overwrite revision 2.
    match store.save_note(save("n1", 1, "stale", 3_000, "v3", 0)).unwrap() {
        SaveOutcome::Conflict(current) => assert_eq!((current.revision, current.body.as_str()), (2, "second")),
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(store.note("n1").unwrap().unwrap().body, "second");
    assert_eq!(store.save_note(save("missing", 1, "x", 3_000, "v4", 0)).unwrap(), SaveOutcome::NotFound);
}

#[test]
fn saves_fold_into_a_recent_version_and_later_ones_start_another() {
    let store = Store::open_in_memory().unwrap();
    new_note(&store, "n1", "Title", "a", 0);
    // The newest version started at 0, which is within the window: folded.
    store.save_note(save("n1", 1, "ab", 1_000, "v-unused", 0)).unwrap();
    store.save_note(save("n1", 2, "abc", 2_000, "v-unused2", 0)).unwrap();
    let versions = store.note_versions("n1").unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!((versions[0].body.as_str(), versions[0].revision, versions[0].started_at_ms), ("abc", 3, 0));
    assert_eq!(versions[0].saved_at_ms, 2_000);

    // A version that started before the window is closed: a new one starts.
    store.save_note(save("n1", 3, "abcd", 900_000, "n1-v2", 1)).unwrap();
    let versions = store.note_versions("n1").unwrap();
    assert_eq!(versions.iter().map(|v| v.body.as_str()).collect::<Vec<_>>(), ["abcd", "abc"]);
    assert_eq!(versions[0].id, "n1-v2");
    assert_eq!(store.note_version("n1-v1").unwrap().unwrap().body, "abc");
}

#[test]
fn search_finds_words_prefixes_and_folded_accents_title_first() {
    let store = Store::open_in_memory().unwrap();
    new_note(&store, "body", "Shopping", "Buy coffee beans and milk", 1);
    new_note(&store, "title", "Coffee roasting", "Notes on temperatures", 2);
    new_note(&store, "it", "Viaggio", "Perché partire presto", 3);

    assert_eq!(ids(&store, "coffee"), ["title", "body"], "a title match ranks first");
    assert_eq!(ids(&store, "cof"), ["title", "body"], "words match by prefix");
    assert_eq!(ids(&store, "coffee milk"), ["body"], "every word must match");
    assert_eq!(ids(&store, "perche"), ["it"], "accents are folded");
    assert!(ids(&store, "\"AND OR NOT(").is_empty(), "operators are plain words");
    assert!(ids(&store, "   ").is_empty());
}

#[test]
fn saving_moving_and_deleting_keep_the_index_in_step() {
    let store = Store::open_in_memory().unwrap();
    new_note(&store, "n1", "Title", "alpha", 1);
    store.save_note(save("n1", 1, "beta", 2, "v2", i64::MAX)).unwrap();
    assert!(ids(&store, "alpha").is_empty());
    assert_eq!(ids(&store, "beta"), ["n1"]);

    let folder = store.create_folder("f1", None, "Work", 3).unwrap();
    assert!(store.move_note("n1", Some(&folder.id)).unwrap());
    assert_eq!(store.note("n1").unwrap().unwrap().revision, 2, "moving is not an edit");
    assert_eq!(store.folders().unwrap()[0].notes, 1);
    assert!(store.delete_folder("f1").is_err(), "a folder with notes cannot be deleted");

    assert!(store.delete_note("n1").unwrap());
    assert!(ids(&store, "beta").is_empty());
    assert!(store.note_versions("n1").unwrap().is_empty(), "history goes with the note");
    assert!(!store.delete_note("n1").unwrap());
    assert!(store.delete_folder("f1").unwrap());

    let status = store.search_index_status().unwrap();
    assert_eq!((status.notes, status.indexed, status.in_step), (0, 0, true));
}

#[test]
fn a_lost_or_damaged_index_is_rebuilt_on_start() {
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("omnia.db");
    let index = tmp.path().join(omnia_store::INDEX_FILE);
    let queries = ["basil", "tomatoes", "garden", "pes", "nothing"];
    let before: Vec<Vec<String>>;
    {
        let store = Store::open(&db).unwrap();
        new_note(&store, "n1", "Garden plan", "tomatoes and basil", 1);
        new_note(&store, "n2", "Recipes", "basil pesto", 2);
        new_note(&store, "n3", "Basil", "a herb", 3);
        before = queries.iter().map(|q| ids(&store, q)).collect();
    }
    assert!(index.is_file());

    std::fs::remove_file(&index).unwrap();
    let _ = std::fs::remove_file(tmp.path().join("index.db-wal"));
    {
        let store = Store::open(&db).unwrap();
        let after: Vec<Vec<String>> = queries.iter().map(|q| ids(&store, q)).collect();
        assert_eq!(after, before, "the same results, in the same order");
        assert!(store.search_index_status().unwrap().in_step);
    }

    std::fs::write(&index, b"this is not a database at all, just some bytes that fill a page").unwrap();
    let _ = std::fs::remove_file(tmp.path().join("index.db-wal"));
    let _ = std::fs::remove_file(tmp.path().join("index.db-shm"));
    let store = Store::open(&db).unwrap();
    assert_eq!(ids(&store, "tomatoes"), ["n1"]);
}

#[test]
fn rebuilding_reindexes_every_note() {
    let store = Store::open_in_memory().unwrap();
    new_note(&store, "n1", "Private", "the secret body", 1);
    assert_eq!(store.rebuild_search_index().unwrap(), 1);
    assert_eq!(ids(&store, "secret"), ["n1"]);
    assert!(store.search_index_status().unwrap().in_step);
}

#[test]
fn trashed_notes_leave_lists_and_search_until_restored() {
    let store = Store::open_in_memory().unwrap();
    let folder = store.create_folder("f1", None, "Work", 1).unwrap();
    let sub = store.create_folder("f2", Some(&folder.id), "Old", 1).unwrap();
    assert_eq!(sub.parent_id.as_deref(), Some("f1"));
    assert_eq!(store.folder("f1").unwrap().unwrap().folders, 1);
    new_note(&store, "n1", "Draft", "unique wording", 1);
    assert!(store.move_note("n1", Some("f2")).unwrap());

    assert!(store.set_note_trashed("n1", Some(5)).unwrap());
    assert!(store.note_summaries(false).unwrap().is_empty());
    assert_eq!(store.note_summaries(true).unwrap()[0].trashed_at_ms, Some(5));
    assert!(ids(&store, "unique").is_empty());
    assert_eq!(store.folder("f2").unwrap().unwrap().notes, 0, "trashed notes are not counted");
    assert!(store.all_notes().unwrap().is_empty(), "nor exported");

    // Deleting the folder leaves the trashed note outside any folder.
    assert!(store.delete_folder("f1").is_err(), "a folder with a folder in it stays");
    assert!(store.delete_folder("f2").unwrap());
    assert_eq!(store.note("n1").unwrap().unwrap().folder_id, None);

    assert!(store.set_note_trashed("n1", None).unwrap());
    assert_eq!(ids(&store, "unique"), ["n1"]);
}

/// The plan's target: first results from 5,000 notes (about 25 MB) in under
/// 150 ms on the owner's PC. Run with `cargo test --release -p omnia-store
/// --test notes -- --ignored --nocapture`; a debug build is much slower.
#[test]
#[ignore = "speed check; run in release"]
fn searching_five_thousand_notes_is_fast() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("omnia.db")).unwrap();
    let words = [
        "garden", "invoice", "meeting", "recipe", "travel", "budget", "project", "lesson", "review", "summary",
        "kernel", "window", "server", "letter", "theory", "market", "health", "family", "design", "engine",
    ];
    let started = std::time::Instant::now();
    for i in 0..5_000usize {
        let mut body = String::with_capacity(5_200);
        let mut n = i;
        while body.len() < 5_000 {
            n = n.wrapping_mul(2_654_435_761).wrapping_add(12_345) % 1_000_003;
            body.push_str(words[n % words.len()]);
            body.push_str(if n % 7 == 0 { ".\n\n" } else { " " });
        }
        if i % 500 == 0 {
            body.push_str(" needle");
        }
        new_note(&store, &format!("n{i}"), &format!("Note {i} {}", words[i % words.len()]), &body, i as i64);
    }
    eprintln!("indexed 5,000 notes in {:?}", started.elapsed());

    for query in ["needle", "garden budget", "proj", "note 4999", "summary kernel window"] {
        let started = std::time::Instant::now();
        let hits = store.search_notes(query, 50).unwrap();
        let took = started.elapsed();
        eprintln!("{query:>24}: {} hits in {took:?}", hits.len());
        assert!(!hits.is_empty());
        assert!(took.as_millis() < 150, "{query} took {took:?}");
    }
}
