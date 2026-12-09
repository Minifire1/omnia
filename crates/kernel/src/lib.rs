//! Foundation layer of the OMNIA core.
//!
//! The kernel owns process-wide concerns that every other crate relies on:
//! where data lives on disk, how the app logs and the one HTTP client that
//! may open network connections. It must never know about
//! any domain type (notes, chats, providers, ...).

mod data_dir;
mod egress;
mod logging;

pub use data_dir::{DATA_DIR_ENV, DataDir, DataDirError};
pub use egress::{CLOUD_HOSTS, Egress, EgressError, Url, parse_local_url};
pub use logging::{LogGuard, LoggingError, Redactor, init_logging, register_secret};
