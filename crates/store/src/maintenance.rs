//! Whole-database operations for the full export and the diagnostics page
//! (M5): a consistent copy of the database, an integrity check and counts.

use std::path::Path;

use crate::{Result, Store};

/// How many of each record the database holds. Counts only: no titles or text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreCounts {
    pub conversations: u64,
    pub messages: u64,
    pub notes: u64,
    pub trashed_notes: u64,
    pub note_versions: u64,
    pub folders: u64,
    pub audit_rows: u64,
    pub grants: u64,
    pub cloud_requests: u64,
}

impl Store {
    /// Writes a consistent copy of the main database (not the search index,
    /// which is derived) to `path`, which must not exist yet. Other writes
    /// wait until the copy is done, so it is a single point in time.
    pub fn snapshot_to(&self, path: &Path) -> Result<()> {
        let target = path.to_string_lossy();
        self.conn().execute("VACUUM main INTO ?1", [target.as_ref()])?;
        Ok(())
    }

    /// SQLite's quick integrity check of the main database: `["ok"]` when
    /// nothing is wrong, otherwise one line per problem (at most 20).
    pub fn quick_check(&self) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("PRAGMA main.quick_check(20)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn counts(&self) -> Result<StoreCounts> {
        let conn = self.conn();
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).map(|n| n.max(0) as u64);
        Ok(StoreCounts {
            conversations: count("SELECT count(*) FROM conversations")?,
            messages: count("SELECT count(*) FROM messages")?,
            notes: count("SELECT count(*) FROM notes WHERE trashed_at_ms IS NULL")?,
            trashed_notes: count("SELECT count(*) FROM notes WHERE trashed_at_ms IS NOT NULL")?,
            note_versions: count("SELECT count(*) FROM note_versions")?,
            folders: count("SELECT count(*) FROM folders")?,
            audit_rows: count("SELECT count(*) FROM audit_log")?,
            grants: count("SELECT count(*) FROM grants WHERE revoked_at_ms IS NULL")?,
            cloud_requests: count("SELECT count(*) FROM cloud_usage")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{MessageRole, MessageStatus, Store};

    #[test]
    fn counts_and_checks_an_empty_and_a_used_database() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.counts().unwrap(), Default::default());
        assert_eq!(store.quick_check().unwrap(), ["ok"]);
        store.create_conversation("c1", "Chat", "ollama", None).unwrap();
        store.insert_message("m1", "c1", MessageRole::User, "hi", None, MessageStatus::Complete).unwrap();
        let counts = store.counts().unwrap();
        assert_eq!((counts.conversations, counts.messages), (1, 1));
    }

    #[test]
    fn a_snapshot_is_a_complete_database_and_never_replaces_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("omnia.db")).unwrap();
        store.set_setting("ui.theme", "dark").unwrap();
        store.create_conversation("c1", "Chat", "ollama", None).unwrap();

        let copy = tmp.path().join("copy.db");
        store.snapshot_to(&copy).unwrap();
        let reopened = Store::open(&copy).unwrap();
        assert_eq!(reopened.get_setting("ui.theme").unwrap().as_deref(), Some("dark"));
        assert_eq!(reopened.conversation("c1").unwrap().unwrap().title, "Chat");
        drop(reopened);

        assert!(store.snapshot_to(&copy).is_err(), "VACUUM INTO refuses an existing file");
    }
}
