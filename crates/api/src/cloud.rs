//! Cloud models (M3): the Anthropic key, the consent screen, the monthly
//! cap and usage, as the UI sees them.
//!
//! A cloud reply follows the approve-by-retry pattern of M2, with the
//! approval bound to the digest of the exact request body:
//! 1. `send_message` builds the request and, if it fits under the cap,
//!    returns `approval_required` with a [`CloudConsent`] that shows every
//!    byte of it.
//! 2. The user allows it once (or edits it, which closes the request).
//! 3. The UI sends again with the same choices; the core rebuilds the same
//!    bytes, the approval matches their digest, and only then is anything
//!    sent. Any other bytes would need a new approval.

use omnia_ai::anthropic::{self, CloudModel};
use omnia_ai::credentials::validate_anthropic_key;
use omnia_ai::{AiError, CredentialError};
use omnia_chat::router::{self, CloudState, NoRoute, RouteInput};
use omnia_chat::spend::NANO_PER_CENT;
use omnia_chat::{Budget, CloudPlan, Reservation, Route};
use omnia_security::{Action, Permit, Request, SecurityError, Subject as Actor};
use serde::Serialize;
use ts_rs::TS;

use crate::{Api, ApiError, ErrorCode, MessageRole};

/// Settings key of the monthly cap, in US cents. Missing means zero: no
/// cloud spending until the user sets a cap.
pub(crate) const CAP_KEY: &str = "cloud.monthly_cap_cents";
/// The resource a cap raise is authorized on.
const CAP_RESOURCE: &str = "cloud.monthly_cap";
const NO_CAP: &str =
    "No monthly spending cap is set for cloud models, so nothing can be sent to Claude yet. Set a cap in Settings.";
/// The highest cap accepted: $10,000 a month.
pub const MAX_CAP_CENTS: u32 = 1_000_000;

/// Whether cloud models can be used, and the month's spending.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CloudStatus {
    /// `anthropic`, the only cloud provider in V1.
    pub provider: String,
    pub key_saved: bool,
    /// Whether api.anthropic.com answered the last check; `null` before the
    /// first check. Only checked while a key is saved.
    pub online: Option<bool>,
    /// True when a cloud request can be made now.
    pub available: bool,
    /// Why not, written for the user, when `available` is false.
    pub unavailable_reason: Option<String>,
    pub models: Vec<CloudModelInfo>,
    /// The model offered by "Try with Claude".
    pub escalation_model: String,
    /// The date the prices were last checked against Anthropic's price list.
    pub prices_as_of: String,
    pub budget: BudgetInfo,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CloudModelInfo {
    pub id: String,
    pub label: String,
    /// US dollars per million tokens.
    pub input_usd_per_mtok: f64,
    pub output_usd_per_mtok: f64,
}

/// This month's cap. Amounts in billionths of a US dollar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BudgetInfo {
    pub cap_cents: u32,
    #[ts(type = "number")]
    pub spent_nano_usd: i64,
    /// Worst case of cloud replies still being written.
    #[ts(type = "number")]
    pub reserved_nano_usd: i64,
    #[ts(type = "number")]
    pub left_nano_usd: i64,
    /// When the month began and when the next one begins (ISO 8601, UTC;
    /// months follow this PC's local time).
    pub month_start: String,
    pub resets_at: String,
}

