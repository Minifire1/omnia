//! The command API between the UI and the Rust core.
//!
//! The Tauri shell exposes each public method of [`Api`] as one command and
//! nothing else, so the UI can only do what this crate allows. Every type
//! that crosses the boundary derives `TS`; running `cargo test` regenerates
//! `apps/desktop/src/api/bindings`, and CI fails if the committed copy is
//! out of date.

mod error;
mod types;

use omnia_kernel::DataDir;
use omnia_store::Store;

pub use error::{ApiError, ErrorCode};
pub use types::{AppInfo, Preferences, ThemePreference};

/// Bumped on any breaking change to a command or a type in this crate.
pub const API_VERSION: u32 = 1;

const THEME_KEY: &str = "ui.theme";

pub struct Api {
    store: Store,
    data_dir: DataDir,
    app_version: String,
}

impl Api {
    /// Opens the database in `data_dir` (creating and migrating it if needed).
    pub fn open(data_dir: DataDir, app_version: impl Into<String>) -> Result<Self, ApiError> {
        data_dir.ensure()?;
        let store = Store::open(&data_dir.database_path())?;
        Ok(Self { store, data_dir, app_version: app_version.into() })
    }

    pub fn app_info(&self) -> Result<AppInfo, ApiError> {
        Ok(AppInfo {
            api_version: API_VERSION,
            app_version: self.app_version.clone(),
            schema_version: self.store.schema_version()?,
            data_dir: self.data_dir.root().display().to_string(),
            logs_dir: self.data_dir.logs_dir().display().to_string(),
        })
    }

    pub fn preferences(&self) -> Result<Preferences, ApiError> {
        let theme = match self.store.get_setting(THEME_KEY)? {
            None => ThemePreference::default(),
            Some(raw) => ThemePreference::parse(&raw).unwrap_or_else(|| {
                tracing::warn!(value = %raw, "unknown stored theme, using the default");
                ThemePreference::default()
            }),
        };
        Ok(Preferences { theme })
    }

    pub fn set_theme(&self, theme: ThemePreference) -> Result<Preferences, ApiError> {
        self.store.set_setting(THEME_KEY, theme.as_str())?;
        tracing::info!(theme = theme.as_str(), "theme preference saved");
        self.preferences()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api_in(tmp: &tempfile::TempDir) -> Api {
        Api::open(DataDir::at(tmp.path().join("data")), "0.0.0-test").unwrap()
    }

    #[test]
    fn first_run_creates_the_data_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let api = api_in(&tmp);
        let info = api.app_info().unwrap();
        assert_eq!(info.api_version, API_VERSION);
        assert_eq!(info.schema_version, omnia_store::LATEST_SCHEMA_VERSION);
        assert!(tmp.path().join("data/omnia.db").is_file());
        assert!(tmp.path().join("data/logs").is_dir());
    }

    #[test]
    fn theme_defaults_to_system_and_persists_across_runs() {
        let tmp = tempfile::tempdir().unwrap();
        {
            let api = api_in(&tmp);
            assert_eq!(api.preferences().unwrap().theme, ThemePreference::System);
            assert_eq!(api.set_theme(ThemePreference::Dark).unwrap().theme, ThemePreference::Dark);
        }
        assert_eq!(api_in(&tmp).preferences().unwrap().theme, ThemePreference::Dark);
    }

    #[test]
    fn newer_database_is_reported_with_a_stable_code() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::at(tmp.path());
        dir.ensure().unwrap();
        {
            let conn = omnia_store::Store::open(&dir.database_path()).unwrap();
            drop(conn);
        }
        // Simulate a database written by a future version.
        bump_user_version(&dir.database_path(), 500);

        let err = Api::open(dir, "0.0.0-test").err().unwrap();
        assert_eq!(err.code, ErrorCode::SchemaTooNew);
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["code"], "schema_too_new");
    }

    fn bump_user_version(path: &std::path::Path, version: u32) {
        // The API crate has no SQLite access of its own; use the sqlite3
        // file format directly: user_version is a big-endian u32 at offset 60.
        let mut bytes = std::fs::read(path).unwrap();
        bytes[60..64].copy_from_slice(&version.to_be_bytes());
        std::fs::write(path, bytes).unwrap();
    }
}
