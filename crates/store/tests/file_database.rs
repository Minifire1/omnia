//! Integration tests against real database files in a temporary folder.

use std::path::Path;

use omnia_store::{LATEST_SCHEMA_VERSION, Store, StoreError};
use rusqlite::Connection;

fn file_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[test]
fn creates_the_file_and_reuses_it_on_the_next_run() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("omnia.db");

    {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), LATEST_SCHEMA_VERSION);
        store.set_setting("theme", "dark").unwrap();
    }
    assert!(path.is_file());

    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.get_setting("theme").unwrap().as_deref(), Some("dark"));
}

#[test]
fn leaves_a_newer_database_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("omnia.db");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE future (x INTEGER); INSERT INTO future VALUES (42);").unwrap();
        conn.pragma_update(None, "user_version", 999).unwrap();
    }
    let before = file_bytes(&path);

    let err = Store::open(&path).err().expect("opening a newer schema must fail");
    assert!(
        matches!(err, StoreError::SchemaTooNew { found: 999, supported } if supported == LATEST_SCHEMA_VERSION),
        "{err}"
    );
    assert_eq!(file_bytes(&path), before, "the database file was modified");
    assert!(!tmp.path().join("omnia.db-wal").exists(), "a WAL file was created");
}
