//! The Tauri shell for OMNIA.
//!
//! Startup order: resolve the data folder, start logging, open the core.
//! If the core cannot open (for example the database comes from a newer
//! OMNIA), the window still opens and every command returns that error,
//! so the UI can explain it instead of the app vanishing.

mod commands;

use omnia_api::{Api, ApiError};
use omnia_kernel::{DataDir, LogGuard, Redactor, init_logging};

/// What the commands run against: the open core, or the reason it failed.
pub enum Core {
    Ready(Api),
    Failed(ApiError),
}

impl Core {
    pub fn open(data_dir: DataDir) -> Self {
        match Api::open(data_dir, env!("CARGO_PKG_VERSION")) {
            Ok(api) => Self::Ready(api),
            Err(err) => {
                tracing::error!(code = ?err.code, error = %err, "core failed to start");
                Self::Failed(err)
            }
        }
    }

    pub fn api(&self) -> Result<&Api, ApiError> {
        match self {
            Self::Ready(api) => Ok(api),
            Self::Failed(err) => Err(err.clone()),
        }
    }
}

/// Registers the command handlers. Shared by the real app and the tests.
pub fn with_commands<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.invoke_handler(tauri::generate_handler![commands::app_info, commands::preferences, commands::set_theme])
}

pub fn run() {
    let started = std::time::Instant::now();
    let (core, _log_guard) = start_core();

    with_commands(tauri::Builder::default())
        .manage(core)
        .setup(move |_| {
            tracing::info!(elapsed_ms = started.elapsed().as_millis() as u64, "shell ready");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running OMNIA");
}

fn start_core() -> (Core, Option<LogGuard>) {
    let data_dir = match DataDir::resolve() {
        Ok(dir) => dir,
        Err(err) => return (Core::Failed(err.into()), None),
    };
    if let Err(err) = data_dir.ensure() {
        return (Core::Failed(err.into()), None);
    }
    // Logging failure must not stop the app; it only loses diagnostics.
    let guard = match init_logging(&data_dir.logs_dir(), Redactor::default()) {
        Ok(guard) => Some(guard),
        Err(err) => {
            eprintln!("OMNIA: logging disabled: {err}");
            None
        }
    };
    tracing::info!(version = env!("CARGO_PKG_VERSION"), data_dir = %data_dir.root().display(), "starting");
    (Core::open(data_dir), guard)
}
