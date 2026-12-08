//! The audit log's rows. The security crate decides what is recorded and
//! how each row's hash is computed; this module appends rows atomically
//! (reading the previous hash and writing the new row in one transaction)
//! and reads them back. Rows are never updated or deleted.

use rusqlite::{OptionalExtension, Row, params};

use crate::{Result, Store};

/// The `prev_hash` of the first row.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// What the caller supplies for a new row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAuditRow {
    pub at_ms: i64,
    pub subject: String,
    pub action: String,
    pub resource: String,
    pub conversation: Option<String>,
    pub decision: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    pub seq: i64,
    pub at_ms: i64,
    pub subject: String,
    pub action: String,
    pub resource: String,
    pub conversation: Option<String>,
    pub decision: String,
    pub reason: String,
    pub prev_hash: String,
    pub hash: String,
}

/// A page of the newest rows matching the filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditQuery {
    pub action: Option<String>,
    pub decision: Option<String>,
    /// Only rows older than this sequence number (for paging back).
    pub before_seq: Option<i64>,
    pub limit: u32,
}

/// The triggers that refuse UPDATE and DELETE on the log (also created by
/// migration 3). Restored each time the database is opened.
pub(crate) const GUARDS: &str = "
    CREATE TRIGGER IF NOT EXISTS audit_log_no_update BEFORE UPDATE ON audit_log
    BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
    CREATE TRIGGER IF NOT EXISTS audit_log_no_delete BEFORE DELETE ON audit_log
    BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;";

const COLUMNS: &str = "seq, at_ms, subject, action, resource, conversation, decision, reason, prev_hash, hash";

impl Store {
    /// Appends one row. `hash` receives the new row's sequence number and the
    /// previous row's hash, and returns the new row's hash.
    pub fn append_audit(&self, row: &NewAuditRow, hash: impl FnOnce(i64, &str) -> String) -> Result<AuditRow> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let (prev_seq, prev_hash) = tx
            .query_row("SELECT seq, hash FROM audit_head WHERE id = 1", [], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .optional()?
            .unwrap_or((0, GENESIS_HASH.to_owned()));
        let seq = prev_seq + 1;
        let hash = hash(seq, &prev_hash);
        tx.execute(
            &format!("INSERT INTO audit_log ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"),
            params![
                seq,
                row.at_ms,
                row.subject,
                row.action,
                row.resource,
                row.conversation,
                row.decision,
                row.reason,
                prev_hash,
                hash
            ],
        )?;
        tx.execute(
            "INSERT INTO audit_head (id, seq, hash) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET seq = excluded.seq, hash = excluded.hash",
            params![seq, hash],
        )?;
        tx.commit()?;
        Ok(AuditRow {
            seq,
            at_ms: row.at_ms,
            subject: row.subject.clone(),
            action: row.action.clone(),
            resource: row.resource.clone(),
            conversation: row.conversation.clone(),
            decision: row.decision.clone(),
            reason: row.reason.clone(),
            prev_hash,
            hash,
        })
    }

