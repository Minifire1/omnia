//! Diagnostics (M5): what this installation looks like and whether its data
//! is healthy, for the user and for a bug report.
//!
//! Everything here is counts, sizes, versions and states. No conversation
//! text, note text or title, and no key ever goes into it, and the user's
//! own folder is written as `%USERPROFILE%` so a report can be shared.

use std::path::Path;

use omnia_security::{Action, DIAGNOSTICS_RESOURCE, Request, SecurityError, Subject as Actor, iso_utc};
use serde::Serialize;
use ts_rs::TS;

use crate::export::{DataExport, ZipOut};
use crate::{API_VERSION, Api, ApiError, AuditChain, OllamaState, OllamaStatus, SearchIndexStatus, create_new_file};

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Diagnostics {
    pub app_version: String,
    pub api_version: u32,
    pub schema_version: u32,
    /// Operating system and processor, such as `windows x86_64`.
    pub platform: String,
    pub data_dir: String,
    pub logs_dir: String,
    /// The database file with its write-ahead log.
    #[ts(type = "number")]
    pub database_bytes: u64,
    #[ts(type = "number")]
    pub index_bytes: u64,
    #[ts(type = "number")]
    pub logs_bytes: u64,
    pub log_files: u32,
    pub counts: DataCounts,
    /// SQLite's integrity check found nothing wrong.
    pub database_ok: bool,
    /// What the integrity check found, when not ok.
    pub database_problems: Vec<String>,
    pub search_index: SearchIndexStatus,
    pub audit_chain: AuditChain,
    pub ollama: OllamaStatus,
    pub cloud_key_saved: bool,
    pub cloud_cap_cents: u32,
    pub checked_at: String,
    /// All of the above as plain text: what a saved report contains.
    pub report: String,
}

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DataCounts {
    #[ts(type = "number")]
    pub conversations: u64,
    #[ts(type = "number")]
    pub messages: u64,
    #[ts(type = "number")]
    pub notes: u64,
    #[ts(type = "number")]
    pub trashed_notes: u64,
    #[ts(type = "number")]
    pub note_versions: u64,
    #[ts(type = "number")]
    pub folders: u64,
    #[ts(type = "number")]
    pub audit_rows: u64,
    #[ts(type = "number")]
    pub grants: u64,
    #[ts(type = "number")]
    pub cloud_requests: u64,
}

impl From<omnia_store::StoreCounts> for DataCounts {
    fn from(c: omnia_store::StoreCounts) -> Self {
        Self {
            conversations: c.conversations,
            messages: c.messages,
            notes: c.notes,
            trashed_notes: c.trashed_notes,
            note_versions: c.note_versions,
            folders: c.folders,
            audit_rows: c.audit_rows,
            grants: c.grants,
            cloud_requests: c.cloud_requests,
        }
    }
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// The log files, oldest first.
fn log_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "log"))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

/// The user's own folder, to hide in shared text.
fn profile_dir() -> Option<String> {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok().filter(|p| p.len() > 3)
}

/// Writes the user's own folder as `%USERPROFILE%`.
pub(crate) fn hide_profile(text: &str) -> String {
    match profile_dir() {
        Some(profile) => {
            let escaped = profile.replace('\\', "\\\\");
            text.replace(&escaped, "%USERPROFILE%").replace(&profile, "%USERPROFILE%")
        }
        None => text.to_owned(),
    }
}

fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

impl Api {
    /// Checks the installation now: database integrity, search index, audit
    /// chain, Ollama, and the sizes and counts of what is stored.
    pub async fn diagnostics(&self) -> Result<Diagnostics, ApiError> {
        let problems: Vec<String> = self.store.quick_check()?;
        let database_ok = problems.len() == 1 && problems[0] == "ok";
        let logs = log_files(&self.data_dir.logs_dir());
        let db = self.data_dir.database_path();
        let wal = db.with_file_name("omnia.db-wal");
        let mut d = Diagnostics {
            app_version: self.app_version.clone(),
            api_version: API_VERSION,
            schema_version: self.store.schema_version()?,
            platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            data_dir: self.data_dir.root().display().to_string(),
            logs_dir: self.data_dir.logs_dir().display().to_string(),
            database_bytes: file_size(&db) + file_size(&wal),
            index_bytes: file_size(&db.with_file_name(omnia_store::INDEX_FILE)),
            logs_bytes: logs.iter().map(|p| file_size(p)).sum(),
            log_files: logs.len() as u32,
            counts: self.store.counts()?.into(),
            database_ok,
            database_problems: if database_ok { Vec::new() } else { problems },
            search_index: self.search_index_status()?,
            audit_chain: self.security.verify_chain()?.into(),
            ollama: self.ollama_status().await?,
            cloud_key_saved: self.anthropic_key()?.is_some(),
            cloud_cap_cents: self.cap_cents()?,
            checked_at: iso_utc(self.security.now_ms()),
            report: String::new(),
        };
        d.report = hide_profile(&report(&d));
        tracing::info!(database_ok, chain_intact = d.audit_chain.intact, "diagnostics checked");
        Ok(d)
    }