/// What the consent screen shows before a cloud request. `body` is every
/// byte that would be sent; the approval is bound to its digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CloudConsent {
    pub provider: String,
    pub provider_label: String,
    pub model: String,
    pub model_label: String,
    /// The address the request goes to.
    pub endpoint: String,
    /// The conversation as it would be sent, each message marked whether it
    /// is included. The user can leave messages out (Edit).
    pub messages: Vec<ConsentMessage>,
    /// The reply-length instruction the request carries as its system
    /// prompt, if any.
    pub instruction: Option<String>,
    /// The request body exactly as it will be sent.
    pub body: String,
    /// BLAKE3 of `body`, hex.
    pub payload_hash: String,
    #[ts(type = "number")]
    pub estimated_input_tokens: u64,
    /// The longest reply the request allows, from the reply length setting.
    #[ts(type = "number")]
    pub max_output_tokens: u64,
    /// The cost range: a one-token reply to the longest reply allowed.
    #[ts(type = "number")]
    pub cost_low_nano_usd: i64,
    #[ts(type = "number")]
    pub cost_high_nano_usd: i64,
    pub budget: BudgetInfo,
    /// Why this model was picked, in one line.
    pub route_reason: String,
    /// Ids of the messages left out, to send again with the approval.
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConsentMessage {
    /// `null` for the message being sent now, which cannot be left out.
    pub id: Option<String>,
    pub role: MessageRole,
    /// Exactly what the model reads for this message, attached notes included.
    pub text: String,
    /// Titles of the notes attached to the message, in order.
    pub attachments: Vec<String>,
    pub included: bool,
}

/// The result of testing the saved key.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KeyCheck {
    pub ok: bool,
    /// The same stable codes as a failed reply, such as `cloud_auth`.
    pub error_code: Option<String>,
    pub message: String,
}

/// One cloud request's usage, for Settings.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UsageEntry {
    pub id: String,
    /// ISO 8601, UTC.
    pub at: String,
    pub model: String,
    pub conversation_id: Option<String>,
    #[ts(type = "number")]
    pub input_tokens: u64,
    #[ts(type = "number")]
    pub output_tokens: u64,
    #[ts(type = "number")]
    pub cost_nano_usd: i64,
    pub estimated: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CloudUsage {
    pub budget: BudgetInfo,
    /// Requests made this month.
    #[ts(type = "number")]
    pub requests_this_month: u64,
    /// The latest requests, newest first.
    pub recent: Vec<UsageEntry>,
}

/// What a cloud send was approved for and holds against the cap.
pub(crate) struct Approved {
    pub permit: Permit,
    pub reservation: Reservation,
    pub key: String,
}

impl Api {
    /// Whether cloud models can be used now. While a key is saved this also
    /// checks that api.anthropic.com answers (no key, no content is sent).
    pub async fn cloud_status(&self) -> Result<CloudStatus, ApiError> {
        if self.anthropic_key()?.is_some() {
            let online = self.anthropic.reachable().await;
            *self.lock_online() = Some(online);
        }
        self.cloud_status_now()
    }

    /// Saves the Anthropic API key in Windows Credential Manager. The key
    /// is never returned, logged or stored anywhere else.
    pub async fn save_anthropic_key(&self, key: &str) -> Result<CloudStatus, ApiError> {
        let key = validate_anthropic_key(key).map_err(credential_error)?;
        self.security.authorize(
            Request::new(Actor::User, Action::CredentialWrite, anthropic::PROVIDER)
                .summary("Save the Anthropic API key."),
        )?;
        omnia_kernel::register_secret(key);
        self.secrets.set(anthropic::PROVIDER, key).map_err(credential_error)?;
        tracing::info!(provider = anthropic::PROVIDER, "API key saved");
        self.cloud_status().await
    }

    pub fn remove_anthropic_key(&self) -> Result<CloudStatus, ApiError> {
        self.security.authorize(
            Request::new(Actor::User, Action::CredentialWrite, anthropic::PROVIDER)
                .summary("Remove the Anthropic API key."),
        )?;
        self.secrets.delete(anthropic::PROVIDER).map_err(credential_error)?;
        *self.lock_online() = None;
        tracing::info!(provider = anthropic::PROVIDER, "API key removed");
        self.cloud_status_now()
    }

    /// Checks that Anthropic accepts the saved key. Sends the key and no
    /// content.
    pub async fn check_anthropic_key(&self) -> Result<KeyCheck, ApiError> {
        self.security.authorize(
            Request::new(Actor::User, Action::ProviderCheck, anthropic::PROVIDER)
                .summary("Check the Anthropic API key with Anthropic."),
        )?;
        let Some(key) = self.anthropic_key()? else {
            return Ok(KeyCheck { ok: false, error_code: Some("no_key".into()), message: AiError::NoKey.to_string() });
        };
        let result = self.anthropic.check_key(&key).await;
        *self.lock_online() = Some(!matches!(result, Err(AiError::CloudUnreachable)));
        Ok(match result {
            Ok(()) => KeyCheck { ok: true, error_code: None, message: "Anthropic accepted the key.".into() },
            Err(e) => {
                KeyCheck { ok: false, error_code: Some(omnia_chat::error_code(&e).into()), message: e.to_string() }
            }
        })
    }

