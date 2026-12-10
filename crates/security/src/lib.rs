//! Platform layer: permissions and the audit log.
//!
//! Every sensitive action in the core passes through [`Security::authorize`].
//! It looks the action up in the [policy table](policy::rule), checks for an
//! approval, records the decision in the hash-chained audit log, and only
//! then returns a [`Permit`]: a token nothing outside this crate can create,
//! which domain code requires before it acts.
//!
//! Approvals only ever answer a request this crate created. The UI cannot
//! create a grant of its own, pick the action or resource it covers, or
//! choose a scope the request did not offer, and a critical action can only
//! ever be allowed once.

mod chain;
pub mod policy;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use omnia_store::{AuditQuery, AuditRow, GrantRow, NewAuditRow, Store, StoreError};

pub use chain::{ChainProblem, ChainStatus, iso_utc};
pub use policy::{Action, Rule, Scope, Subject, Tier};

/// How long an approval request can wait for an answer.
pub const REQUEST_TTL_MS: i64 = 10 * 60 * 1000;
/// How long an "allow once" approval waits for the action to be retried.
pub const ONCE_TTL_MS: i64 = 2 * 60 * 1000;

/// Milliseconds since the Unix epoch.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum SecurityError {
    /// The action needs the user's approval first. Not a failure: show the
    /// request, then try the action again if it was allowed.
    #[error("This needs your approval first.")]
    NeedsApproval(Box<ApprovalRequest>),
    /// The policy never allows this subject to do this.
    #[error("{} is not allowed to {}.", subject_label(*.subject), .action.as_str())]
    Forbidden { subject: Subject, action: Action },
    #[error("This approval request is no longer open. Try the action again.")]
    UnknownRequest,
    #[error("That choice is not available for this request.")]
    ScopeNotOffered,
    #[error("There is no active permission with that id.")]
    UnknownGrant,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("The file could not be written: {0}")]
    Io(#[from] std::io::Error),
}

fn subject_label(subject: Subject) -> &'static str {
    match subject {
        Subject::User => "You are",
        Subject::Assistant => "The assistant is",
    }
}

/// What a caller wants to do.
#[derive(Debug, Clone)]
pub struct Request {
    pub subject: Subject,
    pub action: Action,
    pub resource: String,
    /// The conversation the action happens in, if any.
    pub conversation: Option<String>,
    /// A digest of exactly what the action will do (for example the payload
    /// sent to a provider). An approval given for one binding never covers
    /// another.
    pub binding: Option<String>,
    /// A sentence for the approval prompt. It may contain user content (a
    /// conversation title), so it is shown but never logged or recorded.
    pub summary: String,
    /// Also record the question itself, not only the answer. Used for cloud
    /// requests, so the log shows every proposal to send data off the PC.
    pub record_ask: bool,
}

impl Request {
    pub fn new(subject: Subject, action: Action, resource: impl Into<String>) -> Self {
        Self {
            subject,
            action,
            resource: resource.into(),
            conversation: None,
            binding: None,
            summary: String::new(),
            record_ask: false,
        }
    }
    pub fn in_conversation(mut self, conversation: impl Into<String>) -> Self {
        self.conversation = Some(conversation.into());
        self
    }
    pub fn bound_to(mut self, binding: impl Into<String>) -> Self {
        self.binding = Some(binding.into());
        self
    }
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }
    pub fn recording_ask(mut self) -> Self {
        self.record_ask = true;
        self
    }
}

/// A request waiting for the user's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub id: String,
    pub subject: Subject,
    pub action: Action,
    pub resource: String,
    pub conversation: Option<String>,
    pub tier: Tier,
    /// The only scopes an answer may use.
    pub choices: Vec<Scope>,
    pub summary: String,
    binding: Option<String>,
    created_at_ms: i64,
}

/// The user's answer to an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allow(Scope),
    Deny,
    /// The user changed what the request would do (for example dropped a
    /// message from a cloud payload). This request is closed like a denial;
    /// the changed action asks again with its own binding.
    Edit,
}

