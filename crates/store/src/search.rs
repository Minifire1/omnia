//! The full-text search index (decision D2): a contentless SQLite FTS5 table
//! in a separate file, `index.db`, next to the main database.
//!
//! The index holds no copy of the text, only the tokens, keyed by each
//! note's stable `num`. It is derived data: it is never backed up or synced,
//! and it can always be rebuilt from `omnia.db`. The store attaches it to
//! its own connection, so every note write updates the index through the
//! same single writer. If the file is missing, damaged or from another
//! index format, it is recreated and refilled when OMNIA starts.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, params};

use crate::notes::{NOTE_COLUMNS, NoteRow, note_at};
use crate::{Result, Store};

/// Bumped when the index layout or tokenizer changes; a mismatch rebuilds it.
const FORMAT: &str = "notes-fts5-v1";

/// Where the index lives.
pub(crate) enum IndexLocation {
    File(PathBuf),
    Memory,
}

/// `unicode61` with diacritics folded, so "perche" finds "perché".
/// `contentless_delete` lets a row be removed without its original text.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS search.meta (
        key   TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL
    ) STRICT;
    CREATE VIRTUAL TABLE IF NOT EXISTS search.notes_fts USING fts5 (
        title, body,
        content = '', contentless_delete = 1,
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TABLE IF NOT EXISTS search.notes_indexed (
        num      INTEGER PRIMARY KEY NOT NULL,
        revision INTEGER NOT NULL
    ) STRICT;";

const DROP: &str = "
    DROP TABLE IF EXISTS search.notes_fts;
    DROP TABLE IF EXISTS search.notes_indexed;
    DROP TABLE IF EXISTS search.meta;";

/// The search index's state, for Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexStatus {
    pub notes: u32,
    pub indexed: u32,
    /// Every note is indexed at its current revision and nothing else is.
    pub in_step: bool,
}

/// A note (not in the trash) that matched a search, best match first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRow {
    pub note: NoteRow,
}

/// Attaches the index as schema `search`, recreating the file once if it
/// cannot be opened or set up.
pub(crate) fn attach(conn: &Connection, location: &IndexLocation) -> Result<()> {
    match location {
        IndexLocation::Memory => {
            conn.execute("ATTACH DATABASE ':memory:' AS search", [])?;
            prepare(conn)?;
        }
        IndexLocation::File(path) => {
            if let Err(err) = attach_file(conn, path) {
                tracing::warn!(error = %err, "search index unusable, recreating it");
                let _ = conn.execute("DETACH DATABASE search", []);
                remove_index_files(path);
                attach_file(conn, path)?;
            }
        }
    }
    Ok(())
}

fn attach_file(conn: &Connection, path: &Path) -> rusqlite::Result<()> {
    let name = path.to_str().ok_or_else(|| rusqlite::Error::InvalidPath(path.to_owned()))?;
    conn.execute("ATTACH DATABASE ?1 AS search", [name])?;
    conn.pragma_update(Some("search"), "journal_mode", "WAL")?;
    let ok: String = conn.query_row("PRAGMA search.quick_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(rusqlite::Error::InvalidQuery);
    }
    prepare(conn)
}

fn remove_index_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(file));
    }
}

/// Creates the tables, or replaces them if they are from another format.
fn prepare(conn: &Connection) -> rusqlite::Result<()> {
    let has_meta: bool = conn.query_row(
        "SELECT count(*) > 0 FROM search.sqlite_schema WHERE type = 'table' AND name = 'meta'",
        [],
        |r| r.get(0),
    )?;
    let format: Option<String> = if has_meta {
        rusqlite::OptionalExtension::optional(conn.query_row(
            "SELECT value FROM search.meta WHERE key = 'format'",
            [],
            |r| r.get(0),
        ))?
    } else {
        None
    };
    if format.as_deref() != Some(FORMAT) {
        conn.execute_batch(DROP)?;
        conn.execute_batch(SCHEMA)?;
        conn.execute("INSERT INTO search.meta (key, value) VALUES ('format', ?1)", [FORMAT])?;
    }
    Ok(())
}

