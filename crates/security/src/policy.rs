//! Who may do what, and how much asking it takes. This table is the whole
//! policy: change a tier here and nowhere else.

/// Who is acting. The core decides this from where a call comes from; it is
/// never taken from the caller's arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Subject {
    /// The person using OMNIA, through its own window.
    User,
    /// A model acting on the user's behalf. No code path acts as the
    /// assistant yet; the rules for it are in place for the first one.
    Assistant,
}

/// Every action that goes through [`crate::Security::authorize`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// Change a setting. Resource: the setting key.
    SettingsWrite,
    /// Send content to a model provider. Resource: the provider id.
    ProviderSend,
    /// Delete a conversation and its messages. Resource: the conversation id.
    ConversationDelete,
    /// Write OMNIA data to a file. Resource: what is exported.
    DataExport,
    /// Withdraw a standing grant. Resource: the grant id.
    PermissionRevoke,
    /// Save or remove a provider credential. Resource: the provider id.
    CredentialWrite,
    /// Ask a cloud provider whether a credential works. Sends the
    /// credential, never user content. Resource: the provider id.
    ProviderCheck,
    /// Raise the monthly spending cap. Resource: the cap's setting key.
    /// Lowering it is an ordinary settings write.
    SpendCapRaise,
    /// Create, edit, move, trash or restore a note, or create or rename a
    /// notes folder. Resource: the note or folder id, or `notes` for a new one.
    NoteWrite,
    /// Delete a note and its history for good (from the trash). Resource:
    /// the note id, or `trash` for emptying the trash.
    NoteDelete,
    /// Delete an empty notes folder. Resource: the folder id.
    FolderDelete,
    /// Send a copy of a note to a model with a message (M5). Resource: the
    /// note id. Whether the content may leave the PC is `provider.send`'s
    /// question; this records which note went where.
    NoteShare,
}

/// How much confirmation an action needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// Allowed without asking, and recorded.
    Ordinary,
    /// Asks first. The answer can cover one action, a conversation or always.
    Sensitive,
    /// Asks every time. Can only ever be allowed once.
    Critical,
}

/// How far an approval reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// This one action, used within a short time.
    Once,
    /// The same action in the same conversation, until revoked.
    Conversation,
    /// The same action from now on, until revoked.
    Always,
}

/// Providers that run on this PC. Sending to any other provider is critical.
pub const LOCAL_PROVIDERS: &[&str] = &["ollama"];

/// The outcome of the policy table for one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Never allowed for this subject, whatever is approved.
    Forbidden,
    Tier(Tier),
}

pub fn rule(subject: Subject, action: Action, resource: &str) -> Rule {
    use Action::*;
    let provider_tier = || if LOCAL_PROVIDERS.contains(&resource) { Tier::Ordinary } else { Tier::Critical };
    match subject {
        Subject::User => Rule::Tier(match action {
            // A folder can only be deleted once it is empty, so nothing is lost.
            SettingsWrite | PermissionRevoke | CredentialWrite | ProviderCheck | FolderDelete | NoteWrite
            | NoteShare => Tier::Ordinary,
            ProviderSend => provider_tier(),
            ConversationDelete | NoteDelete | DataExport => Tier::Sensitive,
            SpendCapRaise => Tier::Critical,
        }),
        Subject::Assistant => match action {
            // An agent can never change its own access or the settings that
            // bound it (spend cap, permissions, credentials, where data goes).
            SettingsWrite | PermissionRevoke | CredentialWrite | SpendCapRaise => Rule::Forbidden,
            // In V1 only the user writes notes or chooses which ones a model reads.
            NoteWrite | NoteShare => Rule::Forbidden,
            // Nothing the assistant does is ordinary: it always asks first.
            ProviderSend => Rule::Tier(provider_tier().max(Tier::Sensitive)),
            ConversationDelete | NoteDelete | FolderDelete | DataExport | ProviderCheck => Rule::Tier(Tier::Sensitive),
        },
    }
}

/// The scopes a request may be answered with.
pub fn choices(tier: Tier, in_conversation: bool) -> Vec<Scope> {
    match tier {
        Tier::Ordinary => Vec::new(),
        Tier::Critical => vec![Scope::Once],
        Tier::Sensitive if in_conversation => vec![Scope::Once, Scope::Conversation, Scope::Always],
        Tier::Sensitive => vec![Scope::Once, Scope::Always],
    }
}

/// What a standing grant for `action` on `resource` covers. Deleting a
/// conversation can only happen once per conversation, so a standing grant
/// for it covers every conversation (and likewise for notes); everything
/// else stays on its resource.
pub fn standing_resource(action: Action, resource: &str) -> String {
    match action {
        Action::ConversationDelete | Action::NoteDelete => ANY_RESOURCE.to_owned(),
        _ => resource.to_owned(),
    }
}

/// The resource value that matches every resource.
pub const ANY_RESOURCE: &str = "*";

impl Subject {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [Self::User, Self::Assistant].into_iter().find(|v| v.as_str() == s)
    }
}