    /// Sets the monthly cap for cloud models. Lowering it is an ordinary
    /// settings change; raising it is critical and asks every time, bound
    /// to the new amount.
    pub fn set_spend_cap(&self, cents: u32) -> Result<CloudStatus, ApiError> {
        if cents > MAX_CAP_CENTS {
            return Err(ApiError::new(
                ErrorCode::InvalidInput,
                format!("The cap can be at most {} a month.", usd(i64::from(MAX_CAP_CENTS) * NANO_PER_CENT)),
            ));
        }
        let current = self.cap_cents()?;
        if cents > current {
            let summary = format!(
                "Raise the monthly spending cap for cloud models from {} to {}.",
                usd(i64::from(current) * NANO_PER_CENT),
                usd(i64::from(cents) * NANO_PER_CENT)
            );
            self.security.authorize(
                Request::new(Actor::User, Action::SpendCapRaise, CAP_RESOURCE)
                    .bound_to(cents.to_string())
                    .summary(summary)
                    .recording_ask(),
            )?;
            self.store.set_setting(CAP_KEY, &cents.to_string())?;
        } else if cents < current {
            self.write_setting(CAP_KEY, &cents.to_string())?;
        }
        tracing::info!(cents, "monthly cloud cap set");
        self.cloud_status_now()
    }

    /// This month's spending and the latest cloud requests.
    pub fn cloud_usage(&self) -> Result<CloudUsage, ApiError> {
        let budget = self.budget()?;
        let (_, requests_this_month) = self.store.usage_total_since(budget.month_start_ms)?;
        let recent = self
            .store
            .recent_usage(50)?
            .into_iter()
            .map(|u| UsageEntry {
                id: u.id,
                at: omnia_security::iso_utc(u.at_ms),
                model: u.model,
                conversation_id: u.conversation_id,
                input_tokens: u.input_tokens + u.cache_read_tokens + u.cache_write_tokens,
                output_tokens: u.output_tokens,
                cost_nano_usd: u.cost_nano_usd,
                estimated: u.estimated,
            })
            .collect();
        Ok(CloudUsage { budget: budget.into(), requests_this_month, recent })
    }

    pub(crate) fn cloud_status_now(&self) -> Result<CloudStatus, ApiError> {
        let state = self.cloud_state()?;
        let unavailable = match router::cloud_available(state) {
            Ok(()) => None,
            Err(e) => Some(self.explain(&e)?),
        };
        Ok(CloudStatus {
            provider: anthropic::PROVIDER.into(),
            key_saved: state.key_saved,
            online: state.online,
            available: unavailable.is_none(),
            unavailable_reason: unavailable,
            models: anthropic::MODELS.iter().map(CloudModelInfo::from).collect(),
            escalation_model: anthropic::MODELS[0].id.into(),
            prices_as_of: anthropic::PRICES_AS_OF.into(),
            budget: self.budget()?.into(),
        })
    }

    /// Decides where a message goes. Errors explain why a cloud model cannot
    /// be used; local models always route.
    pub(crate) fn route(
        &self,
        provider: &str,
        model: &str,
        new_conversation: bool,
        escalation: bool,
    ) -> Result<Route, ApiError> {
        let local_default = self.store.get_setting(crate::DEFAULT_MODEL_KEY)?;
        let cloud = if provider == anthropic::PROVIDER {
            self.cloud_state()?
        } else {
            CloudState { key_saved: false, online: None, cap_reached: false }
        };
        router::route(&RouteInput {
            provider,
            model: model.trim(),
            new_conversation,
            local_default: local_default.as_deref(),
            escalation,
            cloud,
        })
        .map_err(|e| {
            let code = match e {
                NoRoute::UnknownModel(_) | NoRoute::UnknownProvider(_) => ErrorCode::InvalidInput,
                NoRoute::CapReached => ErrorCode::SpendCap,
                NoRoute::NoKey | NoRoute::Offline => ErrorCode::CloudUnavailable,
            };
            match self.explain(&e) {
                Ok(message) => ApiError::new(code, message),
                Err(storage) => storage,
            }
        })
    }

