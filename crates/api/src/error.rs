use omnia_chat::ChatError;
use omnia_kernel::{DataDirError, EgressError};
use omnia_security::SecurityError;
use omnia_store::StoreError;
use serde::Serialize;
use ts_rs::TS;

use crate::ApprovalRequest;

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
    /// The action needs the user's approval first; `approval` holds the
    /// question to show. Answer it, then repeat the action if allowed.
    ApprovalRequired,
    /// The action is not permitted, whatever is approved.
    NotAllowed,
    /// A cloud model cannot be used now (no key, or offline); the message
    /// says why. Local models still work.
    CloudUnavailable,
    /// The request does not fit under the monthly cap for cloud models.
    SpendCap,
    /// Windows Credential Manager could not be used.
    Credentials,
    /// The note was saved from somewhere else since it was loaded. Nothing
    /// was written: load the note again, or save over it on purpose.
    Conflict,
}

/// The only error shape that crosses into the UI.
#[derive(Debug, Clone, Serialize, TS, thiserror::Error)]
#[error("{message}")]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    /// Set only with `approval_required`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub approval: Option<Box<ApprovalRequest>>,
}

impl ApiError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), approval: None }
    }
}

impl From<SecurityError> for ApiError {
    fn from(err: SecurityError) -> Self {
        let message = err.to_string();
        let code = match err {
            SecurityError::NeedsApproval(request) => {
                return Self {
                    code: ErrorCode::ApprovalRequired,
                    message,
                    approval: Some(Box::new(ApprovalRequest::from(request.as_ref()))),
                };
            }
            SecurityError::Store(inner) => return inner.into(),
            SecurityError::Forbidden { .. } => ErrorCode::NotAllowed,
            SecurityError::UnknownRequest | SecurityError::UnknownGrant => ErrorCode::NotFound,
            SecurityError::ScopeNotOffered => ErrorCode::InvalidInput,
            SecurityError::Io(_) => {
                tracing::error!(error = %err, "file write failed");
                ErrorCode::Storage
            }
        };
        Self::new(code, message)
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
            ChatError::NotAuthorized => ErrorCode::NotAllowed,
            ChatError::NotFound => ErrorCode::NotFound,
            ChatError::Busy => ErrorCode::Busy,
            ChatError::EmptyMessage
            | ChatError::MessageTooLong { .. }
            | ChatError::NoModel
            | ChatError::InvalidTitle
            | ChatError::NothingToRetry
            | ChatError::NothingToContinue
            | ChatError::NotEditable
            | ChatError::ApprovalOutdated
            | ChatError::TooManyAttachments
            | ChatError::AttachmentsTooLong { .. }
            | ChatError::NotAReply => ErrorCode::InvalidInput,
        };
        Self::new(code, message)
    }
}

impl From<EgressError> for ApiError {
    fn from(err: EgressError) -> Self {
        let code = match err {
            EgressError::NotLocal(_) | EgressError::NotAllowed(_) => ErrorCode::NotLocal,
            EgressError::InvalidUrl(_) => ErrorCode::InvalidInput,
        };
        Self::new(code, err.to_string())
    }
}
