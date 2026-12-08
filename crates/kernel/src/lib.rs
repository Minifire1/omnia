//! Foundation layer of the OMNIA core.
//!
//! The kernel owns process-wide concerns that every other crate relies on:
//! where data lives on disk and how the app logs. It must never know about
//! any domain type (notes, chats, providers, ...).

mod data_dir;
mod logging;

pub use data_dir::{DATA_DIR_ENV, DataDir, DataDirError};
pub use logging::{LogGuard, LoggingError, Redactor, init_logging};