    /// Why the cloud cannot be used, for the user. A cap that was never set
    /// reads differently from one that is used up.
    fn explain(&self, reason: &NoRoute) -> Result<String, ApiError> {
        if *reason == NoRoute::CapReached && self.cap_cents()? == 0 {
            return Ok(NO_CAP.into());
        }
        Ok(reason.to_string())
    }

    /// The consent gate of a cloud request: refuses it if its worst case does
    /// not fit under the cap, asks the user about these exact bytes, and
    /// once they are approved holds the worst case against the cap.
    pub(crate) fn approve_cloud(
        &self,
        plan: &CloudPlan,
        route: &Route,
        conversation_id: Option<&str>,
        exclude: &[String],
    ) -> Result<Approved, ApiError> {
        let model = anthropic::model(&plan.request.model).ok_or_else(|| {
            ApiError::new(ErrorCode::InvalidInput, NoRoute::UnknownModel(route.model.clone()).to_string())
        })?;
        let (low, high) = model.estimate(plan.request.estimated_input_tokens, plan.request.max_output_tokens);
        let budget = self.budget()?;
        if !budget.allows(high) {
            return Err(over_cap(budget, high));
        }
        let key = self
            .anthropic_key()?
            .ok_or_else(|| ApiError::new(ErrorCode::CloudUnavailable, NoRoute::NoKey.to_string()))?;

        let mut request = Request::new(Actor::User, Action::ProviderSend, anthropic::PROVIDER)
            .bound_to(plan.request.hash.clone())
            .recording_ask()
            .summary(format!(
                "Send this conversation to Anthropic ({}). It may cost {} to {}.",
                model.label,
                usd(low),
                usd(high)
            ));
        if let Some(id) = conversation_id {
            request = request.in_conversation(id);
        }
        let permit = match self.security.authorize(request) {
            Ok(permit) => permit,
            Err(SecurityError::NeedsApproval(asked)) => {
                let mut error = ApiError::from(SecurityError::NeedsApproval(asked));
                if let Some(approval) = error.approval.as_mut() {
                    approval.consent = Some(Box::new(CloudConsent {
                        provider: anthropic::PROVIDER.into(),
                        provider_label: "Anthropic".into(),
                        model: model.id.into(),
                        model_label: model.label.into(),
                        endpoint: self
                            .anthropic
                            .base_url()
                            .join("v1/messages")
                            .map(|u| u.to_string())
                            .unwrap_or_default(),
                        messages: plan
                            .turns
                            .iter()
                            .map(|t| ConsentMessage {
                                id: t.message_id.clone(),
                                role: match t.role {
                                    omnia_ai::Role::User => MessageRole::User,
                                    omnia_ai::Role::Assistant => MessageRole::Assistant,
                                },
                                text: t.text.clone(),
                                attachments: t.attachments.clone(),
                                included: t.included,
                            })
                            .collect(),
                        instruction: plan.request.system.clone(),
                        body: plan.request.body.clone(),
                        payload_hash: plan.request.hash.clone(),
                        estimated_input_tokens: plan.request.estimated_input_tokens,
                        max_output_tokens: plan.request.max_output_tokens,
                        cost_low_nano_usd: low,
                        cost_high_nano_usd: high,
                        budget: budget.into(),
                        route_reason: route.reason.clone(),
                        exclude: exclude.to_vec(),
                    }));
                }
                return Err(error);
            }
            Err(e) => return Err(e.into()),
        };
        let reservation = self
            .spending
            .reserve(&self.store, self.cap_nano()?, self.security.now_ms(), high)?
            .map_err(|over| over_cap(over.budget, over.worst_case_nano))?;
        omnia_kernel::register_secret(&key);
        Ok(Approved { permit, reservation, key })
    }