    /// Saves the diagnostic report and the log files (which hold no message
    /// text and no keys) as a ZIP in the data folder's `exports` folder, to
    /// attach to a bug report. Sensitive: asks first.
    pub async fn save_diagnostics(&self) -> Result<DataExport, ApiError> {
        let logs = log_files(&self.data_dir.logs_dir());
        self.security.authorize(Request::new(Actor::User, Action::DataExport, DIAGNOSTICS_RESOURCE).summary(
            format!(
                "Save a diagnostic report and OMNIA's {} log files as a ZIP file in OMNIA's data folder. They hold \
                 versions, counts, states and errors, never message or note text, titles or keys.",
                logs.len()
            ),
        ))?;
        let diagnostics = self.diagnostics().await?;
        let dir = self.data_dir.exports_dir();
        let io = |e: std::io::Error| ApiError::from(SecurityError::from(e));
        std::fs::create_dir_all(&dir).map_err(io)?;
        let stamp = iso_utc(self.security.now_ms()).replace([':', '.'], "-");
        let (path, file) = create_new_file(&dir, &format!("diagnostics-{stamp}"), "zip")?;
        let written = (|| {
            let mut out = ZipOut::new(std::io::BufWriter::new(file));
            out.add_bytes("report.txt", diagnostics.report.replace('\n', "\r\n").as_bytes())?;
            for log in &logs {
                let name = log.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                // A log being written right now may end mid-line; that is fine.
                let text = String::from_utf8_lossy(&std::fs::read(log).map_err(io)?).into_owned();
                out.add_bytes(&format!("logs/{name}"), hide_profile(&text).as_bytes())?;
            }
            let files = out.file_count() as u32;
            let mut writer = out.finish()?;
            std::io::Write::flush(&mut writer).map_err(io)?;
            Ok::<_, ApiError>(files)
        })();
        let files = match written {
            Ok(files) => files,
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        };
        let bytes = file_size(&path);
        tracing::info!(files, bytes, "diagnostics saved");
        Ok(DataExport { path: path.display().to_string(), bytes, files })
    }
}

fn report(d: &Diagnostics) -> String {
    let c = &d.counts;
    let ollama = match d.ollama.state {
        OllamaState::Ready => format!(
            "ready, version {}, {} models ({})",
            d.ollama.version.as_deref().unwrap_or("?"),
            d.ollama.models.len(),
            d.ollama.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ")
        ),
        OllamaState::Unreachable => "not running".to_owned(),
        OllamaState::Error => format!("error: {}", d.ollama.message.as_deref().unwrap_or("unknown")),
    };
    let chain = if d.audit_chain.intact {
        format!("intact, {} entries", d.audit_chain.rows)
    } else {
        format!("BROKEN: {}", d.audit_chain.problem.as_deref().unwrap_or("unknown problem"))
    };
    let database =
        if d.database_ok { "ok".to_owned() } else { format!("PROBLEMS: {}", d.database_problems.join("; ")) };
    let index = if d.search_index.in_step {
        format!("in step, {} notes", d.search_index.indexed)
    } else {
        format!("OUT OF STEP: {} of {} notes indexed", d.search_index.indexed, d.search_index.notes)
    };
    format!(
        "OMNIA diagnostic report
Checked:        {checked}
Version:        {app} (API {api}, schema {schema})
Platform:       {platform}

Data folder:    {data}
Database:       {db}, integrity {database}
Search index:   {index_size}, {index}
Audit log:      {chain}
Logs:           {log_files} files, {logs}

Conversations:  {conversations} ({messages} messages)
Notes:          {notes} ({trashed} in the trash, {versions} versions, {folders} folders)
Permissions:    {grants} standing
Cloud requests: {cloud_requests}

Ollama:         {address}, {ollama}
Claude key:     {key}
Monthly cap:    ${cap:.2}

This report holds versions, counts, sizes and states only: no message or
note text, no titles and no keys.
",
        checked = d.checked_at,
        app = d.app_version,
        api = d.api_version,
        schema = d.schema_version,
        platform = d.platform,
        data = d.data_dir,
        db = mib(d.database_bytes),
        index_size = mib(d.index_bytes),
        log_files = d.log_files,
        logs = mib(d.logs_bytes),
        conversations = c.conversations,
        messages = c.messages,
        notes = c.notes,
        trashed = c.trashed_notes,
        versions = c.note_versions,
        folders = c.folders,
        grants = c.grants,
        cloud_requests = c.cloud_requests,
        address = d.ollama.address,
        key = if d.cloud_key_saved { "saved in Windows Credential Manager" } else { "none" },
        cap = f64::from(d.cloud_cap_cents) / 100.0,
    )
}
