//! Domain layer: Markdown notes.
//!
//! A note is a title and its Markdown text, kept in SQLite with a version
//! history (decision D3: the CRDT form arrives with sync). [`Notes`] owns the
//! rules: what a valid title, text and folder name are, when a save starts a
//! new version, that a save never overwrites text newer than the one the
//! editor started from, and that every write and delete needs a permit from
//! `omnia-security`. Deleting goes through the trash. Note titles and text
//! are never logged.

mod export;
mod snippet;

use std::sync::Arc;

use omnia_security::{Action, Clock, Permit};
use omnia_store::{
    FolderRow, IndexStatus, NoteRow, NoteSummaryRow, NoteVersionRow, SaveNote, SaveOutcome, Store, StoreError,
};

pub use export::{export_text, file_stem, folder_dir_name};
pub use snippet::snippet;

/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 200;
/// Largest note text, in bytes (UTF-8). Far beyond any hand-written note;
/// it only stops a runaway paste from bloating the database.
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Longest folder name, in characters.
pub const MAX_FOLDER_NAME_CHARS: usize = 80;
/// Saves made within this long of a version's first save are folded into
/// it, so typing does not create a version per keystroke.
pub const VERSION_WINDOW_MS: i64 = 10 * 60 * 1000;
/// Most search results returned.
pub const SEARCH_LIMIT: u32 = 50;
/// How deep folders may nest (a top-level folder is level 1).
pub const MAX_FOLDER_DEPTH: usize = 8;
/// The resource a `note.write` permit names when creating a note or folder.
pub const NEW_RESOURCE: &str = "notes";
/// The resource a `note.delete` permit names when emptying the trash.
pub const TRASH_RESOURCE: &str = "trash";
/// The title a note gets when none is given.
pub const UNTITLED: &str = "Untitled";

#[derive(Debug, thiserror::Error)]
pub enum NotesError {
    #[error("This note no longer exists.")]
    NotFound,
    #[error("This folder no longer exists.")]
    FolderNotFound,
    #[error("This version of the note no longer exists.")]
    VersionNotFound,
    #[error("This note is in the trash. Restore it first.")]
    InTrash,
    #[error("Only a note in the trash can be deleted for good. Move it to the trash first.")]
    NotInTrash,
    #[error("A title can be at most {MAX_TITLE_CHARS} characters.")]
    TitleTooLong,
    #[error("The note is too long ({bytes} bytes; the limit is {MAX_BODY_BYTES}).")]
    BodyTooLong { bytes: usize },
    #[error("A folder name needs at least one character and at most {MAX_FOLDER_NAME_CHARS}.")]
    InvalidFolderName,
    #[error("There is already a folder with that name here.")]
    FolderExists,
    #[error("Folders can be at most {MAX_FOLDER_DEPTH} levels deep.")]
    FolderTooDeep,
    #[error("The folder still holds {notes} notes and {folders} folders. Move or delete them first.")]
    FolderNotEmpty { notes: u32, folders: u32 },
    /// The note was saved from somewhere else since the editor loaded it.
    /// Nothing was written; the note as it is now is attached.
    #[error("This note was changed somewhere else since you opened it (it is now at revision {}).", .0.revision)]
    Conflict(Box<NoteRow>),
    /// The caller's permit does not cover this action. A bug in the caller,
    /// never something the user can cause.
    #[error("This action was not authorized.")]
    NotAuthorized,
    #[error(transparent)]
    Store(#[from] StoreError),
}

pub type Result<T> = std::result::Result<T, NotesError>;

/// A note that matched a search, with a short piece of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub note: NoteSummaryRow,
    /// Plain text around the first match (or the start of the note).
    pub snippet: String,
}

pub struct Notes {
    store: Arc<Store>,
    clock: Clock,
}

fn require(permit: &Permit, action: Action, resource: &str) -> Result<()> {
    if permit.covers(action, resource) { Ok(()) } else { Err(NotesError::NotAuthorized) }
}

fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

fn summary(note: &NoteRow) -> NoteSummaryRow {
    NoteSummaryRow {
        id: note.id.clone(),
        folder_id: note.folder_id.clone(),
        title: note.title.clone(),
        revision: note.revision,
        created_at_ms: note.created_at_ms,
        updated_at_ms: note.updated_at_ms,
        trashed_at_ms: note.trashed_at_ms,
    }
}

