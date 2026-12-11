use rusqlite::Connection;

use crate::{Result, StoreError};

pub(crate) struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Every schema change, in order. Never edit or reorder a released entry:
/// add a new one instead. `version` must equal its position + 1.
pub(crate) const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "settings",
        sql: "CREATE TABLE settings (
              key        TEXT PRIMARY KEY NOT NULL,
              value      TEXT NOT NULL,
              updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
          ) STRICT;",
    },
    Migration {
        version: 2,
        name: "conversations",
        // Ids are UUIDv7 text, so records keep their identity when sync arrives.
        // Messages are ordered by rowid (insertion order).
        sql: "CREATE TABLE conversations (
              id         TEXT PRIMARY KEY NOT NULL,
              title      TEXT NOT NULL,
              model      TEXT,
              created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
              updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
          ) STRICT;
          CREATE INDEX conversations_by_activity ON conversations (updated_at DESC);

          CREATE TABLE messages (
              id               TEXT PRIMARY KEY NOT NULL,
              conversation_id  TEXT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
              role             TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
              content          TEXT NOT NULL,
              thinking         TEXT,
              model            TEXT,
              status           TEXT NOT NULL
                               CHECK (status IN ('complete', 'streaming', 'stopped', 'failed', 'interrupted')),
              error_code       TEXT,
              error_message    TEXT,
              eval_count       INTEGER,
              eval_duration_ms INTEGER,
              created_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
          ) STRICT;
          CREATE INDEX messages_by_conversation ON messages (conversation_id);",
    },
    Migration {
        version: 3,
        name: "permissions_and_audit",
        // Grants the user gave that outlive one action. Revoking keeps the
        // row (with revoked_at_ms) so the audit log can always point at it.
        // Times are Unix milliseconds. resource '*' means any resource.
        //
        // The audit log is append-only: triggers refuse UPDATE and DELETE,
        // and every row carries the hash of the one before it, so an edit
        // made around the triggers (for example with a database editor) is
        // detected when the chain is verified. audit_head records the last
        // row, which catches rows cut off the end.
        sql: "CREATE TABLE grants (
              id            TEXT PRIMARY KEY NOT NULL,
              subject       TEXT NOT NULL,
              action        TEXT NOT NULL,
              resource      TEXT NOT NULL,
              scope         TEXT NOT NULL CHECK (scope IN ('always', 'conversation')),
              conversation  TEXT,
              created_at_ms INTEGER NOT NULL,
              expires_at_ms INTEGER,
              revoked_at_ms INTEGER,
              CHECK ((scope = 'conversation') = (conversation IS NOT NULL))
          ) STRICT;
          CREATE INDEX grants_by_action ON grants (subject, action);

          CREATE TABLE audit_log (
              seq          INTEGER PRIMARY KEY NOT NULL,
              at_ms        INTEGER NOT NULL,
              subject      TEXT NOT NULL,
              action       TEXT NOT NULL,
              resource     TEXT NOT NULL,
              conversation TEXT,
              decision     TEXT NOT NULL,
              reason       TEXT NOT NULL,
              prev_hash    TEXT NOT NULL,
              hash         TEXT NOT NULL
          ) STRICT;
          CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
          BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
          CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log
          BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;

          CREATE TABLE audit_head (
              id   INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
              seq  INTEGER NOT NULL,
              hash TEXT NOT NULL
          ) STRICT;",
    },
    Migration {
        version: 4,
        name: "cloud_models",
        // A conversation remembers which provider its model belongs to;
        // rows from M1 and M2 are all Ollama. A reply records its provider
        // and the router's one-line reason for choosing it.
        //
        // cloud_usage has one row per cloud request, with the tokens the
        // provider reported and the cost OMNIA worked out from its price
        // table, in billionths of a US dollar. It has no foreign key on
        // purpose: deleting a conversation must not hide money already spent
        // from the monthly cap.
        sql: "ALTER TABLE conversations ADD COLUMN provider TEXT NOT NULL DEFAULT 'ollama';
          ALTER TABLE messages ADD COLUMN provider TEXT;
          ALTER TABLE messages ADD COLUMN route_reason TEXT;

          CREATE TABLE cloud_usage (
              id                 TEXT PRIMARY KEY NOT NULL,
              at_ms              INTEGER NOT NULL,
              provider           TEXT NOT NULL,
              model              TEXT NOT NULL,
              conversation_id    TEXT,
              message_id         TEXT,
              input_tokens       INTEGER NOT NULL,
              output_tokens      INTEGER NOT NULL,
              cache_read_tokens  INTEGER NOT NULL,
              cache_write_tokens INTEGER NOT NULL,
              cost_nano_usd      INTEGER NOT NULL,
              estimated          INTEGER NOT NULL CHECK (estimated IN (0, 1))
          ) STRICT;
          CREATE INDEX cloud_usage_by_time ON cloud_usage (at_ms);
          CREATE INDEX cloud_usage_by_conversation ON cloud_usage (conversation_id);",
    },
    Migration {
        version: 5,
        name: "notes",
        // A note is its Markdown text in a row. `num` is a stable integer key
        // for the search index (AUTOINCREMENT, so a deleted note's number is
        // never reused). `revision` goes up by one on every save; a save
        // names the revision it started from, so a stale editor can never
        // overwrite newer text.
        //
        // note_versions is the history. The newest version always equals the
        // note; saves close together are folded into one version, so typing
        // does not create hundreds of them. A folder that still holds notes
        // or folders cannot be deleted.
        //
        // Folders nest (parent_id). Deleting a note first moves it to the
        // trash (trashed_at_ms set); it is only removed for good from there.
        //
        // Times here are Unix milliseconds from the domain's clock.
        sql: "CREATE TABLE folders (
              id            TEXT PRIMARY KEY NOT NULL,
              parent_id     TEXT REFERENCES folders (id) ON DELETE RESTRICT,
              name          TEXT NOT NULL,
              created_at_ms INTEGER NOT NULL
          ) STRICT;
          CREATE INDEX folders_by_parent ON folders (parent_id);

          CREATE TABLE notes (
              num           INTEGER PRIMARY KEY AUTOINCREMENT,
              id            TEXT NOT NULL UNIQUE,
              folder_id     TEXT REFERENCES folders (id) ON DELETE RESTRICT,
              title         TEXT NOT NULL,
              body          TEXT NOT NULL,
              revision      INTEGER NOT NULL CHECK (revision >= 1),
              created_at_ms INTEGER NOT NULL,
              updated_at_ms INTEGER NOT NULL,
              trashed_at_ms INTEGER
          ) STRICT;
          CREATE INDEX notes_by_folder ON notes (folder_id);
          CREATE INDEX notes_by_activity ON notes (updated_at_ms DESC);

          CREATE TABLE note_versions (
              id            TEXT PRIMARY KEY NOT NULL,
              note_id       TEXT NOT NULL REFERENCES notes (id) ON DELETE CASCADE,
              revision      INTEGER NOT NULL,
              title         TEXT NOT NULL,
              body          TEXT NOT NULL,
              started_at_ms INTEGER NOT NULL,
              saved_at_ms   INTEGER NOT NULL
          ) STRICT;
          CREATE INDEX note_versions_by_note ON note_versions (note_id, saved_at_ms);",
    },
    Migration {
        version: 6,
        name: "message_attachments",
        // Notes attached to a message (M5). Each row is a copy of the note as
        // it was sent, so the conversation's history stays the same when the
        // note is edited or deleted later; note_id therefore has no foreign
        // key. Deleting the message (or its conversation) deletes the copies.
        sql: "CREATE TABLE message_attachments (
              message_id TEXT NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
              position   INTEGER NOT NULL,
              note_id    TEXT NOT NULL,
              title      TEXT NOT NULL,
              revision   INTEGER NOT NULL,
              body       TEXT NOT NULL,
              PRIMARY KEY (message_id, position)
          ) STRICT;",
    },
    Migration {
        version: 7,
        name: "message_cut_off",
        // A reply that stopped because it reached its token limit (v1.1.1),
        // so the UI can offer to continue it. Older replies are not marked.
        sql: "ALTER TABLE messages ADD COLUMN cut_off INTEGER NOT NULL DEFAULT 0 CHECK (cut_off IN (0, 1));",
    },
];

