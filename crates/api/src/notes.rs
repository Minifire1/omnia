//! Notes commands (M4): folders, notes, history, search and `.md` export.

use std::path::{Path, PathBuf};

use omnia_knowledge::{NEW_RESOURCE, NotesError, TRASH_RESOURCE, export_text, file_stem, folder_dir_name};
use omnia_security::{Action, Request, Subject as Actor, iso_utc};
use omnia_store::{FolderRow, IndexStatus, NoteRow, NoteSummaryRow, NoteVersionRow};
use serde::Serialize;
use ts_rs::TS;

use crate::{Api, ApiError, ErrorCode, create_new_file};

/// What `data.export` records as the resource for note exports. One
/// standing grant covers exporting any note, or all of them.
pub const NOTES_EXPORT_RESOURCE: &str = "notes";

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Folder {
    pub id: String,
    /// The folder it sits in, or null at the top.
    pub parent_id: Option<String>,
    pub name: String,
    pub created_at: String,
    /// How many notes (not in the trash) it holds directly.
    pub notes: u32,
    /// How many folders sit directly inside it.
    pub folders: u32,
}

/// A note without its text, for lists.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteSummary {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    #[ts(type = "number")]
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
    /// When it was moved to the trash; null if it is not there.
    pub trashed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Note {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    /// The note's Markdown text.
    pub body: String,
    /// Goes up by one on every save. A save names the revision it started
    /// from and is refused with `conflict` if the note has moved on.
    #[ts(type = "number")]
    pub revision: i64,
    pub created_at: String,
    pub updated_at: String,
    pub trashed_at: Option<String>,
}

/// One kept version, as listed in the history. The first one listed
/// equals the note as it is now.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteVersion {
    pub id: String,
    #[ts(type = "number")]
    pub revision: i64,
    pub title: String,
    /// When the first edit kept in this version was saved.
    pub started_at: String,
    /// When the last edit kept in this version was saved.
    pub saved_at: String,
    /// Length of the text in characters.
    pub chars: u32,
}

