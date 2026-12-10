//! Types for approvals, grants and the audit log as the UI sees them.

use omnia_security::{self as security, ChainProblem};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The kind of actor. Always decided by the core, never sent by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Subject {
    User,
    Assistant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Tier {
    Ordinary,
    Sensitive,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Scope {
    Once,
    Conversation,
    Always,
}

/// A question the core asks before a sensitive or critical action. The UI
/// shows it and answers with one of `choices` or a denial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApprovalRequest {
    pub id: String,
    pub subject: Subject,
    /// Such as `conversation.delete`.
    pub action: String,
    pub resource: String,
    pub conversation: Option<String>,
    pub tier: Tier,
    /// What will happen, in one sentence.
    pub summary: String,
    /// The allowed answers, each with its button label, safest first.
    pub choices: Vec<ApprovalChoice>,
    /// For a cloud request: everything that would be sent, and its cost.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub consent: Option<Box<crate::CloudConsent>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ApprovalChoice {
    pub scope: Scope,
    pub label: String,
}

/// The user's answer to an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(tag = "decision", rename_all = "snake_case")]
#[ts(export)]
pub enum ApprovalAnswer {
    Allow {
        scope: Scope,
    },
    Deny,
    /// The user is changing the request (such as leaving messages out of a
    /// cloud request). Closes this request; the changed one asks again.
    Edit,
}

/// A standing permission, listed in Settings where it can be revoked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Grant {
    pub id: String,
    pub subject: Subject,
    pub action: String,
    /// Such as "Delete conversations".
    pub label: String,
    /// The resource, or `*` for any.
    pub resource: String,
    pub scope: Scope,
    pub conversation: Option<String>,
    /// ISO 8601, UTC.
    pub created_at: String,
    pub expires_at: Option<String>,
}

/// One row of the audit log. Contains ids and names only, never message
/// text or secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditEntry {
    #[ts(type = "number")]
    pub seq: i64,
    /// ISO 8601, UTC.
    pub at: String,
    pub subject: String,
    pub action: String,
    pub resource: String,
    pub conversation: Option<String>,
    /// `allow`, `deny`, or `ask` (an approval was requested).
    pub decision: String,
    pub reason: String,
    pub hash: String,
}

/// Which audit rows to show. Empty fields mean "any".
#[derive(Debug, Clone, Default, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditFilter {
    pub action: Option<String>,
    pub decision: Option<String>,
    /// Only rows older than this one, to page back.
    #[ts(type = "number | null")]
    pub before_seq: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditPage {
    /// Newest first, at most [`crate::AUDIT_PAGE_SIZE`].
    pub entries: Vec<AuditEntry>,
    /// True when older matching rows exist.
    pub more: bool,
    /// Every action name in the log, for the filter.
    pub actions: Vec<String>,
}

/// The result of checking the audit log's hash chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditChain {
    pub intact: bool,
    #[ts(type = "number")]
    pub rows: i64,
    /// What is wrong, written for the user, when not intact.
    pub problem: Option<String>,
    /// The first row affected, when known.
    #[ts(type = "number | null")]
    pub problem_seq: Option<i64>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AuditExport {
    /// The CSV file written, in OMNIA's data folder.
    pub path: String,
    #[ts(type = "number")]
    pub rows: i64,
}

impl From<security::Subject> for Subject {
    fn from(s: security::Subject) -> Self {
        match s {
            security::Subject::User => Self::User,
            security::Subject::Assistant => Self::Assistant,
        }
    }
}

impl From<security::Tier> for Tier {
    fn from(t: security::Tier) -> Self {
        match t {
            security::Tier::Ordinary => Self::Ordinary,
            security::Tier::Sensitive => Self::Sensitive,
            security::Tier::Critical => Self::Critical,
        }
    }
}

impl From<security::Scope> for Scope {
    fn from(s: security::Scope) -> Self {
        match s {
            security::Scope::Once => Self::Once,
            security::Scope::Conversation => Self::Conversation,
            security::Scope::Always => Self::Always,
        }
    }
}

impl From<Scope> for security::Scope {
    fn from(s: Scope) -> Self {
        match s {
            Scope::Once => Self::Once,
            Scope::Conversation => Self::Conversation,
            Scope::Always => Self::Always,
        }
    }
}

impl From<ApprovalAnswer> for security::Answer {
    fn from(a: ApprovalAnswer) -> Self {
        match a {
            ApprovalAnswer::Allow { scope } => Self::Allow(scope.into()),
            ApprovalAnswer::Deny => Self::Deny,
            ApprovalAnswer::Edit => Self::Edit,
        }
    }
}

impl From<&security::ApprovalRequest> for ApprovalRequest {
    fn from(r: &security::ApprovalRequest) -> Self {
        let choices = r
            .choices
            .iter()
            .map(|&scope| ApprovalChoice { scope: scope.into(), label: choice_label(r.action, scope) })
            .collect();
        Self {
            id: r.id.clone(),
            subject: r.subject.into(),
            action: r.action.as_str().into(),
            resource: r.resource.clone(),
            conversation: r.conversation.clone(),
            tier: r.tier.into(),
            summary: r.summary.clone(),
            choices,
            consent: None,
        }
    }
}

fn choice_label(action: security::Action, scope: security::Scope) -> String {
    match scope {
        security::Scope::Once => "Allow once".into(),
        security::Scope::Conversation => "Allow in this conversation".into(),
        security::Scope::Always => match action {
            security::Action::ConversationDelete => "Always allow deleting conversations".into(),
            security::Action::DataExport => "Always allow this export".into(),
            security::Action::NoteDelete => "Always allow deleting notes".into(),
            other => format!("Always allow: {}", other.standing_label().to_lowercase()),
        },
    }
}

impl From<security::Grant> for Grant {
    fn from(g: security::Grant) -> Self {
        Self {
            label: g.action.standing_label().into(),
            id: g.id,
            subject: g.subject.into(),
            action: g.action.as_str().into(),
            resource: g.resource,
            scope: g.scope.into(),
            conversation: g.conversation,
            created_at: security::iso_utc(g.created_at_ms),
            expires_at: g.expires_at_ms.map(security::iso_utc),
        }
    }
}

impl From<omnia_store::AuditRow> for AuditEntry {
    fn from(r: omnia_store::AuditRow) -> Self {
        Self {
            seq: r.seq,
            at: security::iso_utc(r.at_ms),
            subject: r.subject,
            action: r.action,
            resource: r.resource,
            conversation: r.conversation,
            decision: r.decision,
            reason: r.reason,
            hash: r.hash,
        }
    }
}

impl From<security::ChainStatus> for AuditChain {
    fn from(s: security::ChainStatus) -> Self {
        let (problem, problem_seq) = match s.problem {
            None => (None, None),
            Some(ChainProblem::Edited { seq }) => (
                Some(format!("Entry {seq} no longer matches what was written: it was edited, or entries were moved.")),
                Some(seq),
            ),
            Some(ChainProblem::Missing { after_seq }) => (
                Some(format!("One or more entries after entry {after_seq} were removed or replaced.")),
                Some(after_seq + 1),
            ),
            Some(ChainProblem::EndChanged { last_seq }) => (
                Some(format!(
                    "The log ends at entry {last_seq}, but OMNIA recorded more: entries were cut off the end, or the record of the last entry was changed."
                )),
                Some(last_seq + 1),
            ),
        };
        Self {
            intact: problem.is_none(),
            rows: s.rows,
            problem,
            problem_seq,
            checked_at: security::iso_utc(s.checked_at_ms),
        }
    }
}
