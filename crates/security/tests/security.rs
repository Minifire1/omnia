//! The authorize() path end to end on a real (in-memory) database: tiers,
//! scopes, expiry, revocation, and the audit chain's tamper detection.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use omnia_security::{
    Action, Answer, ChainProblem, ONCE_TTL_MS, REQUEST_TTL_MS, Request, Scope, Security, SecurityError, Subject, Tier,
};
use omnia_store::{AuditQuery, Store};

struct Fixture {
    store: Arc<Store>,
    security: Security,
    now: Arc<AtomicI64>,
}

fn fixture() -> Fixture {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let now = Arc::new(AtomicI64::new(1_000_000));
    let clock = now.clone();
    let security = Security::with_clock(store.clone(), Arc::new(move || clock.load(Ordering::SeqCst))).unwrap();
    Fixture { store, security, now }
}

impl Fixture {
    fn advance(&self, ms: i64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }
    fn rows(&self) -> Vec<omnia_store::AuditRow> {
        let mut rows = self.store.audit_rows(&AuditQuery { limit: 1000, ..Default::default() }).unwrap();
        rows.reverse();
        rows
    }
    fn last(&self) -> (String, String, String, String) {
        let r = self.rows().pop().unwrap();
        (r.action, r.resource, r.decision, r.reason)
    }
    /// Asks, expecting an approval request back.
    fn ask(&self, request: Request) -> omnia_security::ApprovalRequest {
        match self.security.authorize(request) {
            Err(SecurityError::NeedsApproval(r)) => *r,
            other => panic!("expected an approval request, got {other:?}"),
        }
    }
    /// Re-opens on the same database, as a restart would.
    fn restart(&self) -> Security {
        Security::open(self.store.clone()).unwrap()
    }
}

fn delete(id: &str) -> Request {
    Request::new(Subject::User, Action::ConversationDelete, id).summary("Delete “Secret plans”")
}

#[test]
fn ordinary_actions_are_allowed_and_recorded() {
    let f = fixture();
    let permit = f.security.authorize(Request::new(Subject::User, Action::SettingsWrite, "ui.theme")).unwrap();
    assert!(permit.covers(Action::SettingsWrite, "ui.theme"));
    assert!(!permit.covers(Action::SettingsWrite, "ollama.url"));
    assert_eq!(f.last(), ("settings.write".into(), "ui.theme".into(), "allow".into(), "ordinary".into()));
    assert_eq!(permit.audit_seq(), 1);
}

#[test]
fn sensitive_actions_ask_and_deny_is_recorded() {
    let f = fixture();
    let request = f.ask(delete("c1"));
    assert_eq!(request.tier, Tier::Sensitive);
    assert_eq!(request.choices, [Scope::Once, Scope::Always]);
    assert!(f.rows().is_empty(), "asking is not a decision yet");

    assert_eq!(f.security.answer(&request.id, Answer::Deny).unwrap(), None);
    assert_eq!(f.last(), ("conversation.delete".into(), "c1".into(), "deny".into(), "denied by user".into()));
    assert!(matches!(f.security.answer(&request.id, Answer::Deny), Err(SecurityError::UnknownRequest)));
}

#[test]
fn allow_once_covers_exactly_one_matching_action_for_a_short_time() {
    let f = fixture();
    let request = f.ask(delete("c1"));
    f.security.answer(&request.id, Answer::Allow(Scope::Once)).unwrap();

    f.ask(delete("c2")); // a different resource is not covered
    f.security.authorize(delete("c1")).expect("the approved action");
    assert_eq!(f.last().3, "approved once");
    f.ask(delete("c1")); // used up

    let request = f.ask(delete("c3"));
    f.security.answer(&request.id, Answer::Allow(Scope::Once)).unwrap();
    f.advance(ONCE_TTL_MS);
    f.ask(delete("c3")); // expired
}

