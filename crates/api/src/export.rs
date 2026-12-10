//! The full data export (M5): everything OMNIA holds in one ZIP file.
//!
//! The ZIP has a consistent copy of the database (the complete record, which
//! a later OMNIA can open as it is), plus readable copies of the same data
//! for people and other tools: every note as a `.md` file in its folders,
//! every conversation as a Markdown transcript, and the audit log as CSV.
//! `manifest.json` lists each file with its size and BLAKE3 hash. Provider
//! keys are not in the database, so they are never in an export; the search
//! index and the logs are left out because they can be rebuilt or hold no
//! user data.

use std::collections::HashSet;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use omnia_knowledge::{export_text, file_stem, folder_dir_name};
use omnia_security::{ALL_DATA_RESOURCE, Action, Request, SecurityError, Subject as Actor, iso_utc};
use omnia_store::{ConversationRow, MessageRole, MessageRow, MessageStatus};
use serde::Serialize;
use ts_rs::TS;
use zip::write::SimpleFileOptions;

use crate::{Api, ApiError, ErrorCode, create_new_file};

/// The export format, written into `manifest.json`. Bumped when the layout
/// of the ZIP changes.
pub const EXPORT_FORMAT: &str = "omnia-export-v1";

/// A ZIP file OMNIA wrote into the data folder's `exports` folder.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DataExport {
    pub path: String,
    #[ts(type = "number")]
    pub bytes: u64,
    /// Files inside the ZIP.
    pub files: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: &'static str,
    app_version: String,
    schema_version: u32,
    created_at: String,
    conversations: usize,
    notes: usize,
    audit_rows: i64,
    files: Vec<ManifestFile>,
}

#[derive(Serialize)]
struct ManifestFile {
    path: String,
    bytes: u64,
    blake3: String,
}

const README: &str = "\
OMNIA data export
=================

This ZIP holds everything OMNIA kept when it was made, except provider API
keys, which stay in Windows Credential Manager and are never exported.

omnia.db          The complete database: conversations, notes with their
                  history, folders, settings, permissions, the audit log and
                  cloud spending records. A SQLite 3 file; any SQLite tool can
                  read it. To bring it back, close OMNIA and put it in place
                  of omnia.db in the data folder (move the old one aside).
notes/            Every note that is not in the trash, as a Markdown file,
                  in its folders. History and trashed notes are in omnia.db.
conversations/    Every conversation as a Markdown transcript, with the
                  notes attached to each message.
audit-log.csv     The audit log, one row per decision, oldest first.
manifest.json     When and by which version this was made, and the size and
                  BLAKE3 hash of every other file in this ZIP.
";

/// Removes a half-written file unless told the work finished.
struct Cleanup {
    path: PathBuf,
    keep: bool,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn io_error(err: std::io::Error) -> ApiError {
    SecurityError::from(err).into()
}

fn zip_error(err: zip::result::ZipError) -> ApiError {
    tracing::error!(error = %err, "writing a ZIP failed");
    ApiError::new(ErrorCode::Storage, format!("The ZIP file could not be written: {err}"))
}

/// Writes entries into a ZIP and remembers each one's size and hash.
pub(crate) struct ZipOut<W: Write + Seek> {
    zip: zip::ZipWriter<W>,
    options: SimpleFileOptions,
    used: HashSet<String>,
    files: Vec<ManifestFile>,
}

impl<W: Write + Seek> ZipOut<W> {
    pub(crate) fn new(out: W) -> Self {
        let now = chrono::Local::now().naive_local();
        let options = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip_time(now).unwrap_or_default());
        Self { zip: zip::ZipWriter::new(out), options, used: HashSet::new(), files: Vec::new() }
    }