/// An empty or blank title becomes [`UNTITLED`].
fn clean_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(NotesError::TitleTooLong);
    }
    Ok(if title.is_empty() { UNTITLED.to_owned() } else { title.to_owned() })
}

fn check_body(body: &str) -> Result<()> {
    if body.len() > MAX_BODY_BYTES { Err(NotesError::BodyTooLong { bytes: body.len() }) } else { Ok(()) }
}

impl Notes {
    pub fn new(store: Arc<Store>, clock: Clock) -> Self {
        Self { store, clock }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    // ---- Folders ----

    /// Every folder, by name. Each one names its parent.
    pub fn folders(&self) -> Result<Vec<FolderRow>> {
        Ok(self.store.folders()?)
    }

    pub fn folder(&self, id: &str) -> Result<FolderRow> {
        self.store.folder(id)?.ok_or(NotesError::FolderNotFound)
    }

    /// The folder and the ones it sits in, from the top down.
    pub fn folder_path(&self, id: &str) -> Result<Vec<FolderRow>> {
        let all = self.store.folders()?;
        let mut path = Vec::new();
        let mut next = Some(id.to_owned());
        while let Some(id) = next {
            let folder = all.iter().find(|f| f.id == id).ok_or(NotesError::FolderNotFound)?.clone();
            next = folder.parent_id.clone();
            path.insert(0, folder);
            if path.len() > all.len() {
                break; // a loop cannot be stored, but never spin on one
            }
        }
        Ok(path)
    }

    fn clean_folder_name(&self, name: &str, parent: Option<&str>, except: Option<&str>) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_FOLDER_NAME_CHARS || name.chars().any(char::is_control) {
            return Err(NotesError::InvalidFolderName);
        }
        let taken = self.store.folders()?.iter().any(|f| {
            f.parent_id.as_deref() == parent
                && Some(f.id.as_str()) != except
                && f.name.to_lowercase() == name.to_lowercase()
        });
        if taken {
            return Err(NotesError::FolderExists);
        }
        Ok(name.to_owned())
    }

    /// A new folder, inside `parent_id` if given. Needs a `note.write`
    /// permit for [`NEW_RESOURCE`].
    pub fn create_folder(&self, permit: &Permit, parent_id: Option<&str>, name: &str) -> Result<FolderRow> {
        require(permit, Action::NoteWrite, NEW_RESOURCE)?;
        if let Some(parent) = parent_id
            && self.folder_path(parent)?.len() >= MAX_FOLDER_DEPTH
        {
            return Err(NotesError::FolderTooDeep);
        }
        let name = self.clean_folder_name(name, parent_id, None)?;
        let folder = self.store.create_folder(&new_id(), parent_id, &name, self.now())?;
        tracing::info!(folder = %folder.id, "folder created");
        Ok(folder)
    }

    /// Needs a `note.write` permit for the folder.
    pub fn rename_folder(&self, permit: &Permit, id: &str, name: &str) -> Result<FolderRow> {
        require(permit, Action::NoteWrite, id)?;
        let folder = self.folder(id)?;
        let name = self.clean_folder_name(name, folder.parent_id.as_deref(), Some(id))?;
        if !self.store.rename_folder(id, &name)? {
            return Err(NotesError::FolderNotFound);
        }
        self.folder(id)
    }

    /// Deletes a folder that holds no notes and no folders. Notes from it
    /// that are in the trash are restored outside any folder. Needs a
    /// `folder.delete` permit for it.
    pub fn delete_folder(&self, permit: &Permit, id: &str) -> Result<()> {
        require(permit, Action::FolderDelete, id)?;
        let folder = self.folder(id)?;
        if folder.notes > 0 || folder.folders > 0 {
            return Err(NotesError::FolderNotEmpty { notes: folder.notes, folders: folder.folders });
        }
        if !self.store.delete_folder(id)? {
            return Err(NotesError::FolderNotFound);
        }
        tracing::info!(folder = %id, "folder deleted");
        Ok(())
    }

    // ---- Notes ----

    /// Notes not in the trash, without their text, most recently changed first.
    pub fn notes(&self) -> Result<Vec<NoteSummaryRow>> {
        Ok(self.store.note_summaries(false)?)
    }

    /// Notes in the trash, most recently trashed first.
    pub fn trash(&self) -> Result<Vec<NoteSummaryRow>> {
        Ok(self.store.note_summaries(true)?)
    }

    pub fn note(&self, id: &str) -> Result<NoteRow> {
        self.store.note(id)?.ok_or(NotesError::NotFound)
    }