#[test]
fn always_creates_a_grant_until_it_is_revoked() {
    let f = fixture();
    let request = f.ask(delete("c1"));
    let grant = f.security.answer(&request.id, Answer::Allow(Scope::Always)).unwrap().unwrap();
    assert_eq!(grant.resource, "*", "a standing delete grant covers every conversation");
    assert_eq!(f.last().0, "permission.grant");

    f.security.authorize(delete("c1")).unwrap();
    f.security.authorize(delete("c2")).unwrap();
    assert_eq!(f.last().3, format!("grant {}", grant.id));

    // Survives a restart, and a revoke takes effect on the next action.
    let restarted = f.restart();
    restarted.authorize(delete("c3")).unwrap();
    assert_eq!(restarted.grants().unwrap(), std::slice::from_ref(&grant));
    restarted.revoke(Subject::User, &grant.id).unwrap();
    assert!(matches!(f.security.authorize(delete("c4")), Err(SecurityError::NeedsApproval(_))));
    assert!(f.security.grants().unwrap().is_empty());
    assert!(matches!(f.security.revoke(Subject::User, &grant.id), Err(SecurityError::UnknownGrant)));
}

#[test]
fn conversation_scope_stays_in_its_conversation() {
    let f = fixture();
    let in_conv = |c: &str| Request::new(Subject::Assistant, Action::ProviderSend, "ollama").in_conversation(c);
    let request = f.ask(in_conv("conv-a"));
    assert_eq!(request.choices, [Scope::Once, Scope::Conversation, Scope::Always]);
    let grant = f.security.answer(&request.id, Answer::Allow(Scope::Conversation)).unwrap().unwrap();
    assert_eq!(grant.conversation.as_deref(), Some("conv-a"));

    f.security.authorize(in_conv("conv-a")).unwrap();
    f.security.authorize(in_conv("conv-a")).unwrap();
    f.ask(in_conv("conv-b"));
    f.ask(Request::new(Subject::Assistant, Action::ProviderSend, "ollama"));
    f.ask(Request::new(Subject::User, Action::ConversationDelete, "conv-a").in_conversation("conv-a"));
}

#[test]
fn a_scope_that_was_not_offered_is_refused_and_recorded() {
    let f = fixture();
    let request = f.ask(delete("c1"));
    let err = f.security.answer(&request.id, Answer::Allow(Scope::Conversation)).unwrap_err();
    assert!(matches!(err, SecurityError::ScopeNotOffered));
    assert_eq!(
        f.last(),
        ("conversation.delete".into(), "c1".into(), "deny".into(), "refused scope conversation".into())
    );
    assert!(f.security.grants().unwrap().is_empty());
    // The request is closed: it cannot be answered again with another scope.
    assert!(matches!(f.security.answer(&request.id, Answer::Allow(Scope::Once)), Err(SecurityError::UnknownRequest)));
}

#[test]
fn critical_actions_can_only_be_allowed_once_every_time() {
    let f = fixture();
    let send =
        || Request::new(Subject::User, Action::ProviderSend, "anthropic").in_conversation("c1").bound_to("payload-1");
    let request = f.ask(send());
    assert_eq!(request.tier, Tier::Critical);
    assert_eq!(request.choices, [Scope::Once]);
    for scope in [Scope::Always, Scope::Conversation] {
        let request = f.ask(send());
        assert!(matches!(f.security.answer(&request.id, Answer::Allow(scope)), Err(SecurityError::ScopeNotOffered)));
    }
    assert!(f.security.grants().unwrap().is_empty());

    f.security.answer(&request.id, Answer::Allow(Scope::Once)).unwrap();
    // The approval is pinned to the exact payload it was given for.
    f.ask(Request::new(Subject::User, Action::ProviderSend, "anthropic").in_conversation("c1").bound_to("payload-2"));
    f.security.authorize(send()).unwrap();
    f.ask(send());
}