/// A version with its text, for the history preview.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteVersionText {
    pub id: String,
    pub note_id: String,
    #[ts(type = "number")]
    pub revision: i64,
    pub title: String,
    pub body: String,
    pub saved_at: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SearchHit {
    pub note: NoteSummary,
    /// Plain text around the first match, or the start of the note.
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SearchIndexStatus {
    pub notes: u32,
    pub indexed: u32,
    /// Every note is indexed at its latest text.
    pub in_step: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NotesExport {
    /// The file written, or the folder holding the files.
    pub path: String,
    pub notes: u32,
}

impl From<FolderRow> for Folder {
    fn from(f: FolderRow) -> Self {
        Self {
            id: f.id,
            parent_id: f.parent_id,
            name: f.name,
            created_at: iso_utc(f.created_at_ms),
            notes: f.notes,
            folders: f.folders,
        }
    }
}

impl From<NoteSummaryRow> for NoteSummary {
    fn from(n: NoteSummaryRow) -> Self {
        Self {
            id: n.id,
            folder_id: n.folder_id,
            title: n.title,
            revision: n.revision,
            created_at: iso_utc(n.created_at_ms),
            updated_at: iso_utc(n.updated_at_ms),
            trashed_at: n.trashed_at_ms.map(iso_utc),
        }
    }
}

impl From<NoteRow> for Note {
    fn from(n: NoteRow) -> Self {
        Self {
            id: n.id,
            folder_id: n.folder_id,
            title: n.title,
            body: n.body,
            revision: n.revision,
            created_at: iso_utc(n.created_at_ms),
            updated_at: iso_utc(n.updated_at_ms),
            trashed_at: n.trashed_at_ms.map(iso_utc),
        }
    }
}

impl From<&NoteVersionRow> for NoteVersion {
    fn from(v: &NoteVersionRow) -> Self {
        Self {
            id: v.id.clone(),
            revision: v.revision,
            title: v.title.clone(),
            started_at: iso_utc(v.started_at_ms),
            saved_at: iso_utc(v.saved_at_ms),
            chars: v.body.chars().count() as u32,
        }
    }
}

impl From<NoteVersionRow> for NoteVersionText {
    fn from(v: NoteVersionRow) -> Self {
        Self {
            id: v.id,
            note_id: v.note_id,
            revision: v.revision,
            title: v.title,
            body: v.body,
            saved_at: iso_utc(v.saved_at_ms),
        }
    }
}

impl From<IndexStatus> for SearchIndexStatus {
    fn from(s: IndexStatus) -> Self {
        Self { notes: s.notes, indexed: s.indexed, in_step: s.in_step }
    }
}

impl From<NotesError> for ApiError {
    fn from(err: NotesError) -> Self {
        let message = err.to_string();
        let code = match err {
            NotesError::Store(inner) => return inner.into(),
            NotesError::NotFound | NotesError::FolderNotFound | NotesError::VersionNotFound => ErrorCode::NotFound,
            NotesError::InTrash | NotesError::NotInTrash | NotesError::FolderTooDeep => ErrorCode::InvalidInput,
            NotesError::Conflict(_) => ErrorCode::Conflict,
            NotesError::NotAuthorized => ErrorCode::NotAllowed,
            NotesError::TitleTooLong
            | NotesError::BodyTooLong { .. }
            | NotesError::InvalidFolderName
            | NotesError::FolderExists
            | NotesError::FolderNotEmpty { .. } => ErrorCode::InvalidInput,
        };
        Self::new(code, message)
    }
}

fn io_error(err: std::io::Error) -> ApiError {
    omnia_security::SecurityError::from(err).into()
}

impl Api {
    /// `note.write` for the user: ordinary, so it is allowed and recorded.
    fn note_write(&self, resource: &str) -> Result<omnia_security::Permit, ApiError> {
        Ok(self.security.authorize(Request::new(Actor::User, Action::NoteWrite, resource))?)
    }

    pub fn folders(&self) -> Result<Vec<Folder>, ApiError> {
        Ok(self.notes.folders()?.into_iter().map(Into::into).collect())
    }

    /// A new folder, inside `parent_id` if given.
    pub fn create_folder(&self, parent_id: Option<&str>, name: &str) -> Result<Folder, ApiError> {
        let permit = self.note_write(NEW_RESOURCE)?;
        Ok(self.notes.create_folder(&permit, parent_id, name)?.into())
    }

    pub fn rename_folder(&self, folder_id: &str, name: &str) -> Result<Folder, ApiError> {
        self.notes.folder(folder_id)?;
        let permit = self.note_write(folder_id)?;
        Ok(self.notes.rename_folder(&permit, folder_id, name)?.into())
    }

    /// Deletes a folder with no notes or folders in it. Recorded in the
    /// audit log; never asks, because nothing is lost.
    pub fn delete_folder(&self, folder_id: &str) -> Result<(), ApiError> {
        self.notes.folder(folder_id)?;
        let permit = self.security.authorize(Request::new(Actor::User, Action::FolderDelete, folder_id))?;
        Ok(self.notes.delete_folder(&permit, folder_id)?)
    }

    /// Notes not in the trash, without their text, most recently changed first.
    pub fn notes(&self) -> Result<Vec<NoteSummary>, ApiError> {
        Ok(self.notes.notes()?.into_iter().map(Into::into).collect())
    }

    /// Notes in the trash, most recently trashed first.
    pub fn trashed_notes(&self) -> Result<Vec<NoteSummary>, ApiError> {
        Ok(self.notes.trash()?.into_iter().map(Into::into).collect())
    }

    pub fn note(&self, note_id: &str) -> Result<Note, ApiError> {
        Ok(self.notes.note(note_id)?.into())
    }

    /// A new empty note, in `folder_id` if given.
    pub fn create_note(&self, folder_id: Option<&str>, title: &str) -> Result<Note, ApiError> {
        let permit = self.note_write(NEW_RESOURCE)?;
        Ok(self.notes.create(&permit, folder_id, title, "")?.into())
    }

    /// Saves the note if it is still at `base_revision`; otherwise fails
    /// with `conflict` and writes nothing. A save that changes nothing is
    /// skipped without an audit row.
    pub fn save_note(&self, note_id: &str, base_revision: i64, title: &str, body: &str) -> Result<Note, ApiError> {
        if self.notes.is_unchanged(note_id, base_revision, title, body)? {
            return self.note(note_id);
        }
        let permit = self.note_write(note_id)?;
        Ok(self.notes.save(&permit, note_id, base_revision, title, body)?.into())
    }

    pub fn move_note(&self, note_id: &str, folder_id: Option<&str>) -> Result<Note, ApiError> {
        self.notes.note(note_id)?;
        let permit = self.note_write(note_id)?;
        Ok(self.notes.move_to(&permit, note_id, folder_id)?.into())
    }

    /// Moves a note to the trash. It can be restored from there; nothing is
    /// lost, so this does not ask.
    pub fn trash_note(&self, note_id: &str) -> Result<Note, ApiError> {
        self.notes.note(note_id)?;
        let permit = self.note_write(note_id)?;
        Ok(self.notes.move_to_trash(&permit, note_id)?.into())
    }

    /// Takes a note out of the trash.
    pub fn restore_note(&self, note_id: &str) -> Result<Note, ApiError> {
        self.notes.note(note_id)?;
        let permit = self.note_write(note_id)?;
        Ok(self.notes.restore_from_trash(&permit, note_id)?.into())
    }

    /// Deletes a note in the trash and its history for good. Sensitive: the
    /// first call returns `approval_required` unless a grant covers it.
    pub fn delete_note(&self, note_id: &str) -> Result<(), ApiError> {
        let note = self.notes.note(note_id)?;
        if note.trashed_at_ms.is_none() {
            return Err(NotesError::NotInTrash.into());
        }
        let permit =
            self.security.authorize(Request::new(Actor::User, Action::NoteDelete, note_id).summary(format!(
                "Delete the note \u{201c}{}\u{201d} and its whole history for good. This cannot be undone.",
                note.title
            )))?;
        Ok(self.notes.delete(&permit, note_id)?)
    }

    /// Deletes every note in the trash for good. Sensitive. Returns how
    /// many were deleted.
    pub fn empty_trash(&self) -> Result<u32, ApiError> {
        let count = self.notes.trash()?.len();
        if count == 0 {
            return Ok(0);
        }
        let permit = self.security.authorize(Request::new(Actor::User, Action::NoteDelete, TRASH_RESOURCE).summary(
            format!("Delete the {count} notes in the trash and their history for good. This cannot be undone."),
        ))?;
        Ok(self.notes.empty_trash(&permit)?)
    }

    pub fn note_history(&self, note_id: &str) -> Result<Vec<NoteVersion>, ApiError> {
        Ok(self.notes.history(note_id)?.iter().map(Into::into).collect())
    }

    pub fn note_version(&self, version_id: &str) -> Result<NoteVersionText, ApiError> {
        Ok(self.notes.version(version_id)?.into())
    }

    /// Makes an earlier version current; the replaced text stays in the history.
    pub fn restore_note_version(&self, note_id: &str, version_id: &str, base_revision: i64) -> Result<Note, ApiError> {
        self.notes.note(note_id)?;
        let permit = self.note_write(note_id)?;
        Ok(self.notes.restore(&permit, note_id, version_id, base_revision)?.into())
    }

    pub fn search_notes(&self, query: &str) -> Result<Vec<SearchHit>, ApiError> {
        Ok(self
            .notes
            .search(query)?
            .into_iter()
            .map(|hit| SearchHit { note: hit.note.into(), snippet: hit.snippet })
            .collect())
    }

    pub fn search_index_status(&self) -> Result<SearchIndexStatus, ApiError> {
        Ok(self.notes.index_status()?.into())
    }

    /// Rebuilds the search index from the notes in the database.
    pub fn rebuild_search_index(&self) -> Result<SearchIndexStatus, ApiError> {
        self.notes.rebuild_index()?;
        self.search_index_status()
    }

    /// Writes the note as a `.md` file in the data folder's `exports`
    /// folder. Sensitive: asks first. Never overwrites an existing file.
    pub fn export_note(&self, note_id: &str) -> Result<NotesExport, ApiError> {
        let note = self.notes.note(note_id)?;
        self.security.authorize(Request::new(Actor::User, Action::DataExport, NOTES_EXPORT_RESOURCE).summary(
            format!("Save the note \u{201c}{}\u{201d} as a Markdown file in OMNIA's data folder.", note.title),
        ))?;
        let dir = self.data_dir.exports_dir();
        std::fs::create_dir_all(&dir).map_err(io_error)?;
        let path = write_note(&dir, &note)?;
        tracing::info!(note = %note.id, "note exported");
        Ok(NotesExport { path: path.display().to_string(), notes: 1 })
    }

    /// Writes notes as `.md` files into a new folder in `exports`, keeping
    /// their folders as subfolders: every note, or with `folder_id` that
    /// folder and everything in it. Notes in the trash are left out.
    /// Sensitive: asks first.
    pub fn export_notes(&self, folder_id: Option<&str>) -> Result<NotesExport, ApiError> {
        let summary = match folder_id {
            Some(id) => format!(
                "Save the folder \u{201c}{}\u{201d} and every note in it as Markdown files in OMNIA's data folder.",
                self.notes.folder(id)?.name
            ),
            None => "Save every note as a Markdown file in a new folder in OMNIA's data folder.".to_owned(),
        };
        self.security
            .authorize(Request::new(Actor::User, Action::DataExport, NOTES_EXPORT_RESOURCE).summary(summary))?;
        let set = self.notes.export_set(folder_id)?;
        let exports = self.data_dir.exports_dir();
        std::fs::create_dir_all(&exports).map_err(io_error)?;
        let stamp = iso_utc(self.security.now_ms()).replace([':', '.'], "-");
        let root = create_new_dir(&exports, &format!("notes-{stamp}"))?;
        for (folders, note) in &set {
            let mut dir = root.clone();
            for name in folders {
                dir.push(folder_dir_name(name));
            }
            std::fs::create_dir_all(&dir).map_err(io_error)?;
            write_note(&dir, note)?;
        }
        tracing::info!(notes = set.len(), "notes exported");
        Ok(NotesExport { path: root.display().to_string(), notes: set.len() as u32 })
    }
}

fn write_note(dir: &Path, note: &NoteRow) -> Result<PathBuf, ApiError> {
    let (path, mut file) = create_new_file(dir, &file_stem(&note.title), "md")?;
    std::io::Write::write_all(&mut file, export_text(note).as_bytes()).map_err(io_error)?;
    Ok(path)
}

/// Creates `<stem>` in `dir`, or `<stem>-2` and so on if it exists.
fn create_new_dir(dir: &Path, stem: &str) -> Result<PathBuf, ApiError> {
    for n in 1..1000 {
        let path = dir.join(if n == 1 { stem.to_owned() } else { format!("{stem}-{n}") });
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error(e)),
        }
    }
    Err(ApiError::new(ErrorCode::Storage, "Could not find a free folder name for the export."))
}
