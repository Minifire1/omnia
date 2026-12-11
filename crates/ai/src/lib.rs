//! Engine layer: talks to model providers.
//!
//! Two providers: the local Ollama server (M1) and Anthropic's API (M3).
//! Every request goes through the kernel's [`omnia_kernel::Egress`] client,
//! which only reaches this PC and api.anthropic.com. This crate never stores
//! anything but the API key (in Windows Credential Manager) and never logs
//! prompt or reply text.

pub mod anthropic;
pub mod credentials;
mod error;
mod length;
mod ollama;
#[cfg(feature = "test-support")]
pub mod testing;

pub use anthropic::{Anthropic, CloudModel, CloudStream, PreparedRequest};
pub use credentials::{CredentialError, MemoryStore, SecretStore, SystemStore};
pub use error::AiError;
pub use length::{ReplyLength, is_cut_off};
pub use ollama::{ChatChunk, ChatTurn, ModelInfo, Ollama, ReplyStats, ReplyStream, Role, TokenUsage, context_window};