    /// The newest rows matching `query`, newest first.
    pub fn audit_rows(&self, query: &AuditQuery) -> Result<Vec<AuditRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM audit_log
             WHERE (?1 IS NULL OR action = ?1) AND (?2 IS NULL OR decision = ?2) AND (?3 IS NULL OR seq < ?3)
             ORDER BY seq DESC LIMIT ?4"
        ))?;
        let rows = stmt.query_map(params![query.action, query.decision, query.before_seq, query.limit], audit_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Visits every row in the order it was written (by `seq`), for
    /// verification and export. Stops at the first error `visit` returns.
    pub fn for_each_audit_row<E: From<crate::StoreError>>(
        &self,
        mut visit: impl FnMut(AuditRow) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {COLUMNS} FROM audit_log ORDER BY seq")).map_err(crate::StoreError::from)?;
        let rows = stmt.query_map([], audit_row).map_err(crate::StoreError::from)?;
        for row in rows {
            visit(row.map_err(crate::StoreError::from)?)?;
        }
        Ok(())
    }

    /// The sequence number and hash of the last row written, if any.
    pub fn audit_head(&self) -> Result<Option<(i64, String)>> {
        Ok(self
            .conn()
            .query_row("SELECT seq, hash FROM audit_head WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    /// Distinct action names in the log, for the viewer's filter.
    pub fn audit_actions(&self) -> Result<Vec<String>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT DISTINCT action FROM audit_log ORDER BY action")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Runs raw SQL. Only for tests that simulate someone editing the
    /// database by hand; never used by OMNIA itself.
    #[cfg(any(test, feature = "test-support"))]
    pub fn tamper(&self, sql: &str) -> Result<()> {
        self.conn().execute_batch(sql)?;
        Ok(())
    }
}

fn audit_row(row: &Row<'_>) -> rusqlite::Result<AuditRow> {
    Ok(AuditRow {
        seq: row.get(0)?,
        at_ms: row.get(1)?,
        subject: row.get(2)?,
        action: row.get(3)?,
        resource: row.get(4)?,
        conversation: row.get(5)?,
        decision: row.get(6)?,
        reason: row.get(7)?,
        prev_hash: row.get(8)?,
        hash: row.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(action: &str, decision: &str) -> NewAuditRow {
        NewAuditRow {
            at_ms: 1,
            subject: "user".into(),
            action: action.into(),
            resource: "r".into(),
            conversation: None,
            decision: decision.into(),
            reason: "ordinary".into(),
        }
    }

    #[test]
    fn rows_chain_to_the_previous_hash() {
        let store = Store::open_in_memory().unwrap();
        let first = store.append_audit(&entry("a", "allow"), |seq, prev| format!("h{seq}<{}", &prev[..4])).unwrap();
        assert_eq!((first.seq, first.prev_hash.as_str(), first.hash.as_str()), (1, GENESIS_HASH, "h1<0000"));
        let second = store.append_audit(&entry("b", "deny"), |seq, prev| format!("h{seq}<{prev}")).unwrap();
        assert_eq!(second.prev_hash, "h1<0000");
        assert_eq!(store.audit_head().unwrap(), Some((2, "h2<h1<0000".into())));
    }

    #[test]
    fn rows_cannot_be_updated_or_deleted() {
        let store = Store::open_in_memory().unwrap();
        store.append_audit(&entry("a", "allow"), |s, _| s.to_string()).unwrap();
        let update = store.tamper("UPDATE audit_log SET decision = 'deny'").unwrap_err();
        assert!(update.to_string().contains("append-only"), "{update}");
        assert!(store.tamper("DELETE FROM audit_log").is_err());
    }

    #[test]
    fn filters_and_pages_newest_first() {
        let store = Store::open_in_memory().unwrap();
        for (action, decision) in [("a", "allow"), ("b", "deny"), ("a", "deny"), ("a", "allow")] {
            store.append_audit(&entry(action, decision), |s, _| s.to_string()).unwrap();
        }
        let seqs = |q: AuditQuery| store.audit_rows(&q).unwrap().into_iter().map(|r| r.seq).collect::<Vec<_>>();
        assert_eq!(seqs(AuditQuery { limit: 10, ..Default::default() }), [4, 3, 2, 1]);
        assert_eq!(seqs(AuditQuery { action: Some("a".into()), limit: 10, ..Default::default() }), [4, 3, 1]);
        assert_eq!(seqs(AuditQuery { decision: Some("deny".into()), limit: 10, ..Default::default() }), [3, 2]);
        assert_eq!(seqs(AuditQuery { before_seq: Some(3), limit: 1, ..Default::default() }), [2]);
        assert_eq!(store.audit_actions().unwrap(), ["a", "b"]);
    }
}
