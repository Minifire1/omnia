//! How long replies should be: a user setting (v1.1.1) that every provider
//! honours the same way. Each length is an instruction to the model and a
//! hard limit on the tokens it may write. A reply that reaches the limit is
//! reported as cut off, and can be continued.

/// The reply length the user picked in Settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ReplyLength {
    /// A few sentences, unless the question needs more.
    Short,
    /// No instruction; the model decides. The default, and how replies were
    /// written before the setting existed.
    #[default]
    Normal,
    /// Full answers with explanations and examples.
    Long,
}

impl ReplyLength {
    pub const ALL: [Self; 3] = [Self::Short, Self::Normal, Self::Long];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Normal => "normal",
            Self::Long => "long",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.as_str() == value)
    }

    /// The system instruction sent with every request, if any.
    pub fn instruction(self) -> Option<&'static str> {
        match self {
            Self::Short => Some(
                "Keep your replies short: a few sentences or a brief list. Write more only when the question cannot be answered well in less.",
            ),
            Self::Normal => None,
            Self::Long => Some("Give full, detailed replies, with explanations and examples where they help."),
        }
    }

    /// The most tokens a cloud reply may use, thinking included. It also
    /// bounds the worst-case cost shown before sending.
    pub fn cloud_max_tokens(self) -> u64 {
        match self {
            Self::Short => 8_000,
            Self::Normal => crate::anthropic::MAX_OUTPUT_TOKENS,
            Self::Long => 32_000,
        }
    }

    /// The most tokens a local reply may use (Ollama's `num_predict`,
    /// thinking included), or `None` for Ollama's own limit.
    pub fn local_max_tokens(self) -> Option<u64> {
        match self {
            Self::Short => Some(4_096),
            Self::Normal | Self::Long => None,
        }
    }
}

/// Whether a provider's reason for ending a reply means it ran out of room
/// rather than finishing: Ollama's `length`, Anthropic's `max_tokens` or
/// `model_context_window_exceeded`.
pub fn is_cut_off(done_reason: Option<&str>) -> bool {
    matches!(done_reason, Some("length" | "max_tokens" | "model_context_window_exceeded"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_round_trip_and_normal_changes_nothing() {
        for length in ReplyLength::ALL {
            assert_eq!(ReplyLength::parse(length.as_str()), Some(length));
        }
        assert_eq!(ReplyLength::parse("huge"), None);
        assert_eq!(ReplyLength::default(), ReplyLength::Normal);
        assert_eq!(ReplyLength::Normal.instruction(), None);
        assert_eq!(ReplyLength::Normal.local_max_tokens(), None);
        assert_eq!(ReplyLength::Normal.cloud_max_tokens(), crate::anthropic::MAX_OUTPUT_TOKENS);
        assert!(ReplyLength::Short.cloud_max_tokens() < ReplyLength::Long.cloud_max_tokens());
    }

    #[test]
    fn only_running_out_of_room_counts_as_cut_off() {
        assert!(is_cut_off(Some("length")));
        assert!(is_cut_off(Some("max_tokens")));
        assert!(is_cut_off(Some("model_context_window_exceeded")));
        assert!(!is_cut_off(Some("stop")));
        assert!(!is_cut_off(Some("end_turn")));
        assert!(!is_cut_off(None));
    }
}
