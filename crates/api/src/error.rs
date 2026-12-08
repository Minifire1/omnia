use omnia_chat::ChatError;
use omnia_kernel::{DataDirError, EgressError};
use omnia_store::StoreError;
use serde::Serialize;
use ts_rs::TS;

/// Stable, machine-readable error kinds. The UI branches on these, never on
/// the message text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ErrorCode {
    /// The database comes from a newer OMNIA and was left untouched.
    SchemaTooNew,
    /// The data folder could not be found or created.
    DataFolder,
    /// Any other database failure.
    Storage,
    /// The conversation (or other record) does not exist.
    NotFound,
    /// The request was refused because of what it contained; the message says why.
    InvalidInput,
    /// A reply is already being written in this conversation.
    Busy,
    /// An address that is not on this PC.
    NotLocal,
}

/// The only error shape that crosses into the UI.
#[derive(Debug, Clone, Serialize, TS, thiserror::Error)]
#[error("{message}")]
#[ts(export)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}

impl ApiError {
    fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl From<StoreError> for ApiError {
    fn from(err: StoreError) -> Self {
        tracing::error!(error = %err, "storage error");
        match err {
            StoreError::SchemaTooNew { .. } => Self::new(
                ErrorCode::SchemaTooNew,
                format!(
                    "{err}. It was probably created by a newer version of OMNIA. Install that version, or move the data folder aside to start fresh. The database has not been changed."
                ),
            ),
            other => Self::new(ErrorCode::Storage, format!("The database could not be read or written: {other}")),
        }
    }
}

impl From<DataDirError> for ApiError {
    fn from(err: DataDirError) -> Self {
        tracing::error!(error = %err, "data folder error");
        Self::new(ErrorCode::DataFolder, err.to_string())
    }
}

impl From<ChatError> for ApiError {
    fn from(err: ChatError) -> Self {
        let message = err.to_string();
        let code = match err {
            ChatError::Store(inner) => return inner.into(),
            ChatError::NotFound => ErrorCode::NotFound,
            ChatError::Busy => ErrorCode::Busy,
            ChatError::EmptyMessage
            | ChatError::MessageTooLong { .. }
            | ChatError::NoModel
            | ChatError::InvalidTitle
            | ChatError::NothingToRetry => ErrorCode::InvalidInput,
        };
        Self::new(code, message)
    }
}

impl From<EgressError> for ApiError {
    fn from(err: EgressError) -> Self {
        let code = match err {
            EgressError::NotLocal(_) => ErrorCode::NotLocal,
            EgressError::InvalidUrl(_) => ErrorCode::InvalidInput,
        };
        Self::new(code, err.to_string())
    }
}
