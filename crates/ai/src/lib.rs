//! Engine layer: talks to model providers.
//!
//! M1 has one provider, the local Ollama server. Every request goes through
//! the kernel's [`omnia_kernel::Egress`] client, which only reaches this PC.
//! This crate never stores anything and never logs prompt or reply text.

mod error;
mod ollama;
#[cfg(feature = "test-support")]
pub mod testing;

pub use error::AiError;
pub use ollama::{ChatChunk, ChatTurn, ModelInfo, Ollama, ReplyStats, ReplyStream, Role};
