//! Where provider API keys live: Windows Credential Manager.
//!
//! The key is written once from Settings and read only here, right before a
//! request. It never goes back to the webview, into the database, the audit
//! log or the log files (every key read is registered with the log
//! redactor). The full credential vault replaces this in V2.

use std::collections::HashMap;
use std::sync::Mutex;

/// The name the credentials are filed under in Credential Manager.
pub const SERVICE: &str = "OMNIA";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
    #[error("That does not look like an Anthropic API key. Keys start with sk-ant- and contain no spaces.")]
    Malformed,
    #[error("Windows Credential Manager could not be used: {0}")]
    Store(String),
    #[error("Saving API keys needs Windows Credential Manager, which is not available on this system.")]
    Unavailable,
}

/// A place to keep one secret per provider.
pub trait SecretStore: Send + Sync {
    fn get(&self, provider: &str) -> Result<Option<String>, CredentialError>;
    fn set(&self, provider: &str, secret: &str) -> Result<(), CredentialError>;
    /// Returns false if there was nothing to remove.
    fn delete(&self, provider: &str) -> Result<bool, CredentialError>;
}

/// Checks the shape of an Anthropic API key and returns it trimmed.
pub fn validate_anthropic_key(input: &str) -> Result<&str, CredentialError> {
    let key = input.trim();
    let ok =
        key.starts_with("sk-ant-") && key.len() >= 20 && key.len() <= 512 && key.bytes().all(|b| b.is_ascii_graphic());
    if ok { Ok(key) } else { Err(CredentialError::Malformed) }
}

/// The operating system's credential store.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemStore;

#[cfg(windows)]
impl SecretStore for SystemStore {
    fn get(&self, provider: &str) -> Result<Option<String>, CredentialError> {
        match entry(provider)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(store_error(e)),
        }
    }
    fn set(&self, provider: &str, secret: &str) -> Result<(), CredentialError> {
        entry(provider)?.set_password(secret).map_err(store_error)
    }
    fn delete(&self, provider: &str) -> Result<bool, CredentialError> {
        match entry(provider)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(e) => Err(store_error(e)),
        }
    }
}

#[cfg(windows)]
fn entry(provider: &str) -> Result<keyring::Entry, CredentialError> {
    keyring::Entry::new(SERVICE, provider).map_err(store_error)
}

/// keyring's errors describe the store, never the secret.
#[cfg(windows)]
fn store_error(e: keyring::Error) -> CredentialError {
    CredentialError::Store(e.to_string())
}

/// Only Windows is supported in V1; elsewhere nothing can be stored, and
/// cloud models are simply not offered.
#[cfg(not(windows))]
impl SecretStore for SystemStore {
    fn get(&self, _: &str) -> Result<Option<String>, CredentialError> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable)
    }
    fn delete(&self, _: &str) -> Result<bool, CredentialError> {
        Ok(false)
    }
}

/// Keeps secrets in memory only. For tests, and for test builds on systems
/// without Credential Manager.
#[derive(Debug, Default)]
pub struct MemoryStore {
    secrets: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemoryStore {
    fn get(&self, provider: &str) -> Result<Option<String>, CredentialError> {
        Ok(self.lock().get(provider).cloned())
    }
    fn set(&self, provider: &str, secret: &str) -> Result<(), CredentialError> {
        self.lock().insert(provider.to_owned(), secret.to_owned());
        Ok(())
    }
    fn delete(&self, provider: &str) -> Result<bool, CredentialError> {
        Ok(self.lock().remove(provider).is_some())
    }
}

impl MemoryStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.secrets.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_key_shaped_input_is_accepted() {
        assert_eq!(validate_anthropic_key("  sk-ant-api03-abcdefghijklmnop \n"), Ok("sk-ant-api03-abcdefghijklmnop"));
        for bad in
            ["", "sk-ant-", "sk-ant-short", "sk-proj-abcdefghijklmnopqrstuvwxyz", "sk-ant-api03 abcdefghijklmnop"]
        {
            assert_eq!(validate_anthropic_key(bad), Err(CredentialError::Malformed), "{bad:?}");
        }
    }

    #[test]
    fn memory_store_round_trip() {
        let store = MemoryStore::default();
        assert_eq!(store.get("anthropic").unwrap(), None);
        store.set("anthropic", "sk-ant-test").unwrap();
        assert_eq!(store.get("anthropic").unwrap().as_deref(), Some("sk-ant-test"));
        assert!(store.delete("anthropic").unwrap());
        assert!(!store.delete("anthropic").unwrap());
    }
}