    /// Notes what a cloud reply's failure says about the connection.
    pub(crate) fn note_cloud_outcome(&self, error_code: Option<&str>) {
        match error_code {
            Some("cloud_unreachable") => *self.lock_online() = Some(false),
            Some(_) => {}
            None => *self.lock_online() = Some(true),
        }
    }

    fn cloud_state(&self) -> Result<CloudState, ApiError> {
        Ok(CloudState {
            key_saved: self.anthropic_key()?.is_some(),
            online: *self.lock_online(),
            cap_reached: self.budget()?.reached(),
        })
    }

    pub(crate) fn anthropic_key(&self) -> Result<Option<String>, ApiError> {
        match self.secrets.get(anthropic::PROVIDER) {
            Ok(key) => Ok(key),
            // Not Windows: no keys, no cloud, nothing to report.
            Err(CredentialError::Unavailable) => Ok(None),
            Err(e) => Err(credential_error(e)),
        }
    }

    pub(crate) fn cap_cents(&self) -> Result<u32, ApiError> {
        Ok(self.store.get_setting(CAP_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    fn cap_nano(&self) -> Result<i64, ApiError> {
        Ok(i64::from(self.cap_cents()?) * NANO_PER_CENT)
    }

    fn budget(&self) -> Result<Budget, ApiError> {
        Ok(self.spending.budget(&self.store, self.cap_nano()?, self.security.now_ms())?)
    }

    fn lock_online(&self) -> std::sync::MutexGuard<'_, Option<bool>> {
        self.online.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn over_cap(budget: Budget, worst_case: i64) -> ApiError {
    let message = if budget.cap_nano == 0 {
        NO_CAP.to_owned()
    } else {
        format!(
            "This request could cost up to {}, but only {} is left of this month's {} cap. Raise the cap in Settings, leave out some messages, or use a local model.",
            usd(worst_case),
            usd(budget.left_nano()),
            usd(budget.cap_nano)
        )
    };
    ApiError::new(ErrorCode::SpendCap, message)
}

fn credential_error(e: CredentialError) -> ApiError {
    let code = match e {
        CredentialError::Malformed => ErrorCode::InvalidInput,
        CredentialError::Store(_) | CredentialError::Unavailable => ErrorCode::Credentials,
    };
    ApiError::new(code, e.to_string())
}

/// US dollars for people: cents when it is at least a cent, otherwise four
/// decimals so small costs do not show as zero.
pub fn usd(nano: i64) -> String {
    let dollars = nano as f64 / 1e9;
    if nano == 0 || nano.abs() >= NANO_PER_CENT { format!("${dollars:.2}") } else { format!("${dollars:.4}") }
}

impl From<&CloudModel> for CloudModelInfo {
    fn from(m: &CloudModel) -> Self {
        // Prices are stored per token in billionths of a dollar, which is
        // the same number as dollars per million tokens times 1000.
        Self {
            id: m.id.into(),
            label: m.label.into(),
            input_usd_per_mtok: m.prices.input as f64 / 1000.0,
            output_usd_per_mtok: m.prices.output as f64 / 1000.0,
        }
    }
}

impl From<Budget> for BudgetInfo {
    fn from(b: Budget) -> Self {
        Self {
            cap_cents: u32::try_from(b.cap_nano / NANO_PER_CENT).unwrap_or(u32::MAX),
            spent_nano_usd: b.spent_nano,
            reserved_nano_usd: b.reserved_nano,
            left_nano_usd: b.left_nano(),
            month_start: omnia_security::iso_utc(b.month_start_ms),
            resets_at: omnia_security::iso_utc(b.next_month_ms),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::usd;

    #[test]
    fn amounts_read_naturally() {
        assert_eq!(usd(0), "$0.00");
        assert_eq!(usd(3_400_000), "$0.0034");
        assert_eq!(usd(10_000_000), "$0.01");
        assert_eq!(usd(1_234_000_000), "$1.23");
        assert_eq!(usd(500 * 10_000_000), "$5.00");
    }
}
