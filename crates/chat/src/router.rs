//! The model router: rules only (decision G6 of the V1 plan), so every
//! choice can be tested and explained in one line.
//!
//! Rules, in order:
//! 1. The conversation's own choice of model wins. A new conversation starts
//!    with the local default.
//! 2. A cloud model is only used when the user picked it for this
//!    conversation, or approved it as a one-off after a local reply failed
//!    ("Try with Claude"). The router never switches to the cloud by itself.
//! 3. Without a saved key, while offline, or with the month's cap used up,
//!    cloud models are not offered and a cloud request is refused with the
//!    reason; local models keep working.
//!
//! Every cloud request still needs the user's approval of its exact payload
//! (the consent screen). Routing only decides where a request would go.

use omnia_ai::anthropic;

use crate::OLLAMA_PROVIDER;

/// What the router knows when a message is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteInput<'a> {
    /// The provider and model asked for: the conversation's choice, or the
    /// one picked for a new conversation.
    pub provider: &'a str,
    pub model: &'a str,
    /// True when this conversation does not exist yet.
    pub new_conversation: bool,
    /// The local model new conversations start with, if any.
    pub local_default: Option<&'a str>,
    /// True for a one-off cloud retry after a local reply failed.
    pub escalation: bool,
    pub cloud: CloudState,
}

/// Whether a cloud model can be used right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloudState {
    pub key_saved: bool,
    /// `None` until the first check; then whether api.anthropic.com answered.
    pub online: Option<bool>,
    /// Nothing is left of this month's cap.
    pub cap_reached: bool,
}

/// Where a request goes, and why, in one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub provider: String,
    pub model: String,
    pub cloud: bool,
    pub reason: String,
}

/// Why a request cannot go where it was asked to.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoRoute {
    #[error("Add an Anthropic API key in Settings to use Claude. Local models still work.")]
    NoKey,
    #[error("This PC seems to be offline, so Claude cannot be reached. Local models still work.")]
    Offline,
    #[error("This month's spending cap for cloud models is used up. Raise it in Settings, or use a local model.")]
    CapReached,
    #[error("OMNIA does not offer the model \"{0}\".")]
    UnknownModel(String),
    #[error("OMNIA does not know the provider \"{0}\".")]
    UnknownProvider(String),
}

pub fn route(input: &RouteInput<'_>) -> Result<Route, NoRoute> {
    match input.provider {
        OLLAMA_PROVIDER => {
            let why = if input.new_conversation && input.local_default == Some(input.model) {
                "default for new conversations"
            } else if input.new_conversation {
                "picked for this new conversation"
            } else {
                "chosen for this conversation"
            };
            Ok(Route {
                provider: OLLAMA_PROVIDER.into(),
                model: input.model.into(),
                cloud: false,
                reason: format!("Local: {}, {why}", input.model),
            })
        }
        anthropic::PROVIDER => {
            if anthropic::model(input.model).is_none() {
                return Err(NoRoute::UnknownModel(input.model.into()));
            }
            cloud_available(input.cloud)?;
            let why = if input.escalation {
                "proposed after the local reply failed, approved by you"
            } else {
                "chosen for this conversation, approved by you"
            };
            Ok(Route {
                provider: anthropic::PROVIDER.into(),
                model: input.model.into(),
                cloud: true,
                reason: format!("Cloud: {}, {why}", input.model),
            })
        }
        other => Err(NoRoute::UnknownProvider(other.into())),
    }
}

/// Whether cloud models can be offered at all right now.
pub fn cloud_available(cloud: CloudState) -> Result<(), NoRoute> {
    if !cloud.key_saved {
        return Err(NoRoute::NoKey);
    }
    if cloud.online == Some(false) {
        return Err(NoRoute::Offline);
    }
    if cloud.cap_reached {
        return Err(NoRoute::CapReached);
    }
    Ok(())
}

/// The cloud model the router proposes when a local reply failed, if cloud
/// models are available. Only a proposal: the user decides.
pub fn escalation_proposal(last_reply_failed_locally: bool, cloud: CloudState) -> Option<&'static str> {
    (last_reply_failed_locally && cloud_available(cloud).is_ok()).then_some(anthropic::MODELS[0].id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: CloudState = CloudState { key_saved: true, online: Some(true), cap_reached: false };

    fn input<'a>(provider: &'a str, model: &'a str) -> RouteInput<'a> {
        RouteInput {
            provider,
            model,
            new_conversation: false,
            local_default: Some("qwen3:8b"),
            escalation: false,
            cloud: READY,
        }
    }

    #[test]
    fn local_routes_explain_where_the_choice_came_from() {
        let new = RouteInput { new_conversation: true, ..input("ollama", "qwen3:8b") };
        assert_eq!(route(&new).unwrap().reason, "Local: qwen3:8b, default for new conversations");
        let picked = RouteInput { new_conversation: true, ..input("ollama", "llama3.2:3b") };
        assert_eq!(route(&picked).unwrap().reason, "Local: llama3.2:3b, picked for this new conversation");
        let existing = route(&input("ollama", "llama3.2:3b")).unwrap();
        assert_eq!(existing.reason, "Local: llama3.2:3b, chosen for this conversation");
        assert!(!existing.cloud);
    }

    #[test]
    fn local_models_work_whatever_the_cloud_state() {
        for cloud in [
            CloudState { key_saved: false, online: None, cap_reached: false },
            CloudState { key_saved: true, online: Some(false), cap_reached: false },
            CloudState { key_saved: true, online: Some(true), cap_reached: true },
        ] {
            assert!(route(&RouteInput { cloud, ..input("ollama", "qwen3:8b") }).is_ok());
        }
    }

    #[test]
    fn cloud_needs_a_key_a_connection_and_budget() {
        let ok = route(&input("anthropic", "claude-opus-5-5")).unwrap();
        assert!(ok.cloud);
        assert_eq!(ok.reason, "Cloud: claude-opus-5-5, chosen for this conversation, approved by you");

        let with = |cloud| route(&RouteInput { cloud, ..input("anthropic", "claude-opus-5-5") });
        assert_eq!(with(CloudState { key_saved: false, ..READY }), Err(NoRoute::NoKey));
        assert_eq!(with(CloudState { online: Some(false), ..READY }), Err(NoRoute::Offline));
        assert!(with(CloudState { online: None, ..READY }).is_ok(), "not checked yet: the request itself will tell");
        assert_eq!(with(CloudState { cap_reached: true, ..READY }), Err(NoRoute::CapReached));
    }

    #[test]
    fn escalation_is_a_proposal_with_its_own_reason() {
        assert_eq!(escalation_proposal(true, READY), Some("claude-opus-5-5"));
        assert_eq!(escalation_proposal(false, READY), None, "nothing failed");
        assert_eq!(escalation_proposal(true, CloudState { key_saved: false, ..READY }), None);
        assert_eq!(escalation_proposal(true, CloudState { cap_reached: true, ..READY }), None);

        let escalated = route(&RouteInput { escalation: true, ..input("anthropic", "claude-opus-5-5") }).unwrap();
        assert_eq!(escalated.reason, "Cloud: claude-opus-5-5, proposed after the local reply failed, approved by you");
    }

    #[test]
    fn unknown_models_and_providers_are_refused() {
        assert_eq!(route(&input("anthropic", "gpt-5")), Err(NoRoute::UnknownModel("gpt-5".into())));
        assert_eq!(route(&input("openai", "gpt-5")), Err(NoRoute::UnknownProvider("openai".into())));
    }
}