    fn live_note(&self, id: &str) -> Result<NoteRow> {
        let note = self.note(id)?;
        if note.trashed_at_ms.is_some() { Err(NotesError::InTrash) } else { Ok(note) }
    }

    /// A new note, empty unless `body` is given, in `folder_id` if set.
    /// Needs a `note.write` permit for [`NEW_RESOURCE`].
    pub fn create(&self, permit: &Permit, folder_id: Option<&str>, title: &str, body: &str) -> Result<NoteRow> {
        require(permit, Action::NoteWrite, NEW_RESOURCE)?;
        let title = clean_title(title)?;
        check_body(body)?;
        if let Some(folder) = folder_id {
            self.folder(folder)?;
        }
        let now = self.now();
        let note = NoteRow {
            id: new_id(),
            folder_id: folder_id.map(str::to_owned),
            title,
            body: body.to_owned(),
            revision: 1,
            created_at_ms: now,
            updated_at_ms: now,
            trashed_at_ms: None,
        };
        let note = self.store.create_note(&note, &new_id())?;
        tracing::info!(note = %note.id, "note created");
        Ok(note)
    }

    /// Whether saving this title and text would change the note. A save
    /// that changes nothing is skipped (and needs no permit).
    pub fn is_unchanged(&self, id: &str, base_revision: i64, title: &str, body: &str) -> Result<bool> {
        let current = self.live_note(id)?;
        let title = clean_title(title)?;
        Ok(current.revision == base_revision && current.title == title && current.body == body)
    }

    /// Saves the title and text if the note is still at `base_revision`.
    /// Otherwise nothing is written and [`NotesError::Conflict`] carries the
    /// note as it is now. Needs a `note.write` permit for the note.
    pub fn save(&self, permit: &Permit, id: &str, base_revision: i64, title: &str, body: &str) -> Result<NoteRow> {
        require(permit, Action::NoteWrite, id)?;
        let title = clean_title(title)?;
        check_body(body)?;
        let current = self.live_note(id)?;
        if current.revision == base_revision && current.title == title && current.body == body {
            return Ok(current);
        }
        let now = self.now();
        self.write(id, base_revision, &title, body, now, now.saturating_sub(VERSION_WINDOW_MS))
    }

    fn write(&self, id: &str, base: i64, title: &str, body: &str, now: i64, fold_since: i64) -> Result<NoteRow> {
        let version_id = new_id();
        let save = SaveNote {
            id,
            base_revision: base,
            title,
            body,
            now_ms: now,
            version_id: &version_id,
            fold_since_ms: fold_since,
        };
        match self.store.save_note(save)? {
            SaveOutcome::Saved(note) => {
                tracing::debug!(note = %id, revision = note.revision, "note saved");
                Ok(note)
            }
            SaveOutcome::Conflict(current) => {
                tracing::info!(note = %id, base, current = current.revision, "save refused: newer revision exists");
                Err(NotesError::Conflict(Box::new(current)))
            }
            SaveOutcome::NotFound => Err(NotesError::NotFound),
        }
    }

    /// Makes an earlier version the current text. The text it replaces stays
    /// in the history, so a restore can itself be undone. Like a save, it
    /// only happens if the note is still at `base_revision`, and needs a
    /// `note.write` permit for the note.
    pub fn restore(&self, permit: &Permit, id: &str, version_id: &str, base_revision: i64) -> Result<NoteRow> {
        require(permit, Action::NoteWrite, id)?;
        self.live_note(id)?;
        let version = self.version(version_id)?;
        if version.note_id != id {
            return Err(NotesError::VersionNotFound);
        }
        let note = self.write(id, base_revision, &version.title, &version.body, self.now(), i64::MAX)?;
        tracing::info!(note = %id, version = %version_id, "version restored");
        Ok(note)
    }

    /// Moves a note into a folder, or out of every folder with `None`.
    /// Needs a `note.write` permit for the note.
    pub fn move_to(&self, permit: &Permit, id: &str, folder_id: Option<&str>) -> Result<NoteRow> {
        require(permit, Action::NoteWrite, id)?;
        self.live_note(id)?;
        if let Some(folder) = folder_id {
            self.folder(folder)?;
        }
        if !self.store.move_note(id, folder_id)? {
            return Err(NotesError::NotFound);
        }
        self.note(id)
    }