/// Proof that one action was authorized and recorded. Only this crate can
/// make one; domain code asks for it before acting.
#[derive(Debug)]
pub struct Permit {
    action: Action,
    resource: String,
    /// The digest the approval was given for, if the request was bound.
    binding: Option<String>,
    /// The audit row that records the decision.
    audit_seq: i64,
}

impl Permit {
    pub fn action(&self) -> Action {
        self.action
    }
    pub fn resource(&self) -> &str {
        &self.resource
    }
    pub fn audit_seq(&self) -> i64 {
        self.audit_seq
    }
    /// The exact payload digest this permit was given for, if any. A
    /// provider sends only bytes that hash to it.
    pub fn binding(&self) -> Option<&str> {
        self.binding.as_deref()
    }
    /// True if this permit is for exactly this action on this resource.
    pub fn covers(&self, action: Action, resource: &str) -> bool {
        self.action == action && self.resource == resource
    }
}

/// A standing grant, as listed in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub subject: Subject,
    pub action: Action,
    /// The resource, or `*` for any.
    pub resource: String,
    pub scope: Scope,
    pub conversation: Option<String>,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
}

#[derive(Debug, Clone)]
struct OnceApproval {
    subject: Subject,
    action: Action,
    resource: String,
    conversation: Option<String>,
    binding: Option<String>,
    expires_at_ms: i64,
}

pub struct Security {
    store: Arc<Store>,
    clock: Clock,
    pending: Mutex<HashMap<String, ApprovalRequest>>,
    once: Mutex<Vec<OnceApproval>>,
    chain: Mutex<ChainStatus>,
}

impl Security {
    /// Opens the security service and checks the audit chain.
    pub fn open(store: Arc<Store>) -> Result<Self, SecurityError> {
        Self::with_clock(store, Arc::new(system_now_ms))
    }

    pub fn with_clock(store: Arc<Store>, clock: Clock) -> Result<Self, SecurityError> {
        let chain = chain::verify(&store, clock())?;
        Ok(Self { store, clock, pending: Mutex::default(), once: Mutex::default(), chain: Mutex::new(chain) })
    }

    /// Decides whether `request` may happen now, records the decision, and
    /// returns a permit if it may.
    pub fn authorize(&self, request: Request) -> Result<Permit, SecurityError> {
        let now = (self.clock)();
        let tier = match policy::rule(request.subject, request.action, &request.resource) {
            Rule::Forbidden => {
                self.record(&request, "deny", "forbidden by policy", now)?;
                return Err(SecurityError::Forbidden { subject: request.subject, action: request.action });
            }
            Rule::Tier(tier) => tier,
        };
        if tier == Tier::Ordinary {
            return self.permit(&request, "ordinary", now);
        }
        if self.take_once(&request, now) {
            return self.permit(&request, "approved once", now);
        }
        if tier == Tier::Sensitive
            && let Some(grant) = self.matching_grant(&request, now)?
        {
            return self.permit(&request, &format!("grant {}", grant.id), now);
        }
        let approval = ApprovalRequest {
            id: uuid::Uuid::now_v7().to_string(),
            subject: request.subject,
            action: request.action,
            resource: request.resource,
            conversation: request.conversation.clone(),
            tier,
            choices: policy::choices(tier, request.conversation.is_some()),
            summary: request.summary,
            binding: request.binding,
            created_at_ms: now,
        };
        if request.record_ask {
            let asked = Request {
                subject: approval.subject,
                action: approval.action,
                resource: approval.resource.clone(),
                conversation: approval.conversation.clone(),
                binding: None,
                summary: String::new(),
                record_ask: true,
            };
            self.record(&asked, "ask", "approval requested", now)?;
        }
        let mut pending = lock(&self.pending);
        pending.retain(|_, r| now - r.created_at_ms < REQUEST_TTL_MS);
        pending.insert(approval.id.clone(), approval.clone());
        tracing::info!(action = approval.action.as_str(), tier = tier.as_str(), "approval requested");
        Err(SecurityError::NeedsApproval(Box::new(approval)))
    }