#[test]
fn a_standing_grant_never_covers_a_critical_action() {
    let f = fixture();
    // Even a grant written straight into the database (not through answer())
    // does not let a critical action through.
    f.store
        .insert_grant(&omnia_store::GrantRow {
            id: "forged".into(),
            subject: "user".into(),
            action: "provider.send".into(),
            resource: "*".into(),
            scope: "always".into(),
            conversation: None,
            created_at_ms: 0,
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();
    f.ask(Request::new(Subject::User, Action::ProviderSend, "anthropic"));
}

#[test]
fn expired_grants_and_requests_do_not_count() {
    let f = fixture();
    let now = f.security.now_ms();
    f.store
        .insert_grant(&omnia_store::GrantRow {
            id: "short".into(),
            subject: "user".into(),
            action: "data.export".into(),
            resource: "audit_log".into(),
            scope: "always".into(),
            conversation: None,
            created_at_ms: now,
            expires_at_ms: Some(now + 1000),
            revoked_at_ms: None,
        })
        .unwrap();
    let export = || Request::new(Subject::User, Action::DataExport, "audit_log");
    f.security.authorize(export()).unwrap();
    f.advance(1000);
    let request = f.ask(export());
    f.advance(REQUEST_TTL_MS);
    assert!(matches!(f.security.answer(&request.id, Answer::Allow(Scope::Once)), Err(SecurityError::UnknownRequest)));
}

#[test]
fn the_assistant_can_never_change_settings_or_permissions() {
    let f = fixture();
    for (action, resource) in [(Action::SettingsWrite, "budget.monthly_cap"), (Action::PermissionRevoke, "g1")] {
        let err = f.security.authorize(Request::new(Subject::Assistant, action, resource)).unwrap_err();
        assert!(matches!(err, SecurityError::Forbidden { .. }), "{err:?}");
        assert_eq!(f.last().2, "deny");
    }
}

#[test]
fn summaries_never_reach_the_audit_log() {
    let f = fixture();
    let request = f.ask(delete("c1"));
    f.security.answer(&request.id, Answer::Allow(Scope::Always)).unwrap();
    f.security.authorize(delete("c1")).unwrap();
    let mut csv = Vec::new();
    let permit = {
        let r = f.ask(Request::new(Subject::User, Action::DataExport, omnia_security::AUDIT_LOG_RESOURCE));
        f.security.answer(&r.id, Answer::Allow(Scope::Once)).unwrap();
        f.security
            .authorize(Request::new(Subject::User, Action::DataExport, omnia_security::AUDIT_LOG_RESOURCE))
            .unwrap()
    };
    let rows = f.security.export_audit_csv(&permit, &mut csv).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert_eq!(rows, 3);
    assert_eq!(csv.lines().count(), 4);
    assert!(csv.starts_with("seq,time_utc,subject,action"));
    assert!(!csv.contains("Secret plans"));
}

// ---- The hash chain ----

fn with_rows(n: usize) -> Fixture {
    let f = fixture();
    for i in 0..n {
        f.security.authorize(Request::new(Subject::User, Action::SettingsWrite, format!("key.{i}"))).unwrap();
        f.advance(1);
    }
    f
}

/// Edits the database by hand, the way someone with a database editor would:
/// the append-only triggers are dropped first.
fn tamper(f: &Fixture, sql: &str) {
    f.store.tamper(&format!("DROP TRIGGER audit_log_no_update; DROP TRIGGER audit_log_no_delete; {sql}")).unwrap();
}

#[test]
fn an_intact_chain_verifies() {
    let f = with_rows(5);
    let status = f.restart().chain_status();
    assert!(status.intact(), "{status:?}");
    assert_eq!(status.rows, 5);
    assert!(fixture().security.chain_status().intact(), "an empty log is intact");
}

#[test]
fn an_edited_row_is_reported_on_the_next_start() {
    let f = with_rows(5);
    tamper(&f, "UPDATE audit_log SET decision = 'deny' WHERE seq = 3");
    assert_eq!(f.restart().chain_status().problem, Some(ChainProblem::Edited { seq: 3 }));
}

#[test]
fn a_deleted_row_is_reported() {
    let f = with_rows(5);
    tamper(&f, "DELETE FROM audit_log WHERE seq = 2");
    assert_eq!(f.restart().chain_status().problem, Some(ChainProblem::Missing { after_seq: 1 }));
}

#[test]
fn a_deleted_and_renumbered_row_is_reported() {
    let f = with_rows(5);
    // Remove row 2 and shift the rest down so the numbers have no gap.
    tamper(&f, "DELETE FROM audit_log WHERE seq = 2; UPDATE audit_log SET seq = seq - 1 WHERE seq > 2;");
    let problem = f.restart().chain_status().problem;
    assert_eq!(problem, Some(ChainProblem::Edited { seq: 2 }));
}

#[test]
fn reordered_rows_are_reported() {
    let f = with_rows(5);
    tamper(
        &f,
        "UPDATE audit_log SET seq = -1 WHERE seq = 2; UPDATE audit_log SET seq = 2 WHERE seq = 4; UPDATE audit_log SET seq = 4 WHERE seq = -1;",
    );
    assert_eq!(f.restart().chain_status().problem, Some(ChainProblem::Edited { seq: 2 }));
}

#[test]
fn rows_cut_off_the_end_are_reported() {
    let f = with_rows(5);
    tamper(&f, "DELETE FROM audit_log WHERE seq >= 4");
    assert_eq!(f.restart().chain_status().problem, Some(ChainProblem::EndChanged { last_seq: 3 }));
}

#[test]
fn a_fully_rewritten_row_is_still_caught_by_the_next_link() {
    let f = with_rows(5);
    // Replace row 3 with a row whose own hash is consistent but invented.
    let row = f.rows()[2].clone();
    let fake_hash = "f".repeat(64);
    tamper(&f, &format!("UPDATE audit_log SET hash = '{fake_hash}' WHERE seq = {}", row.seq));
    assert_eq!(f.restart().chain_status().problem, Some(ChainProblem::Edited { seq: 3 }));
}

#[test]
fn logging_continues_after_a_break_and_verify_reports_it_again() {
    let f = with_rows(3);
    tamper(&f, "UPDATE audit_log SET resource = 'x' WHERE seq = 1");
    let security = f.restart();
    security.authorize(Request::new(Subject::User, Action::SettingsWrite, "ui.theme")).unwrap();
    assert_eq!(security.verify_chain().unwrap().problem, Some(ChainProblem::Edited { seq: 1 }));
}

// ---- Property test: grants and revokes against a reference model ----

mod model {
    use super::*;
    use proptest::prelude::*;

    #[derive(Debug, Clone)]
    pub enum Step {
        /// Ask to delete conversation `c`, then answer.
        Ask { c: u8, answer: u8 },
        /// Revoke the grant at this position in the active list.
        Revoke { index: u8 },
        /// Try to delete conversation `c`.
        Try { c: u8 },
        /// Let time pass.
        Wait { ms: u32 },
    }

    fn step() -> impl Strategy<Value = Step> {
        prop_oneof![
            (0u8..3, 0u8..4).prop_map(|(c, answer)| Step::Ask { c, answer }),
            (0u8..4).prop_map(|index| Step::Revoke { index }),
            (0u8..3).prop_map(|c| Step::Try { c }),
            (0u32..(2 * ONCE_TTL_MS as u32)).prop_map(|ms| Step::Wait { ms }),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

        /// Whatever happened before, an action is allowed only if the latest
        /// state allows it: an unexpired once-approval for that conversation,
        /// or an "always" grant that has not been revoked.
        #[test]
        fn never_allows_what_the_latest_state_forbids(steps in proptest::collection::vec(step(), 1..40)) {
            let f = fixture();
            let mut always = 0usize; // active "always" grants
            let mut once: Vec<(u8, i64)> = Vec::new(); // (conversation, expires)
            for s in steps {
                let now = f.security.now_ms();
                once.retain(|(_, exp)| *exp > now);
                match s {
                    Step::Ask { c, answer } => {
                        let r = match f.security.authorize(delete(&format!("c{c}"))) {
                            Err(SecurityError::NeedsApproval(r)) => r,
                            other => {
                                // Allowed without asking: the model must agree.
                                prop_assert!(other.is_ok());
                                let once_pos = once.iter().position(|(oc, _)| *oc == c);
                                prop_assert!(always > 0 || once_pos.is_some());
                                if let Some(i) = once_pos { once.remove(i); }
                                continue;
                            }
                        };
                        let answer = match answer {
                            0 => Answer::Deny,
                            1 => Answer::Allow(Scope::Once),
                            2 => Answer::Allow(Scope::Always),
                            _ => Answer::Allow(Scope::Conversation), // not offered
                        };
                        let result = f.security.answer(&r.id, answer);
                        match answer {
                            Answer::Allow(Scope::Once) => once.push((c, now + ONCE_TTL_MS)),
                            Answer::Allow(Scope::Always) => always += 1,
                            Answer::Allow(Scope::Conversation) => prop_assert!(result.is_err()),
                            _ => {}
                        }
                    }
                    Step::Revoke { index } => {
                        let grants = f.security.grants().unwrap();
                        if let Some(g) = grants.get(index as usize) {
                            f.security.revoke(Subject::User, &g.id).unwrap();
                            always -= 1;
                        }
                    }
                    Step::Try { c } => {
                        let allowed = f.security.authorize(delete(&format!("c{c}"))).is_ok();
                        let once_pos = once.iter().position(|(oc, _)| *oc == c);
                        let expected = always > 0 || once_pos.is_some();
                        prop_assert_eq!(allowed, expected, "always={} once={:?} c={}", always, once, c);
                        // The model mirrors the service: grants are tried after once-approvals.
                        if let Some(i) = once_pos { once.remove(i); }
                    }
                    Step::Wait { ms } => f.advance(i64::from(ms)),
                }
            }
            prop_assert!(f.security.verify_chain().unwrap().intact());
        }
    }
}

fn cloud_send(binding: &str) -> Request {
    Request::new(Subject::User, Action::ProviderSend, "anthropic")
        .in_conversation("c1")
        .bound_to(binding)
        .recording_ask()
        .summary("Send 2 messages to claude-opus-5-5")
}

#[test]
fn a_cloud_send_records_the_question_and_its_permit_carries_the_payload_digest() {
    let f = fixture();
    let request = f.ask(cloud_send("hash-a"));
    assert_eq!(request.tier, Tier::Critical);
    assert_eq!(request.choices, [Scope::Once]);
    assert_eq!(f.last(), ("provider.send".into(), "anthropic".into(), "ask".into(), "approval requested".into()));

    f.security.answer(&request.id, Answer::Allow(Scope::Once)).unwrap();
    // A different payload is not covered by the approval of this one.
    f.ask(cloud_send("hash-b"));
    let permit = f.security.authorize(cloud_send("hash-a")).unwrap();
    assert_eq!(permit.binding(), Some("hash-a"));
    assert_eq!(f.last().2, "allow");
    // Used up: the next message asks again.
    f.ask(cloud_send("hash-a"));
}

#[test]
fn editing_a_request_closes_it_and_is_recorded() {
    let f = fixture();
    let request = f.ask(cloud_send("hash-a"));
    assert_eq!(f.security.answer(&request.id, Answer::Edit).unwrap(), None);
    assert_eq!(f.last(), ("provider.send".into(), "anthropic".into(), "deny".into(), "changed before sending".into()));
    assert!(matches!(f.security.answer(&request.id, Answer::Allow(Scope::Once)), Err(SecurityError::UnknownRequest)));
    f.ask(cloud_send("hash-a"));
}

#[test]
fn raising_the_spending_cap_is_critical_and_the_assistant_can_never_do_it() {
    let f = fixture();
    let raise = || Request::new(Subject::User, Action::SpendCapRaise, "cloud.monthly_cap").bound_to("2000");
    let request = f.ask(raise());
    assert_eq!(request.choices, [Scope::Once]);
    assert!(matches!(
        f.security.answer(&request.id, Answer::Allow(Scope::Always)),
        Err(SecurityError::ScopeNotOffered)
    ));
    let forbidden = f.security.authorize(Request::new(Subject::Assistant, Action::SpendCapRaise, "cloud.monthly_cap"));
    assert!(matches!(forbidden, Err(SecurityError::Forbidden { .. })));
    let forbidden = f.security.authorize(Request::new(Subject::Assistant, Action::CredentialWrite, "anthropic"));
    assert!(matches!(forbidden, Err(SecurityError::Forbidden { .. })));
}
