//! Notes, their folders and their version history. The knowledge domain
//! owns the rules (titles, limits, when a save starts a new version); this
//! module reads and writes rows, and keeps the search index in step in the
//! same call.

use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::search;
use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    pub id: String,
    /// The folder it sits in, or `None` at the top.
    pub parent_id: Option<String>,
    pub name: String,
    pub created_at_ms: i64,
    /// How many notes (not in the trash) the folder holds directly.
    pub notes: u32,
    /// How many folders sit directly inside it.
    pub folders: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRow {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    /// The note's Markdown text.
    pub body: String,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    /// When the note was moved to the trash, if it is there.
    pub trashed_at_ms: Option<i64>,
}

/// A note without its text, for lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteSummaryRow {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    pub revision: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub trashed_at_ms: Option<i64>,
}

/// One kept version of a note. The newest one always equals the note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteVersionRow {
    pub id: String,
    pub note_id: String,
    pub revision: i64,
    pub title: String,
    pub body: String,
    /// When the first save folded into this version happened.
    pub started_at_ms: i64,
    /// When the last save folded into this version happened.
    pub saved_at_ms: i64,
}

/// What a save asks for.
#[derive(Debug, Clone, Copy)]
pub struct SaveNote<'a> {
    pub id: &'a str,
    /// The revision the editor started from. The save only happens if the
    /// note is still at this revision.
    pub base_revision: i64,
    pub title: &'a str,
    pub body: &'a str,
    pub now_ms: i64,
    /// The id for a new version, if one is started.
    pub version_id: &'a str,
    /// Fold the save into the newest version if that version started at or
    /// after this time; otherwise start a new version. `i64::MAX` always
    /// starts one.
    pub fold_since_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveOutcome {
    Saved(NoteRow),
    /// The note moved on since `base_revision`; nothing was written. Holds
    /// the note as it is now.
    Conflict(NoteRow),
    NotFound,
}

pub(crate) const NOTE_COLUMNS: &str =
    "id, folder_id, title, body, revision, created_at_ms, updated_at_ms, trashed_at_ms";
const SUMMARY_COLUMNS: &str = "id, folder_id, title, revision, created_at_ms, updated_at_ms, trashed_at_ms";
const FOLDER_SELECT: &str = "SELECT f.id, f.parent_id, f.name, f.created_at_ms,
        (SELECT count(*) FROM notes n WHERE n.folder_id = f.id AND n.trashed_at_ms IS NULL),
        (SELECT count(*) FROM folders c WHERE c.parent_id = f.id)
     FROM folders f";
const VERSION_COLUMNS: &str = "id, note_id, revision, title, body, started_at_ms, saved_at_ms";

/// Reads [`NOTE_COLUMNS`] starting at column `at`.
pub(crate) fn note_at(row: &Row<'_>, at: usize) -> rusqlite::Result<NoteRow> {
    Ok(NoteRow {
        id: row.get(at)?,
        folder_id: row.get(at + 1)?,
        title: row.get(at + 2)?,
        body: row.get(at + 3)?,
        revision: row.get(at + 4)?,
        created_at_ms: row.get(at + 5)?,
        updated_at_ms: row.get(at + 6)?,
        trashed_at_ms: row.get(at + 7)?,
    })
}

fn note_row(row: &Row<'_>) -> rusqlite::Result<NoteRow> {
    note_at(row, 0)
}

fn folder_row(row: &Row<'_>) -> rusqlite::Result<FolderRow> {
    Ok(FolderRow {
        id: row.get(0)?,
        parent_id: row.get(1)?,
        name: row.get(2)?,
        created_at_ms: row.get(3)?,
        notes: row.get(4)?,
        folders: row.get(5)?,
    })
}

fn summary_row(row: &Row<'_>) -> rusqlite::Result<NoteSummaryRow> {
    Ok(NoteSummaryRow {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        title: row.get(2)?,
        revision: row.get(3)?,
        created_at_ms: row.get(4)?,
        updated_at_ms: row.get(5)?,
        trashed_at_ms: row.get(6)?,
    })
}