    /// Records the user's answer to an open request. Returns the standing
    /// grant it created, if any. An answer with a scope the request did not
    /// offer is refused and recorded as a denial.
    pub fn answer(&self, request_id: &str, answer: Answer) -> Result<Option<Grant>, SecurityError> {
        let now = (self.clock)();
        let request = lock(&self.pending)
            .remove(request_id)
            .filter(|r| now - r.created_at_ms < REQUEST_TTL_MS)
            .ok_or(SecurityError::UnknownRequest)?;
        let as_request = Request {
            subject: request.subject,
            action: request.action,
            resource: request.resource.clone(),
            conversation: request.conversation.clone(),
            binding: request.binding.clone(),
            summary: String::new(),
            record_ask: false,
        };
        let scope = match answer {
            Answer::Deny => {
                self.record(&as_request, "deny", "denied by user", now)?;
                return Ok(None);
            }
            Answer::Edit => {
                self.record(&as_request, "deny", "changed before sending", now)?;
                return Ok(None);
            }
            Answer::Allow(scope) => scope,
        };
        if !request.choices.contains(&scope) {
            self.record(&as_request, "deny", &format!("refused scope {}", scope.as_str()), now)?;
            return Err(SecurityError::ScopeNotOffered);
        }
        if scope == Scope::Once {
            lock(&self.once).push(OnceApproval {
                subject: request.subject,
                action: request.action,
                resource: request.resource,
                conversation: request.conversation,
                binding: request.binding,
                expires_at_ms: now + ONCE_TTL_MS,
            });
            return Ok(None);
        }
        let grant = Grant {
            id: uuid::Uuid::now_v7().to_string(),
            subject: request.subject,
            action: request.action,
            resource: policy::standing_resource(request.action, &request.resource),
            scope,
            conversation: if scope == Scope::Conversation { request.conversation } else { None },
            created_at_ms: now,
            expires_at_ms: None,
        };
        self.store.insert_grant(&GrantRow {
            id: grant.id.clone(),
            subject: grant.subject.as_str().into(),
            action: grant.action.as_str().into(),
            resource: grant.resource.clone(),
            scope: scope.as_str().into(),
            conversation: grant.conversation.clone(),
            created_at_ms: now,
            expires_at_ms: None,
            revoked_at_ms: None,
        })?;
        self.append(
            Subject::User,
            "permission.grant",
            &grant_resource(&grant.action, &grant.resource),
            grant.conversation.as_deref(),
            "allow",
            &format!("{} grant {}", scope.as_str(), grant.id),
            now,
        )?;
        tracing::info!(action = grant.action.as_str(), scope = scope.as_str(), "permission granted");
        Ok(Some(grant))
    }

    /// Withdraws a standing grant. The next matching action asks again.
    pub fn revoke(&self, subject: Subject, grant_id: &str) -> Result<Grant, SecurityError> {
        if !self.grants()?.iter().any(|g| g.id == grant_id) {
            return Err(SecurityError::UnknownGrant);
        }
        let permit = self.authorize(Request::new(subject, Action::PermissionRevoke, grant_id))?;
        let row = self.store.revoke_grant(permit.resource(), (self.clock)())?.ok_or(SecurityError::UnknownGrant)?;
        let grant = to_grant(row).ok_or(SecurityError::UnknownGrant)?;
        tracing::info!(action = grant.action.as_str(), "permission revoked");
        Ok(grant)
    }

    /// Active standing grants, newest first.
    pub fn grants(&self) -> Result<Vec<Grant>, SecurityError> {
        Ok(self.store.active_grants((self.clock)())?.into_iter().filter_map(to_grant).collect())
    }

    /// The newest audit rows matching `query`.
    pub fn audit_rows(&self, query: &AuditQuery) -> Result<Vec<AuditRow>, SecurityError> {
        Ok(self.store.audit_rows(query)?)
    }

    /// Action names present in the log.
    pub fn audit_actions(&self) -> Result<Vec<String>, SecurityError> {
        Ok(self.store.audit_actions()?)
    }

    /// The result of the last chain check (made when OMNIA started, or by
    /// [`Self::verify_chain`]).
    pub fn chain_status(&self) -> ChainStatus {
        lock(&self.chain).clone()
    }

