//! The storage layer: the only crate that opens the OMNIA database.
//!
//! SQLite is the single source of truth. One connection is shared behind a
//! mutex, which makes this crate the single writer the architecture requires.
//! The schema version lives in SQLite's `user_version` pragma.

mod audit;
mod conversations;
mod grants;
mod maintenance;
mod migrations;
mod notes;
mod search;
mod settings;
mod usage;

use std::path::Path;

use search::IndexLocation;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OpenFlags};

pub use audit::{AuditQuery, AuditRow, GENESIS_HASH, NewAuditRow};
pub use conversations::{AttachmentRow, ConversationRow, MessageOutcome, MessageRole, MessageRow, MessageStatus};
pub use grants::GrantRow;
pub use maintenance::StoreCounts;
pub use migrations::LATEST_SCHEMA_VERSION;
pub use notes::{FolderRow, NoteRow, NoteSummaryRow, NoteVersionRow, SaveNote, SaveOutcome};
pub use search::{IndexStatus, SearchRow, fts_query};
pub use usage::UsageRow;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The database was written by a newer OMNIA. It is left untouched.
    #[error("the database uses schema version {found}, but this version of OMNIA only understands up to {supported}")]
    SchemaTooNew { found: u32, supported: u32 },
    #[error("migration {version} ({name}) failed: {source}")]
    Migration { version: u32, name: &'static str, source: rusqlite::Error },
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// The search index's file name, next to the main database.
pub const INDEX_FILE: &str = "index.db";

pub type Result<T> = std::result::Result<T, StoreError>;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens (or creates) the database file and brings its schema up to date.
    ///
    /// If the file was written by a newer version of OMNIA, this returns
    /// [`StoreError::SchemaTooNew`] before writing anything to it.
    pub fn open(path: &Path) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        // Check the version first: nothing below may run on a newer schema,
        // and switching the journal mode already changes the file.
        migrations::check_not_newer(&conn)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::prepare(conn, IndexLocation::File(path.with_file_name(INDEX_FILE)))
    }

    /// A private in-memory database, for tests of crates built on the store.
    pub fn open_in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?, IndexLocation::Memory)
    }

    fn prepare(mut conn: Connection, index: IndexLocation) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let applied = migrations::migrate(&mut conn)?;
        if applied > 0 {
            tracing::info!(applied, version = LATEST_SCHEMA_VERSION, "database migrated");
        }
        // Someone editing the database by hand may have dropped the guards
        // that keep the audit log append-only; put them back on every start.
        conn.execute_batch(audit::GUARDS)?;
        // The search index is derived data in its own file; it is set up
        // (or recreated) here and brought in step with the notes.
        search::attach(&conn, &index)?;
        let store = Self { conn: Mutex::new(conn) };
        store.repair_search_index()?;
        Ok(store)
    }

    pub fn schema_version(&self) -> Result<u32> {
        migrations::schema_version(&self.conn())
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock cannot leave SQLite inconsistent
        // (every write is a transaction), so a poisoned lock is still usable.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}