fn version_row(row: &Row<'_>) -> rusqlite::Result<NoteVersionRow> {
    Ok(NoteVersionRow {
        id: row.get(0)?,
        note_id: row.get(1)?,
        revision: row.get(2)?,
        title: row.get(3)?,
        body: row.get(4)?,
        started_at_ms: row.get(5)?,
        saved_at_ms: row.get(6)?,
    })
}

fn note_in(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<Option<(i64, NoteRow)>> {
    tx.query_row(&format!("SELECT num, {NOTE_COLUMNS} FROM notes WHERE id = ?1"), [id], |row| {
        Ok((row.get(0)?, note_at(row, 1)?))
    })
    .optional()
}

impl Store {
    // ---- Folders ----

    pub fn create_folder(&self, id: &str, parent_id: Option<&str>, name: &str, now_ms: i64) -> Result<FolderRow> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO folders (id, parent_id, name, created_at_ms) VALUES (?1, ?2, ?3, ?4)",
            params![id, parent_id, name, now_ms],
        )?;
        Ok(conn.query_row(&format!("{FOLDER_SELECT} WHERE f.id = ?1"), [id], folder_row)?)
    }

    /// Every folder by name, each with how many notes and folders it holds.
    pub fn folders(&self) -> Result<Vec<FolderRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("{FOLDER_SELECT} ORDER BY f.name COLLATE NOCASE, f.created_at_ms"))?;
        let rows = stmt.query_map([], folder_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn folder(&self, id: &str) -> Result<Option<FolderRow>> {
        Ok(self.conn().query_row(&format!("{FOLDER_SELECT} WHERE f.id = ?1"), [id], folder_row).optional()?)
    }

    /// Returns false if the folder does not exist.
    pub fn rename_folder(&self, id: &str, name: &str) -> Result<bool> {
        Ok(self.conn().execute("UPDATE folders SET name = ?2 WHERE id = ?1", params![id, name])? > 0)
    }

    /// Deletes a folder. Notes in the trash that came from it lose their
    /// folder (restoring them puts them outside any folder). Returns false if
    /// it does not exist. A folder that still holds notes or folders is
    /// refused by the foreign keys.
    pub fn delete_folder(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("UPDATE notes SET folder_id = NULL WHERE folder_id = ?1 AND trashed_at_ms IS NOT NULL", [id])?;
        let deleted = tx.execute("DELETE FROM folders WHERE id = ?1", [id])? > 0;
        tx.commit()?;
        Ok(deleted)
    }

    // ---- Notes ----

    /// Creates a note at revision 1 with its first version, and indexes it.
    pub fn create_note(&self, note: &NoteRow, version_id: &str) -> Result<NoteRow> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO notes (id, folder_id, title, body, revision, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, 1, ?5, ?5)",
            params![note.id, note.folder_id, note.title, note.body, note.created_at_ms],
        )?;
        let num = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO note_versions (id, note_id, revision, title, body, started_at_ms, saved_at_ms)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, ?5)",
            params![version_id, note.id, note.title, note.body, note.created_at_ms],
        )?;
        search::index_note(&tx, num, 1, &note.title, &note.body)?;
        let (_, row) = note_in(&tx, &note.id)?.expect("just inserted");
        tx.commit()?;
        Ok(row)
    }

    pub fn note(&self, id: &str) -> Result<Option<NoteRow>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {NOTE_COLUMNS} FROM notes WHERE id = ?1"), [id], note_row)
            .optional()?)
    }

    /// Notes without their text, most recently changed first: the ones in
    /// the trash with `trashed`, the others without.
    pub fn note_summaries(&self, trashed: bool) -> Result<Vec<NoteSummaryRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {SUMMARY_COLUMNS} FROM notes WHERE (trashed_at_ms IS NOT NULL) = ?1
             ORDER BY coalesce(trashed_at_ms, updated_at_ms) DESC, num DESC"
        ))?;
        let rows = stmt.query_map([trashed], summary_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every note not in the trash, with its text, in folder then title
    /// order (for export).
    pub fn all_notes(&self) -> Result<Vec<NoteRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {NOTE_COLUMNS} FROM notes WHERE trashed_at_ms IS NULL ORDER BY folder_id, title COLLATE NOCASE, num"
        ))?;
        let rows = stmt.query_map([], note_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Saves new text if the note is still at `base_revision`, keeps the
    /// history and updates the search index, all in one transaction.
    pub fn save_note(&self, save: SaveNote<'_>) -> Result<SaveOutcome> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some((num, current)) = note_in(&tx, save.id)? else {
            return Ok(SaveOutcome::NotFound);
        };
        if current.revision != save.base_revision {
            return Ok(SaveOutcome::Conflict(current));
        }
        let revision = current.revision + 1;
        tx.execute(
            "UPDATE notes SET title = ?2, body = ?3, revision = ?4, updated_at_ms = ?5 WHERE id = ?1",
            params![save.id, save.title, save.body, revision, save.now_ms],
        )?;
        let newest: Option<(String, i64)> = tx
            .query_row(
                "SELECT id, started_at_ms FROM note_versions WHERE note_id = ?1
                 ORDER BY saved_at_ms DESC, rowid DESC LIMIT 1",
                [save.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match newest {
            Some((version, started_at)) if started_at >= save.fold_since_ms => {
                tx.execute(
                    "UPDATE note_versions SET revision = ?2, title = ?3, body = ?4, saved_at_ms = ?5 WHERE id = ?1",
                    params![version, revision, save.title, save.body, save.now_ms],
                )?;
            }
            _ => {
                tx.execute(
                    "INSERT INTO note_versions (id, note_id, revision, title, body, started_at_ms, saved_at_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    params![save.version_id, save.id, revision, save.title, save.body, save.now_ms],
                )?;
            }
        }
        search::index_note(&tx, num, revision, save.title, save.body)?;
        let (_, row) = note_in(&tx, save.id)?.expect("just updated");
        tx.commit()?;
        Ok(SaveOutcome::Saved(row))
    }

    /// Moves a note to a folder (or out of every folder). This is not an
    /// edit of its text, so the revision stays the same. Returns false if
    /// the note does not exist.
    pub fn move_note(&self, id: &str, folder_id: Option<&str>) -> Result<bool> {
        Ok(self.conn().execute("UPDATE notes SET folder_id = ?2 WHERE id = ?1", params![id, folder_id])? > 0)
    }

    /// Moves a note into the trash (`Some(time)`) or back out (`None`).
    /// Returns false if the note does not exist.
    pub fn set_note_trashed(&self, id: &str, trashed_at_ms: Option<i64>) -> Result<bool> {
        Ok(self.conn().execute("UPDATE notes SET trashed_at_ms = ?2 WHERE id = ?1", params![id, trashed_at_ms])? > 0)
    }

    /// Deletes a note, its history and its search entry for good. Returns
    /// false if it does not exist.
    pub fn delete_note(&self, id: &str) -> Result<bool> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let Some((num, _)) = note_in(&tx, id)? else {
            return Ok(false);
        };
        tx.execute("DELETE FROM notes WHERE id = ?1", [id])?;
        search::unindex_note(&tx, num)?;
        tx.commit()?;
        Ok(true)
    }

    /// The note's versions, newest first.
    pub fn note_versions(&self, note_id: &str) -> Result<Vec<NoteVersionRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {VERSION_COLUMNS} FROM note_versions WHERE note_id = ?1 ORDER BY saved_at_ms DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map([note_id], version_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn note_version(&self, id: &str) -> Result<Option<NoteVersionRow>> {
        Ok(self
            .conn()
            .query_row(&format!("SELECT {VERSION_COLUMNS} FROM note_versions WHERE id = ?1"), [id], version_row)
            .optional()?)
    }
}
