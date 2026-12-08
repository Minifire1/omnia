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
