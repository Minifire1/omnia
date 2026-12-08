//! The audit log's hash chain: how a row's hash is computed, how the whole
//! chain is checked, and the CSV export.
//!
//! Each row's hash covers its own fields and the previous row's hash, so a
//! row changed, removed or moved after it was written no longer matches.
//! This makes the log tamper-evident, not tamper-proof: someone who can write
//! the database can recompute every hash. Signing the chain with a device key
//! (architecture record T1) closes that gap when identities arrive.

use std::io::Write;

use omnia_store::{AuditRow, GENESIS_HASH, NewAuditRow, Store, StoreError};

/// Bumped if the hashed encoding ever changes; part of every hash.
const FORMAT: &[u8] = b"omnia-audit-v1";

/// The fields a hash covers, in a fixed order, each length-prefixed so no
/// two different rows can encode to the same bytes.
pub(crate) fn row_hash(seq: i64, prev_hash: &str, row: &NewAuditRow) -> String {
    let mut h = blake3::Hasher::new();
    let mut field = |bytes: &[u8]| {
        h.update(&(bytes.len() as u64).to_be_bytes());
        h.update(bytes);
    };
    field(FORMAT);
    field(&seq.to_be_bytes());
    field(&row.at_ms.to_be_bytes());
    field(row.subject.as_bytes());
    field(row.action.as_bytes());
    field(row.resource.as_bytes());
    match &row.conversation {
        None => field(&[0]),
        Some(c) => {
            field(&[1]);
            field(c.as_bytes());
        }
    }
    field(row.decision.as_bytes());
    field(row.reason.as_bytes());
    field(prev_hash.as_bytes());
    h.finalize().to_hex().to_string()
}

fn stored_row_hash(row: &AuditRow) -> String {
    let fields = NewAuditRow {
        at_ms: row.at_ms,
        subject: row.subject.clone(),
        action: row.action.clone(),
        resource: row.resource.clone(),
        conversation: row.conversation.clone(),
        decision: row.decision.clone(),
        reason: row.reason.clone(),
    };
    row_hash(row.seq, &row.prev_hash, &fields)
}

/// The first thing found wrong with the chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainProblem {
    /// This row's content no longer matches its hash: it was edited, or
    /// rows were reordered.
    Edited { seq: i64 },
    /// One or more rows after this one were removed (or replaced).
    Missing { after_seq: i64 },
    /// The end of the log does not match the last row OMNIA wrote: rows were
    /// cut off the end, or the record of the last row was changed.
    EndChanged { last_seq: i64 },
}

/// The result of checking the whole chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainStatus {
    /// Rows checked.
    pub rows: i64,
    pub problem: Option<ChainProblem>,
    pub checked_at_ms: i64,
}

impl ChainStatus {
    pub fn intact(&self) -> bool {
        self.problem.is_none()
    }
}

enum Stop {
    Problem(ChainProblem),
    Store(StoreError),
}

impl From<StoreError> for Stop {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

/// Walks every row in order and reports the first problem.
pub(crate) fn verify(store: &Store, now_ms: i64) -> Result<ChainStatus, StoreError> {
    let mut expected_seq = 1;
    let mut prev = GENESIS_HASH.to_owned();
    let walked = store.for_each_audit_row(|row| {
        if row.seq != expected_seq {
            return Err(Stop::Problem(ChainProblem::Missing { after_seq: expected_seq - 1 }));
        }
        if stored_row_hash(&row) != row.hash {
            return Err(Stop::Problem(ChainProblem::Edited { seq: row.seq }));
        }
        if row.prev_hash != prev {
            return Err(Stop::Problem(ChainProblem::Missing { after_seq: row.seq - 1 }));
        }
        expected_seq += 1;
        prev = row.hash;
        Ok(())
    });
    let rows = expected_seq - 1;
    let problem = match walked {
        Err(Stop::Store(e)) => return Err(e),
        Err(Stop::Problem(p)) => Some(p),
        Ok(()) => {
            let head = store.audit_head()?;
            let end_matches = match &head {
                None => rows == 0,
                Some((seq, hash)) => *seq == rows && *hash == prev,
            };
            (!end_matches).then_some(ChainProblem::EndChanged { last_seq: rows })
        }
    };
    if let Some(p) = problem {
        tracing::warn!(problem = ?p, "the audit log chain is broken");
    }
    Ok(ChainStatus { rows, problem, checked_at_ms: now_ms })
}

/// Writes every row as CSV, oldest first. Returns the number of rows.
pub(crate) fn write_csv(store: &Store, out: &mut impl Write) -> Result<i64, crate::SecurityError> {
    writeln!(out, "seq,time_utc,subject,action,resource,conversation,decision,reason,prev_hash,hash")?;
    let mut count = 0;
    store.for_each_audit_row::<crate::SecurityError>(|row| {
        let fields = [
            row.seq.to_string(),
            iso_utc(row.at_ms),
            row.subject,
            row.action,
            row.resource,
            row.conversation.unwrap_or_default(),
            row.decision,
            row.reason,
            row.prev_hash,
            row.hash,
        ];
        let line = fields.iter().map(|f| csv_field(f)).collect::<Vec<_>>().join(",");
        writeln!(out, "{line}")?;
        count += 1;
        Ok(())
    })?;
    Ok(count)
}

/// Quotes a field when needed, and defuses values a spreadsheet would run
/// as a formula.
fn csv_field(value: &str) -> String {
    let value = if value.starts_with(['=', '+', '-', '@']) { format!("'{value}") } else { value.to_owned() };
    if value.contains([',', '"', '\n', '\r']) { format!("\"{}\"", value.replace('"', "\"\"")) } else { value }
}

/// Unix milliseconds as `2026-12-08T17:21:12.345Z`.
pub fn iso_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_times() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(iso_utc(1_796_750_472_345), "2026-12-08T17:21:12.345Z");
        assert_eq!(iso_utc(-1), "1969-12-31T23:59:59.999Z");
    }

    #[test]
    fn csv_fields_are_quoted_and_defused() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("=cmd()"), "'=cmd()");
    }

    #[test]
    fn every_field_changes_the_hash() {
        let base_row = NewAuditRow {
            at_ms: 2,
            subject: "user".into(),
            action: "a".into(),
            resource: "r".into(),
            conversation: None,
            decision: "allow".into(),
            reason: "why".into(),
        };
        let base = row_hash(1, GENESIS_HASH, &base_row);
        let changed = |f: fn(&mut NewAuditRow)| {
            let mut r = base_row.clone();
            f(&mut r);
            row_hash(1, GENESIS_HASH, &r)
        };
        let variants = [
            row_hash(2, GENESIS_HASH, &base_row),
            row_hash(1, "x", &base_row),
            changed(|r| r.at_ms = 3),
            changed(|r| r.subject = "assistant".into()),
            changed(|r| r.action = "b".into()),
            changed(|r| r.resource = "s".into()),
            changed(|r| r.conversation = Some(String::new())),
            changed(|r| r.decision = "deny".into()),
            changed(|r| r.reason = "how".into()),
            // Moving bytes between fields must not collide.
            changed(|r| {
                r.subject = "use".into();
                r.action = "ra".into();
            }),
        ];
        for v in variants {
            assert_ne!(v, base);
        }
    }
}