pub(crate) fn index_note(
    tx: &Transaction<'_>,
    num: i64,
    revision: i64,
    title: &str,
    body: &str,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM search.notes_fts WHERE rowid = ?1", [num])?;
    tx.execute("INSERT INTO search.notes_fts (rowid, title, body) VALUES (?1, ?2, ?3)", params![num, title, body])?;
    tx.execute(
        "INSERT INTO search.notes_indexed (num, revision) VALUES (?1, ?2)
         ON CONFLICT (num) DO UPDATE SET revision = excluded.revision",
        params![num, revision],
    )?;
    Ok(())
}

pub(crate) fn unindex_note(tx: &Transaction<'_>, num: i64) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM search.notes_fts WHERE rowid = ?1", [num])?;
    tx.execute("DELETE FROM search.notes_indexed WHERE num = ?1", [num])?;
    Ok(())
}

/// Turns what the user typed into an FTS5 query that cannot be a syntax
/// error: every word is quoted (so `AND`, `-` or `"` mean nothing special),
/// all words must match, and each may be the start of a longer word.
/// Returns `None` when nothing searchable is left.
pub fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .take(16)
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")))
        .collect();
    if terms.is_empty() { None } else { Some(terms.join(" ")) }
}

impl Store {
    /// Notes matching `query`, best first. A match in the title counts more
    /// than one in the text.
    pub fn search_notes(&self, query: &str, limit: u32) -> Result<Vec<SearchRow>> {
        let Some(fts) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {} FROM search.notes_fts JOIN notes n ON n.num = notes_fts.rowid
             WHERE notes_fts MATCH ?1 AND n.trashed_at_ms IS NULL
             ORDER BY bm25(notes_fts, 8.0, 1.0), n.updated_at_ms DESC
             LIMIT ?2",
            NOTE_COLUMNS.split(", ").map(|c| format!("n.{c}")).collect::<Vec<_>>().join(", ")
        ))?;
        let rows = stmt.query_map(params![fts, limit], |row| Ok(SearchRow { note: note_at(row, 0)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn search_index_status(&self) -> Result<IndexStatus> {
        let conn = self.conn();
        Ok(conn.query_row(
            "SELECT
                (SELECT count(*) FROM notes),
                (SELECT count(*) FROM search.notes_indexed),
                (SELECT count(*) FROM notes n LEFT JOIN search.notes_indexed i ON i.num = n.num
                 WHERE i.revision IS NOT n.revision)
              + (SELECT count(*) FROM search.notes_indexed i LEFT JOIN notes n ON n.num = i.num
                 WHERE n.num IS NULL)",
            [],
            |r| Ok(IndexStatus { notes: r.get(0)?, indexed: r.get(1)?, in_step: r.get::<_, i64>(2)? == 0 }),
        )?)
    }

    /// Throws the index away and fills it again from the notes. Returns how
    /// many notes were indexed.
    pub fn rebuild_search_index(&self) -> Result<u32> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO search.notes_fts (notes_fts) VALUES ('delete-all')", [])?;
        tx.execute("DELETE FROM search.notes_indexed", [])?;
        let notes: Vec<(i64, i64, String, String)> = {
            let mut stmt = tx.prepare("SELECT num, revision, title, body FROM notes")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (num, revision, title, body) in &notes {
            tx.execute(
                "INSERT INTO search.notes_fts (rowid, title, body) VALUES (?1, ?2, ?3)",
                params![num, title, body],
            )?;
            tx.execute("INSERT INTO search.notes_indexed (num, revision) VALUES (?1, ?2)", params![num, revision])?;
        }
        tx.commit()?;
        Ok(notes.len() as u32)
    }

    /// Rebuilds the index if it is not in step with the notes, for example
    /// after a crash between the two files or a deleted `index.db`.
    pub(crate) fn repair_search_index(&self) -> Result<()> {
        let status = self.search_index_status()?;
        if !status.in_step {
            let indexed = self.rebuild_search_index()?;
            tracing::info!(indexed, "search index rebuilt");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn queries_are_quoted_prefix_terms() {
        assert_eq!(fts_query("  hello   world "), Some("\"hello\"* \"world\"*".into()));
        assert_eq!(fts_query("say \"hi\" AND -x"), Some("\"say\"* \"\"\"hi\"\"\"* \"AND\"* \"-x\"*".into()));
        assert_eq!(fts_query("- * \" "), None);
        assert_eq!(fts_query(""), None);
    }
}