    /// Checks the whole chain again.
    pub fn verify_chain(&self) -> Result<ChainStatus, SecurityError> {
        let status = chain::verify(&self.store, (self.clock)())?;
        *lock(&self.chain) = status.clone();
        Ok(status)
    }

    /// Writes the whole audit log as CSV. The caller must hold a permit for
    /// exporting it. Returns the number of rows written.
    pub fn export_audit_csv(&self, permit: &Permit, out: &mut impl std::io::Write) -> Result<i64, SecurityError> {
        assert!(
            permit.covers(Action::DataExport, AUDIT_LOG_RESOURCE)
                || permit.covers(Action::DataExport, ALL_DATA_RESOURCE),
            "export needs a data.export permit"
        );
        chain::write_csv(&self.store, out)
    }

    pub fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    fn permit(&self, request: &Request, reason: &str, now: i64) -> Result<Permit, SecurityError> {
        let row = self.record(request, "allow", reason, now)?;
        Ok(Permit {
            action: request.action,
            resource: request.resource.clone(),
            binding: request.binding.clone(),
            audit_seq: row.seq,
        })
    }

    fn record(&self, request: &Request, decision: &str, reason: &str, now: i64) -> Result<AuditRow, SecurityError> {
        self.append(
            request.subject,
            request.action.as_str(),
            &request.resource,
            request.conversation.as_deref(),
            decision,
            reason,
            now,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn append(
        &self,
        subject: Subject,
        action: &str,
        resource: &str,
        conversation: Option<&str>,
        decision: &str,
        reason: &str,
        now: i64,
    ) -> Result<AuditRow, SecurityError> {
        let row = NewAuditRow {
            at_ms: now,
            subject: subject.as_str().into(),
            action: action.into(),
            resource: resource.into(),
            conversation: conversation.map(Into::into),
            decision: decision.into(),
            reason: reason.into(),
        };
        Ok(self.store.append_audit(&row, |seq, prev| chain::row_hash(seq, prev, &row))?)
    }

    fn take_once(&self, request: &Request, now: i64) -> bool {
        let mut once = lock(&self.once);
        once.retain(|o| o.expires_at_ms > now);
        let found = once.iter().position(|o| {
            o.subject == request.subject
                && o.action == request.action
                && o.resource == request.resource
                && o.conversation == request.conversation
                && o.binding == request.binding
        });
        found.map(|i| once.remove(i)).is_some()
    }

    fn matching_grant(&self, request: &Request, now: i64) -> Result<Option<Grant>, SecurityError> {
        // A binding pins an approval to one exact payload; standing grants
        // never cover bound requests.
        if request.binding.is_some() {
            return Ok(None);
        }
        let rows = self.store.active_grants_for(request.subject.as_str(), request.action.as_str(), now)?;
        Ok(rows.into_iter().filter_map(to_grant).find(|g| {
            (g.resource == policy::ANY_RESOURCE || g.resource == request.resource)
                && match g.scope {
                    Scope::Always => true,
                    Scope::Conversation => g.conversation.is_some() && g.conversation == request.conversation,
                    Scope::Once => false,
                }
        }))
    }
}

/// The resource name for exporting the audit log.
pub const AUDIT_LOG_RESOURCE: &str = "audit_log";
/// The resource of a full export of everything OMNIA holds (M5).
pub const ALL_DATA_RESOURCE: &str = "all";
/// The resource of a diagnostic report with the log files (M5).
pub const DIAGNOSTICS_RESOURCE: &str = "diagnostics";

fn grant_resource(action: &Action, resource: &str) -> String {
    format!("{} {}", action.as_str(), resource)
}

/// Rows with names this build does not know are ignored rather than trusted.
fn to_grant(row: GrantRow) -> Option<Grant> {
    Some(Grant {
        subject: Subject::parse(&row.subject)?,
        action: Action::parse(&row.action)?,
        scope: Scope::parse(&row.scope)?,
        id: row.id,
        resource: row.resource,
        conversation: row.conversation,
        created_at_ms: row.created_at_ms,
        expires_at_ms: row.expires_at_ms,
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn system_now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or_default()
}
