//! The Tauri shell for OMNIA.
//!
//! Startup order: resolve the data folder, start logging, open the core.
//! If the core cannot open (for example the database comes from a newer
//! OMNIA), the window still opens and every command returns that error,
//! so the UI can explain it instead of the app vanishing.

mod commands;

use omnia_api::{Api, ApiError, CloudConfig};
use omnia_kernel::{DataDir, LogGuard, Redactor, init_logging};

/// What the commands run against: the open core, or the reason it failed.
pub enum Core {
    Ready(Box<Api>),
    Failed(ApiError),
}

impl Core {
    pub fn open(data_dir: DataDir) -> Self {
        match Api::open_with(data_dir, env!("CARGO_PKG_VERSION"), cloud_config()) {
            Ok(api) => Self::Ready(Box::new(api)),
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
    builder.invoke_handler(tauri::generate_handler![
        commands::app_info,
        commands::preferences,
        commands::set_theme,
        commands::set_ollama_url,
        commands::ollama_status,
        commands::conversations,
        commands::messages,
        commands::send_message,
        commands::retry_reply,
        commands::edit_message,
        commands::continue_reply,
        commands::stop_reply,
        commands::name_conversation,
        commands::rename_conversation,
        commands::set_conversation_model,
        commands::delete_conversation,
        commands::answer_approval,
        commands::grants,
        commands::revoke_grant,
        commands::audit_log,
        commands::verify_audit_log,
        commands::export_audit_log,
        commands::cloud_status,
        commands::save_anthropic_key,
        commands::check_anthropic_key,
        commands::remove_anthropic_key,
        commands::set_spend_cap,
        commands::cloud_usage,
        commands::folders,
        commands::create_folder,
        commands::rename_folder,
        commands::delete_folder,
        commands::notes,
        commands::note,
        commands::create_note,
        commands::save_note,
        commands::move_note,
        commands::delete_note,
        commands::note_history,
        commands::note_version,
        commands::restore_note_version,
        commands::search_notes,
        commands::search_index_status,
        commands::rebuild_search_index,
        commands::export_note,
        commands::export_notes,
        commands::trashed_notes,
        commands::trash_note,
        commands::restore_note,
        commands::empty_trash,
        commands::finish_welcome,
        commands::save_reply_as_note,
        commands::export_all_data,
        commands::diagnostics,
        commands::save_diagnostics,
        commands::set_reply_length,
    ])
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
        .run(context())
        .expect("error while running OMNIA");
}

fn context() -> tauri::Context {
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(feature = "e2e-devtools")]
    enable_devtools_port(&mut context);
    context
}

/// Opens the WebView2 DevTools port for the end-to-end suite (test builds only).
#[cfg(feature = "e2e-devtools")]
fn enable_devtools_port(context: &mut tauri::Context) {
    let Some(port) = std::env::var("OMNIA_E2E_DEVTOOLS_PORT").ok().and_then(|p| p.parse::<u16>().ok()) else {
        return;
    };
    tracing::warn!(port, "test build: WebView2 DevTools port enabled");
    // Keep wry's defaults (it drops them when custom arguments are given).
    let args = format!("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --remote-debugging-port={port}");
    for window in &mut context.config_mut().app.windows {
        window.additional_browser_args = Some(args.clone());
    }
}

/// The real Anthropic API and Windows Credential Manager. Test builds can
/// point at a fake API on this PC instead, with keys kept in memory.
fn cloud_config() -> CloudConfig {
    #[cfg(feature = "e2e-devtools")]
    if let Some(url) = std::env::var("OMNIA_E2E_ANTHROPIC_URL").ok().and_then(|u| omnia_kernel::Url::parse(&u).ok()) {
        tracing::warn!(%url, "test build: cloud requests go to a fake API");
        return CloudConfig::in_memory(url);
    }
    CloudConfig::default()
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