/// The schema version this build of OMNIA writes.
pub const LATEST_SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

pub(crate) fn schema_version(conn: &Connection) -> Result<u32> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

pub(crate) fn check_not_newer(conn: &Connection) -> Result<u32> {
    let found = schema_version(conn)?;
    if found > LATEST_SCHEMA_VERSION {
        return Err(StoreError::SchemaTooNew { found, supported: LATEST_SCHEMA_VERSION });
    }
    Ok(found)
}

/// Applies pending migrations, each in its own transaction together with the
/// version bump, so a crash leaves the database at a known version.
/// Returns how many migrations ran.
pub(crate) fn migrate(conn: &mut Connection) -> Result<u32> {
    let current = check_not_newer(conn)?;
    let mut applied = 0;
    for m in MIGRATIONS.iter().filter(|m| m.version > current) {
        let wrap = |source| StoreError::Migration { version: m.version, name: m.name, source };
        let tx = conn.transaction().map_err(wrap)?;
        tx.execute_batch(m.sql).map_err(wrap)?;
        tx.pragma_update(None, "user_version", m.version).map_err(wrap)?;
        tx.commit().map_err(wrap)?;
        applied += 1;
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::OptionalExtension;

    fn table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row("SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1", [name], |_| Ok(()))
            .optional()
            .unwrap()
            .is_some()
    }

    #[test]
    fn versions_are_sequential() {
        for (i, m) in MIGRATIONS.iter().enumerate() {
            assert_eq!(m.version as usize, i + 1, "migration {} is out of order", m.name);
        }
    }

    #[test]
    fn applies_all_migrations_to_an_empty_database() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert_eq!(migrate(&mut conn).unwrap(), LATEST_SCHEMA_VERSION);
        assert_eq!(schema_version(&conn).unwrap(), LATEST_SCHEMA_VERSION);
        assert!(table_exists(&conn, "settings"));
        assert!(table_exists(&conn, "conversations"));
        assert!(table_exists(&conn, "messages"));
        assert!(table_exists(&conn, "grants"));
        assert!(table_exists(&conn, "audit_log"));
        assert!(table_exists(&conn, "cloud_usage"));
        assert!(table_exists(&conn, "notes"));
        assert!(table_exists(&conn, "note_versions"));
        assert!(table_exists(&conn, "folders"));
        assert!(table_exists(&conn, "message_attachments"));
    }

    #[test]
    fn upgrades_a_version_3_database_keeping_conversations_local() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for m in &MIGRATIONS[..3] {
            tx.execute_batch(m.sql).unwrap();
        }
        tx.pragma_update(None, "user_version", 3).unwrap();
        tx.execute("INSERT INTO conversations (id, title, model) VALUES ('c1', 'Old chat', 'qwen3:8b')", []).unwrap();
        tx.execute(
            "INSERT INTO messages (id, conversation_id, role, content, model, status)
             VALUES ('m1', 'c1', 'assistant', 'Hi', 'qwen3:8b', 'complete')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();

        assert_eq!(migrate(&mut conn).unwrap(), LATEST_SCHEMA_VERSION - 3);
        let provider: String =
            conn.query_row("SELECT provider FROM conversations WHERE id = 'c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(provider, "ollama");
        let (content, route): (String, Option<String>) = conn
            .query_row("SELECT content, route_reason FROM messages WHERE id = 'm1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((content.as_str(), route), ("Hi", None));
    }

    #[test]
    fn upgrades_a_version_4_database_keeping_conversations_and_adding_notes() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for m in &MIGRATIONS[..4] {
            tx.execute_batch(m.sql).unwrap();
        }
        tx.pragma_update(None, "user_version", 4).unwrap();
        tx.execute("INSERT INTO conversations (id, title, model) VALUES ('c1', 'Old chat', 'qwen3:8b')", []).unwrap();
        tx.commit().unwrap();

        assert_eq!(migrate(&mut conn).unwrap(), LATEST_SCHEMA_VERSION - 4);
        let title: String =
            conn.query_row("SELECT title FROM conversations WHERE id = 'c1'", [], |r| r.get(0)).unwrap();
        assert_eq!(title, "Old chat");
        let notes: i64 = conn.query_row("SELECT count(*) FROM notes", [], |r| r.get(0)).unwrap();
        assert_eq!(notes, 0);
    }

    #[test]
    fn upgrades_a_version_5_database_keeping_notes_and_messages() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        let tx = conn.transaction().unwrap();
        for m in &MIGRATIONS[..5] {
            tx.execute_batch(m.sql).unwrap();
        }
        tx.pragma_update(None, "user_version", 5).unwrap();
        tx.execute("INSERT INTO conversations (id, title, model) VALUES ('c1', 'Old chat', 'qwen3:8b')", []).unwrap();
        tx.execute(
            "INSERT INTO messages (id, conversation_id, role, content, status) VALUES ('m1', 'c1', 'user', 'Hi', 'complete')",
            [],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO notes (id, title, body, revision, created_at_ms, updated_at_ms)
             VALUES ('n1', 'Kept', 'Body', 3, 1, 2)",
            [],
        )
        .unwrap();
        tx.commit().unwrap();

        assert_eq!(migrate(&mut conn).unwrap(), LATEST_SCHEMA_VERSION - 5);
        let (title, revision): (String, i64) = conn
            .query_row("SELECT title, revision FROM notes WHERE id = 'n1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((title.as_str(), revision), ("Kept", 3));
        let content: String = conn.query_row("SELECT content FROM messages WHERE id = 'm1'", [], |r| r.get(0)).unwrap();
        assert_eq!(content, "Hi");
        conn.execute(
            "INSERT INTO message_attachments (message_id, position, note_id, title, revision, body)
             VALUES ('m1', 0, 'n1', 'Kept', 3, 'Body')",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM conversations WHERE id = 'c1'", []).unwrap();
        let left: i64 = conn.query_row("SELECT count(*) FROM message_attachments", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "attachments go with their message");
    }

    #[test]
    fn upgrades_a_version_6_database_leaving_old_replies_not_cut_off() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        for m in &MIGRATIONS[..6] {
            tx.execute_batch(m.sql).unwrap();
        }
        tx.pragma_update(None, "user_version", 6).unwrap();
        tx.execute("INSERT INTO conversations (id, title, model) VALUES ('c1', 'Old chat', 'qwen3:8b')", []).unwrap();
        tx.execute(
            "INSERT INTO messages (id, conversation_id, role, content, status)
             VALUES ('m1', 'c1', 'assistant', 'Hi', 'complete')",
            [],
        )
        .unwrap();
        tx.commit().unwrap();

        assert_eq!(migrate(&mut conn).unwrap(), LATEST_SCHEMA_VERSION - 6);
        let (content, cut_off): (String, i64) = conn
            .query_row("SELECT content, cut_off FROM messages WHERE id = 'm1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((content.as_str(), cut_off), ("Hi", 0));
    }

    #[test]
    fn upgrades_a_version_1_database_keeping_its_settings() {
        let mut conn = Connection::open_in_memory().unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch(MIGRATIONS[0].sql).unwrap();
        tx.pragma_update(None, "user_version", 1).unwrap();
        tx.execute("INSERT INTO settings (key, value) VALUES ('ui.theme', 'dark')", []).unwrap();
        tx.commit().unwrap();

        assert_eq!(migrate(&mut conn).unwrap(), LATEST_SCHEMA_VERSION - 1);
        let theme: String =
            conn.query_row("SELECT value FROM settings WHERE key = 'ui.theme'", [], |r| r.get(0)).unwrap();
        assert_eq!(theme, "dark");
        assert!(table_exists(&conn, "messages"));
    }

    #[test]
    fn is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        assert_eq!(migrate(&mut conn).unwrap(), 0);
        assert_eq!(schema_version(&conn).unwrap(), LATEST_SCHEMA_VERSION);
    }

    #[test]
    fn refuses_a_newer_schema() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", LATEST_SCHEMA_VERSION + 1).unwrap();
        let err = migrate(&mut conn).unwrap_err();
        assert!(matches!(err, StoreError::SchemaTooNew { found, .. } if found == LATEST_SCHEMA_VERSION + 1));
        assert!(!table_exists(&conn, "settings"));
    }
}
