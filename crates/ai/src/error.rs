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
}