    /// Moves a note to the trash, where it can be restored from. Needs a
    /// `note.write` permit for the note.
    pub fn move_to_trash(&self, permit: &Permit, id: &str) -> Result<NoteRow> {
        require(permit, Action::NoteWrite, id)?;
        self.live_note(id)?;
        self.store.set_note_trashed(id, Some(self.now()))?;
        tracing::info!(note = %id, "note moved to the trash");
        self.note(id)
    }

    /// Takes a note out of the trash. If its folder was deleted meanwhile
    /// it comes back outside any folder. Needs a `note.write` permit.
    pub fn restore_from_trash(&self, permit: &Permit, id: &str) -> Result<NoteRow> {
        require(permit, Action::NoteWrite, id)?;
        if self.note(id)?.trashed_at_ms.is_none() {
            return Err(NotesError::NotInTrash);
        }
        self.store.set_note_trashed(id, None)?;
        tracing::info!(note = %id, "note restored from the trash");
        self.note(id)
    }

    /// Deletes a note in the trash, with its history, for good. Needs a
    /// `note.delete` permit for it.
    pub fn delete(&self, permit: &Permit, id: &str) -> Result<()> {
        require(permit, Action::NoteDelete, id)?;
        if self.note(id)?.trashed_at_ms.is_none() {
            return Err(NotesError::NotInTrash);
        }
        if !self.store.delete_note(id)? {
            return Err(NotesError::NotFound);
        }
        tracing::info!(note = %id, "note deleted");
        Ok(())
    }

    /// Deletes every note in the trash for good. Needs a `note.delete`
    /// permit for [`TRASH_RESOURCE`]. Returns how many were deleted.
    pub fn empty_trash(&self, permit: &Permit) -> Result<u32> {
        require(permit, Action::NoteDelete, TRASH_RESOURCE)?;
        let mut deleted = 0;
        for note in self.trash()? {
            if self.store.delete_note(&note.id)? {
                deleted += 1;
            }
        }
        tracing::info!(deleted, "trash emptied");
        Ok(deleted)
    }

    /// The note's versions, newest first. The newest equals the note.
    pub fn history(&self, id: &str) -> Result<Vec<NoteVersionRow>> {
        self.note(id)?;
        Ok(self.store.note_versions(id)?)
    }

    pub fn version(&self, version_id: &str) -> Result<NoteVersionRow> {
        self.store.note_version(version_id)?.ok_or(NotesError::VersionNotFound)
    }

    // ---- Search ----

    /// Notes (not in the trash) matching every word of `query`, each word
    /// possibly the start of a longer one, best first.
    pub fn search(&self, query: &str) -> Result<Vec<SearchHit>> {
        let rows = self.store.search_notes(query, SEARCH_LIMIT)?;
        Ok(rows
            .into_iter()
            .map(|row| SearchHit { snippet: snippet(&row.note.body, query), note: summary(&row.note) })
            .collect())
    }

    pub fn index_status(&self) -> Result<IndexStatus> {
        Ok(self.store.search_index_status()?)
    }

    /// Rebuilds the search index from the notes. Returns how many were indexed.
    pub fn rebuild_index(&self) -> Result<u32> {
        let indexed = self.store.rebuild_search_index()?;
        tracing::info!(indexed, "search index rebuilt");
        Ok(indexed)
    }

    // ---- Export ----

    /// The notes to export with the folder path each one goes in, relative
    /// to the export folder: every note not in the trash, or with
    /// `folder_id` the notes in that folder and the folders inside it
    /// (paths then start at that folder).
    pub fn export_set(&self, folder_id: Option<&str>) -> Result<Vec<(Vec<String>, NoteRow)>> {
        let folders = self.folders()?;
        let root = match folder_id {
            Some(id) => Some(self.folder(id)?),
            None => None,
        };
        let mut out = Vec::new();
        for note in self.store.all_notes()? {
            // Folder names from the note's folder up to the top.
            let mut names = Vec::new();
            let mut inside_root = root.is_none();
            let mut next = note.folder_id.clone();
            while let Some(id) = next {
                let Some(folder) = folders.iter().find(|f| f.id == id) else { break };
                names.insert(0, folder.name.clone());
                if root.as_ref().is_some_and(|r| r.id == folder.id) {
                    inside_root = true;
                    break;
                }
                next = folder.parent_id.clone();
                if names.len() > folders.len() {
                    break;
                }
            }
            if inside_root {
                out.push((names, note));
            }
        }
        Ok(out)
    }
}
