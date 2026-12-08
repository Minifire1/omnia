use std::io;
use std::path::{Path, PathBuf};

/// Environment variable that overrides the data folder location.
///
/// Used by tests and the end-to-end suite so they never touch the real
/// `%LOCALAPPDATA%\OMNIA` folder.
pub const DATA_DIR_ENV: &str = "OMNIA_DATA_DIR";

const APP_FOLDER: &str = "OMNIA";
const DATABASE_FILE: &str = "omnia.db";
const LOGS_FOLDER: &str = "logs";

#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    #[error("could not determine the local application data folder for this user")]
    NoLocalDataDir,
    #[error("could not create the data folder at {path}: {source}")]
    Create { path: PathBuf, source: io::Error },
}

/// The folder that holds everything OMNIA stores for this user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir {
    root: PathBuf,
}

impl DataDir {
    /// Resolves the data folder: `OMNIA_DATA_DIR` if set and non-empty,
    /// otherwise `<local app data>/OMNIA` (`%LOCALAPPDATA%\OMNIA` on Windows).
    pub fn resolve() -> Result<Self, DataDirError> {
        if let Some(custom) = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
            return Ok(Self::at(custom));
        }
        dirs::data_local_dir().map(|base| Self::at(base.join(APP_FOLDER))).ok_or(DataDirError::NoLocalDataDir)
    }

    /// Uses an explicit folder. Nothing is created until [`DataDir::ensure`].
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Creates the folder and its subfolders if they do not exist yet.
    /// Existing content is never modified.
    pub fn ensure(&self) -> Result<(), DataDirError> {
        for dir in [self.root.clone(), self.logs_dir()] {
            std::fs::create_dir_all(&dir).map_err(|source| DataDirError::Create { path: dir, source })?;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database_path(&self) -> PathBuf {
        self.root.join(DATABASE_FILE)
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join(LOGS_FOLDER)
    }

    /// Where exports are written. Created on first use, not by [`Self::ensure`].
    pub fn exports_dir(&self) -> PathBuf {
        self.root.join("exports")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_inside_the_root() {
        let dir = DataDir::at("/tmp/omnia-test");
        assert_eq!(dir.database_path(), Path::new("/tmp/omnia-test/omnia.db"));
        assert_eq!(dir.logs_dir(), Path::new("/tmp/omnia-test/logs"));
    }

    #[test]
    fn ensure_creates_folders_and_keeps_existing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::at(tmp.path().join("data"));
        dir.ensure().unwrap();
        assert!(dir.logs_dir().is_dir());

        let marker = dir.root().join("keep.txt");
        std::fs::write(&marker, "x").unwrap();
        dir.ensure().unwrap();
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "x");
    }
}
