//! Structured logging to a rotating file in the data folder.
//!
//! Every log line passes through a [`Redactor`] before it reaches disk, so a
//! secret that slips into a log message is replaced with `[REDACTED]`.

use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, OnceLock, RwLock};

use regex::Regex;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// Environment variable with a `tracing` filter, e.g. `OMNIA_LOG=debug`.
const LOG_FILTER_ENV: &str = "OMNIA_LOG";
const LOG_FILE_PREFIX: &str = "omnia";
const LOG_FILE_SUFFIX: &str = "log";
/// Daily files; a week of history is enough to diagnose a problem.
const MAX_LOG_FILES: usize = 7;
const REPLACEMENT: &str = "[REDACTED]";

#[derive(Debug, thiserror::Error)]
pub enum LoggingError {
    #[error("could not open the log folder: {0}")]
    Appender(#[from] tracing_appender::rolling::InitError),
    #[error("a global logger is already installed")]
    AlreadyInstalled,
}

/// Scrubs secrets from log output.
///
/// It always removes values that look like provider API keys or bearer
/// tokens. Code that handles a concrete secret (for example the API key
/// read from the credential store in M3) registers it with
/// [`Redactor::register_secret`] so that exact value is removed as well.
#[derive(Clone)]
pub struct Redactor {
    inner: Arc<RedactorInner>,
}

struct RedactorInner {
    patterns: Vec<Regex>,
    secrets: RwLock<Vec<String>>,
}

impl Default for Redactor {
    fn default() -> Self {
        let patterns = [
            // Anthropic and OpenAI style keys.
            r"sk-(?:ant-)?[A-Za-z0-9_\-]{16,}",
            // HTTP bearer tokens.
            r"(?i)bearer\s+[A-Za-z0-9._~+/=\-]{8,}",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("built-in redaction pattern is valid"))
        .collect();
        Self { inner: Arc::new(RedactorInner { patterns, secrets: RwLock::new(Vec::new()) }) }
    }
}

impl Redactor {
    /// Adds an exact value to remove from all future log output.
    /// Values shorter than 4 characters are ignored to avoid shredding logs.
    pub fn register_secret(&self, secret: &str) {
        if secret.len() < 4 {
            return;
        }
        let mut secrets = self.inner.secrets.write().unwrap_or_else(|e| e.into_inner());
        if !secrets.iter().any(|s| s == secret) {
            secrets.push(secret.to_owned());
        }
    }

    pub fn redact(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for secret in self.inner.secrets.read().unwrap_or_else(|e| e.into_inner()).iter() {
            out = out.replace(secret.as_str(), REPLACEMENT);
        }
        for pattern in &self.inner.patterns {
            if pattern.is_match(&out) {
                out = pattern.replace_all(&out, REPLACEMENT).into_owned();
            }
        }
        out
    }
}

/// A writer that redacts each buffer before passing it on.
///
/// The non-blocking appender hands over one complete formatted event per
/// `write` call, so a secret is never split across two calls.
struct RedactingWriter<W> {
    inner: W,
    redactor: Redactor,
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = String::from_utf8_lossy(buf);
        self.inner.write_all(self.redactor.redact(&text).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// The redactor of the installed logger, so code that handles a concrete
/// secret can register it without holding a reference to the logger.
static INSTALLED: OnceLock<Redactor> = OnceLock::new();

/// Removes `secret` from all future log output of the installed logger.
/// Does nothing when no logger is installed (tests, or logging failed).
pub fn register_secret(secret: &str) {
    if let Some(redactor) = INSTALLED.get() {
        redactor.register_secret(secret);
    }
}

/// Keeps the background log writer alive. Dropping it flushes pending lines.
#[must_use = "logging stops when the guard is dropped"]
pub struct LogGuard {
    _worker: WorkerGuard,
}

/// Installs the global logger, writing daily-rotated files into `logs_dir`.
pub fn init_logging(logs_dir: &Path, redactor: Redactor) -> Result<LogGuard, LoggingError> {
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)?;
    let (writer, worker) =
        tracing_appender::non_blocking(RedactingWriter { inner: appender, redactor: redactor.clone() });

    let filter = EnvFilter::try_from_env(LOG_FILTER_ENV).unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .with_target(true)
        .try_init()
        .map_err(|_| LoggingError::AlreadyInstalled)?;
    let _ = INSTALLED.set(redactor);

    Ok(LogGuard { _worker: worker })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_known_key_shapes() {
        let r = Redactor::default();
        let line = "calling provider with key sk-ant-api03-abcdefghijklmnopqrstuvwxyz and Bearer abc.def.ghi123";
        let out = r.redact(line);
        assert!(!out.contains("abcdefghijklmnop"), "{out}");
        assert!(!out.contains("abc.def.ghi123"), "{out}");
        assert_eq!(out.matches(REPLACEMENT).count(), 2, "{out}");
    }

    #[test]
    fn redacts_registered_secrets() {
        let r = Redactor::default();
        r.register_secret("hunter2-correct-horse");
        assert_eq!(r.redact("password=hunter2-correct-horse;"), "password=[REDACTED];");
    }

    #[test]
    fn ignores_trivially_short_secrets() {
        let r = Redactor::default();
        r.register_secret("a");
        assert_eq!(r.redact("a normal line"), "a normal line");
    }

    #[test]
    fn writer_redacts_before_writing() {
        let r = Redactor::default();
        r.register_secret("planted-secret-value");
        let mut w = RedactingWriter { inner: Vec::new(), redactor: r };
        w.write_all(b"user typed planted-secret-value here\n").unwrap();
        assert_eq!(String::from_utf8(w.inner).unwrap(), "user typed [REDACTED] here\n");
    }
}