    /// A free path in the ZIP: `stem.ext`, or `stem-2.ext` and so on.
    fn free_path(&mut self, dir: &str, stem: &str, ext: &str) -> String {
        for n in 1.. {
            let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") };
            let path = if dir.is_empty() { name } else { format!("{dir}/{name}") };
            if self.used.insert(path.to_lowercase()) {
                return path;
            }
        }
        unreachable!("an unbounded range always finds a free name")
    }

    pub(crate) fn add_bytes(&mut self, path: &str, bytes: &[u8]) -> Result<(), ApiError> {
        self.used.insert(path.to_lowercase());
        self.zip.start_file(path, self.options).map_err(zip_error)?;
        self.zip.write_all(bytes).map_err(io_error)?;
        self.files.push(ManifestFile {
            path: path.to_owned(),
            bytes: bytes.len() as u64,
            blake3: blake3::hash(bytes).to_hex().to_string(),
        });
        Ok(())
    }

    pub(crate) fn add_file(&mut self, path: &str, source: &Path) -> Result<(), ApiError> {
        self.used.insert(path.to_lowercase());
        let mut file = std::fs::File::open(source).map_err(io_error)?;
        // Zip64 fields only where a file needs them: Windows' own ZIP readers
        // (Explorer, Expand-Archive) stumble over them on small entries.
        let size = file.metadata().map_err(io_error)?.len();
        let options = self.options.large_file(size >= u64::from(u32::MAX));
        self.zip.start_file(path, options).map_err(zip_error)?;
        let mut hasher = blake3::Hasher::new();
        let mut buf = vec![0; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(io_error)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            self.zip.write_all(&buf[..n]).map_err(io_error)?;
            total += n as u64;
        }
        self.files.push(ManifestFile {
            path: path.to_owned(),
            bytes: total,
            blake3: hasher.finalize().to_hex().to_string(),
        });
        Ok(())
    }

    pub(crate) fn file_count(&self) -> usize {
        self.files.len()
    }

    pub(crate) fn finish(self) -> Result<W, ApiError> {
        self.zip.finish().map_err(zip_error)
    }
}

fn zip_time(t: chrono::NaiveDateTime) -> Option<zip::DateTime> {
    use chrono::{Datelike, Timelike};
    zip::DateTime::from_date_and_time(
        u16::try_from(t.year()).ok()?,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
        t.second() as u8,
    )
    .ok()
}