impl Action {
    pub const ALL: [Action; 12] = [
        Self::SettingsWrite,
        Self::ProviderSend,
        Self::ConversationDelete,
        Self::DataExport,
        Self::PermissionRevoke,
        Self::CredentialWrite,
        Self::ProviderCheck,
        Self::SpendCapRaise,
        Self::NoteWrite,
        Self::NoteDelete,
        Self::FolderDelete,
        Self::NoteShare,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SettingsWrite => "settings.write",
            Self::ProviderSend => "provider.send",
            Self::ConversationDelete => "conversation.delete",
            Self::DataExport => "data.export",
            Self::PermissionRevoke => "permission.revoke",
            Self::CredentialWrite => "credential.write",
            Self::ProviderCheck => "provider.check",
            Self::SpendCapRaise => "spend_cap.raise",
            Self::NoteWrite => "note.write",
            Self::NoteDelete => "note.delete",
            Self::FolderDelete => "folder.delete",
            Self::NoteShare => "note.share",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }
    /// How a standing grant reads in a list, such as "Delete conversations".
    pub fn standing_label(self) -> &'static str {
        match self {
            Self::SettingsWrite => "Change settings",
            Self::ProviderSend => "Send to a model provider",
            Self::ConversationDelete => "Delete conversations",
            Self::DataExport => "Export data",
            Self::PermissionRevoke => "Revoke permissions",
            Self::CredentialWrite => "Change provider keys",
            Self::ProviderCheck => "Check provider keys",
            Self::SpendCapRaise => "Raise the spending cap",
            Self::NoteWrite => "Write notes",
            Self::NoteDelete => "Delete notes",
            Self::FolderDelete => "Delete note folders",
            Self::NoteShare => "Send notes to a model",
        }
    }
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Conversation => "conversation",
            Self::Always => "always",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Once, Self::Conversation, Self::Always].into_iter().find(|v| v.as_str() == s)
    }
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary",
            Self::Sensitive => "sensitive",
            Self::Critical => "critical",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table() {
        use Action::*;
        use Subject::*;
        let t = |s, a, r| rule(s, a, r);
        assert_eq!(t(User, SettingsWrite, "ui.theme"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(User, ProviderSend, "ollama"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(User, ProviderSend, "anthropic"), Rule::Tier(Tier::Critical));
        assert_eq!(t(User, ConversationDelete, "c1"), Rule::Tier(Tier::Sensitive));
        assert_eq!(t(User, DataExport, "audit_log"), Rule::Tier(Tier::Sensitive));
        assert_eq!(t(User, PermissionRevoke, "g1"), Rule::Tier(Tier::Ordinary));

        assert_eq!(t(Assistant, SettingsWrite, "ui.theme"), Rule::Forbidden);
        assert_eq!(t(Assistant, PermissionRevoke, "g1"), Rule::Forbidden);
        assert_eq!(t(Assistant, ProviderSend, "ollama"), Rule::Tier(Tier::Sensitive));
        assert_eq!(t(Assistant, ProviderSend, "anthropic"), Rule::Tier(Tier::Critical));
        assert_eq!(t(Assistant, ConversationDelete, "c1"), Rule::Tier(Tier::Sensitive));

        assert_eq!(t(User, CredentialWrite, "anthropic"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(User, ProviderCheck, "anthropic"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(User, SpendCapRaise, "cloud.monthly_cap"), Rule::Tier(Tier::Critical));
        assert_eq!(t(Assistant, CredentialWrite, "anthropic"), Rule::Forbidden);
        assert_eq!(t(Assistant, SpendCapRaise, "cloud.monthly_cap"), Rule::Forbidden);
        assert_eq!(t(Assistant, ProviderCheck, "anthropic"), Rule::Tier(Tier::Sensitive));

        assert_eq!(t(User, NoteDelete, "n1"), Rule::Tier(Tier::Sensitive));
        assert_eq!(t(User, NoteWrite, "n1"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(Assistant, NoteWrite, "n1"), Rule::Forbidden);
        assert_eq!(t(User, FolderDelete, "f1"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(Assistant, NoteDelete, "n1"), Rule::Tier(Tier::Sensitive));
        assert_eq!(t(Assistant, FolderDelete, "f1"), Rule::Tier(Tier::Sensitive));
        assert_eq!(standing_resource(NoteDelete, "n1"), ANY_RESOURCE);
        assert_eq!(standing_resource(DataExport, "notes"), "notes");
        assert_eq!(t(User, NoteShare, "n1"), Rule::Tier(Tier::Ordinary));
        assert_eq!(t(Assistant, NoteShare, "n1"), Rule::Forbidden);
    }

    #[test]
    fn critical_actions_only_offer_once() {
        assert_eq!(choices(Tier::Critical, true), [Scope::Once]);
        assert_eq!(choices(Tier::Critical, false), [Scope::Once]);
        assert_eq!(choices(Tier::Sensitive, false), [Scope::Once, Scope::Always]);
        assert_eq!(choices(Tier::Sensitive, true), [Scope::Once, Scope::Conversation, Scope::Always]);
        assert!(choices(Tier::Ordinary, true).is_empty());
    }

    #[test]
    fn names_round_trip() {
        for a in Action::ALL {
            assert_eq!(Action::parse(a.as_str()), Some(a));
        }
        for s in [Scope::Once, Scope::Conversation, Scope::Always] {
            assert_eq!(Scope::parse(s.as_str()), Some(s));
        }
        assert_eq!(Subject::parse("assistant"), Some(Subject::Assistant));
        assert_eq!(Action::parse("permission.grant"), None);
    }
}
