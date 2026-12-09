use omnia_kernel::EgressError;

/// Why a request to a model provider failed. Each message says what happened
/// and, where there is one, what the user can do about it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error(transparent)]
    Egress(#[from] EgressError),

    #[error(
        "Ollama is not running at {address}. Start Ollama (it runs in the Windows tray), or check the address in Settings."
    )]
    Unreachable { address: String },

    #[error(
        "The model \"{model}\" is not installed in Ollama. Install it from a terminal with the ollama pull command, or pick another model."
    )]
    ModelNotFound { model: String },

    #[error("Ollama reported an error: {message}")]
    Ollama { message: String },

    #[error("Ollama stopped responding: nothing arrived for {seconds} seconds.")]
    Stalled { seconds: u64 },

    #[error("The connection to Ollama closed before the reply was finished.")]
    Interrupted,

    #[error("The service at {address} did not answer like Ollama does ({detail}). Check the address in Settings.")]
    NotOllama { address: String, detail: String },

    #[error("No Anthropic API key is saved. Add one in Settings, under Cloud models.")]
    NoKey,

    #[error("{0}")]
    Credential(#[from] crate::CredentialError),

    #[error("OMNIA does not know the model \"{model}\", so it cannot work out its price. Pick another model.")]
    UnknownModel { model: String },

    #[error("Could not reach api.anthropic.com. Check the internet connection; local models still work.")]
    CloudUnreachable,

    #[error("Anthropic did not accept the API key. Check or replace it in Settings, under Cloud models.")]
    CloudAuth,

    #[error("Anthropic refused the request: {message}")]
    CloudForbidden { message: String },

    #[error("Anthropic's rate limit was reached.{}", match .retry_after_seconds { Some(s) => format!(" Try again in {s} seconds."), None => " Try again in a minute.".into() })]
    CloudRateLimited { retry_after_seconds: Option<u64> },

    #[error("Anthropic's servers are overloaded right now. Try again in a few minutes, or use a local model.")]
    CloudOverloaded,

    #[error("Anthropic rejected the request: {message}")]
    CloudRejected { message: String },

    #[error("Anthropic reported an error: {message}")]
    CloudError { message: String },

    #[error("Anthropic stopped responding: nothing arrived for {seconds} seconds.")]
    CloudStalled { seconds: u64 },

    #[error("The connection to Anthropic closed before the reply was finished.")]
    CloudInterrupted,

    #[error("Claude declined to answer this request.")]
    CloudRefused,

    #[error("The request no longer matches what you approved, so it was not sent.")]
    PayloadMismatch,
}