impl Api {
    /// Writes everything OMNIA holds, except provider keys, as one ZIP file
    /// in the data folder's `exports` folder. Sensitive: asks first. Never
    /// overwrites a file; a failed export leaves nothing behind.
    pub fn export_all_data(&self) -> Result<DataExport, ApiError> {
        let counts = self.store.counts()?;
        let permit =
            self.security
                .authorize(Request::new(Actor::User, Action::DataExport, ALL_DATA_RESOURCE).summary(format!(
                "Save a copy of everything in OMNIA as a ZIP file in OMNIA's data folder: {} conversations, {} notes \
                 with their history, settings, permissions, the audit log and spending records. Provider keys are \
                 not included.",
                counts.conversations,
                counts.notes + counts.trashed_notes
            )))?;
        let dir = self.data_dir.exports_dir();
        std::fs::create_dir_all(&dir).map_err(io_error)?;
        let now = self.security.now_ms();
        let stamp = iso_utc(now).replace([':', '.'], "-");
        let (path, file) = create_new_file(&dir, &format!("omnia-export-{stamp}"), "zip")?;
        let mut zip_cleanup = Cleanup { path: path.clone(), keep: false };

        // A consistent copy of the database, made first so every readable
        // copy below can be checked against it.
        let snapshot = dir.join(format!("omnia-export-{stamp}.db.partial"));
        let _ = std::fs::remove_file(&snapshot);
        let _snapshot_cleanup = Cleanup { path: snapshot.clone(), keep: false };
        self.store.snapshot_to(&snapshot)?;

        let mut out = ZipOut::new(std::io::BufWriter::new(file));
        out.add_bytes("README.txt", README.replace('\n', "\r\n").as_bytes())?;
        out.add_file("omnia.db", &snapshot)?;

        let notes = self.notes.export_set(None)?;
        for (folders, note) in &notes {
            let dir = std::iter::once("notes".to_owned())
                .chain(folders.iter().map(|f| folder_dir_name(f)))
                .collect::<Vec<_>>()
                .join("/");
            let path = out.free_path(&dir, &file_stem(&note.title), "md");
            out.add_bytes(&path, export_text(note).as_bytes())?;
        }

        let conversations = self.chat.conversations("")?;
        for conversation in &conversations {
            let messages = self.chat.messages(&conversation.id)?;
            let day = conversation.created_at.get(..10).unwrap_or("undated");
            let path = out.free_path("conversations", &file_stem(&format!("{day} {}", conversation.title)), "md");
            out.add_bytes(&path, transcript(conversation, &messages).as_bytes())?;
        }

        let mut csv = Vec::new();
        let audit_rows = self.security.export_audit_csv(&permit, &mut csv)?;
        out.add_bytes("audit-log.csv", &csv)?;

        let manifest = Manifest {
            format: EXPORT_FORMAT,
            app_version: self.app_version.clone(),
            schema_version: self.store.schema_version()?,
            created_at: iso_utc(now),
            conversations: conversations.len(),
            notes: notes.len(),
            audit_rows,
            files: std::mem::take(&mut out.files),
        };
        let json =
            serde_json::to_vec_pretty(&manifest).map_err(|e| ApiError::new(ErrorCode::Storage, e.to_string()))?;
        let files = manifest.files.len() as u32 + 1;
        out.add_bytes("manifest.json", &json)?;
        let mut writer = out.finish()?;
        writer.flush().map_err(io_error)?;
        drop(writer);

        zip_cleanup.keep = true;
        let bytes = std::fs::metadata(&path).map_err(io_error)?.len();
        tracing::info!(files, bytes, "all data exported");
        Ok(DataExport { path: path.display().to_string(), bytes, files })
    }
}

/// A conversation as a Markdown transcript.
fn transcript(conversation: &ConversationRow, messages: &[MessageRow]) -> String {
    let mut out = format!("# {}\n\n", conversation.title);
    let model = conversation.model.as_deref().unwrap_or("no model");
    out.push_str(&format!("- Model: {model} ({})\n- Started: {}\n", conversation.provider, conversation.created_at));
    for m in messages {
        let who = match m.role {
            MessageRole::User => "You".to_owned(),
            MessageRole::Assistant => m.model.clone().unwrap_or_else(|| "Model".to_owned()),
        };
        out.push_str(&format!("\n---\n\n**{who}** · {}\n\n", m.created_at));
        for a in &m.attachments {
            out.push_str(&format!("> Attached note: {} (revision {})\n", a.title, a.revision));
        }
        if !m.attachments.is_empty() {
            out.push('\n');
        }
        let text = m.content.trim_end();
        if !text.is_empty() {
            out.push_str(text);
            out.push('\n');
        }
        match m.status {
            MessageStatus::Complete | MessageStatus::Streaming => {}
            MessageStatus::Stopped => out.push_str("\n*Stopped.*\n"),
            MessageStatus::Interrupted => out.push_str("\n*Cut off when OMNIA closed.*\n"),
            MessageStatus::Failed => {
                out.push_str(&format!("\n*Failed: {}*\n", m.error_message.as_deref().unwrap_or("no reason recorded")))
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_paths_never_repeat_ignoring_case() {
        let mut out = ZipOut::new(std::io::Cursor::new(Vec::new()));
        assert_eq!(out.free_path("notes", "Plan", "md"), "notes/Plan.md");
        assert_eq!(out.free_path("notes", "plan", "md"), "notes/plan-2.md");
        assert_eq!(out.free_path("", "Plan", "md"), "Plan.md");
    }
}
