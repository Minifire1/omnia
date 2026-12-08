//! Standing permission grants. The security crate owns their meaning; this
//! module only reads and writes rows. Times are Unix milliseconds.

use rusqlite::{OptionalExtension, Row, params};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRow {
    pub id: String,
    pub subject: String,
    pub action: String,
    /// The resource it covers, or `*` for any.
    pub resource: String,
    /// `always` or `conversation`.
    pub scope: String,
    /// Set exactly when `scope` is `conversation`.
    pub conversation: Option<String>,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
}

const COLUMNS: &str = "id, subject, action, resource, scope, conversation, created_at_ms, expires_at_ms, revoked_at_ms";

/// Not revoked and not expired at `?1`.
const ACTIVE: &str = "revoked_at_ms IS NULL AND (expires_at_ms IS NULL OR expires_at_ms > ?1)";

impl Store {
    pub fn insert_grant(&self, grant: &GrantRow) -> Result<()> {
        self.conn().execute(
            &format!("INSERT INTO grants ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)"),
            params![
                grant.id,
                grant.subject,
                grant.action,
                grant.resource,
                grant.scope,
                grant.conversation,
                grant.created_at_ms,
                grant.expires_at_ms,
                grant.revoked_at_ms,
            ],
        )?;
        Ok(())
    }

    /// Active grants for one subject and action, read fresh on every call so
    /// a revoke takes effect on the very next check.
    pub fn active_grants_for(&self, subject: &str, action: &str, now_ms: i64) -> Result<Vec<GrantRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM grants WHERE {ACTIVE} AND subject = ?2 AND action = ?3 ORDER BY created_at_ms, id"
        ))?;
        let rows = stmt.query_map(params![now_ms, subject, action], grant_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every active grant, newest first.
    pub fn active_grants(&self, now_ms: i64) -> Result<Vec<GrantRow>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {COLUMNS} FROM grants WHERE {ACTIVE} ORDER BY created_at_ms DESC, id DESC"))?;
        let rows = stmt.query_map(params![now_ms], grant_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Revokes an active grant and returns it, or `None` if there is no
    /// active grant with that id.
    pub fn revoke_grant(&self, id: &str, now_ms: i64) -> Result<Option<GrantRow>> {
        let conn = self.conn();
        let changed = conn.execute(
            &format!("UPDATE grants SET revoked_at_ms = ?1 WHERE id = ?2 AND {ACTIVE}"),
            params![now_ms, id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        Ok(conn.query_row(&format!("SELECT {COLUMNS} FROM grants WHERE id = ?1"), [id], grant_row).optional()?)
    }
}

fn grant_row(row: &Row<'_>) -> rusqlite::Result<GrantRow> {
    Ok(GrantRow {
        id: row.get(0)?,
        subject: row.get(1)?,
        action: row.get(2)?,
        resource: row.get(3)?,
        scope: row.get(4)?,
        conversation: row.get(5)?,
        created_at_ms: row.get(6)?,
        expires_at_ms: row.get(7)?,
        revoked_at_ms: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(id: &str, expires_at_ms: Option<i64>) -> GrantRow {
        GrantRow {
            id: id.into(),
            subject: "user".into(),
            action: "conversation.delete".into(),
            resource: "*".into(),
            scope: "always".into(),
            conversation: None,
            created_at_ms: 1_000,
            expires_at_ms,
            revoked_at_ms: None,
        }
    }

    #[test]
    fn revoked_and_expired_grants_are_not_active() {
        let store = Store::open_in_memory().unwrap();
        store.insert_grant(&grant("a", None)).unwrap();
        store.insert_grant(&grant("b", Some(5_000))).unwrap();
        let ids = |now| {
            store
                .active_grants_for("user", "conversation.delete", now)
                .unwrap()
                .into_iter()
                .map(|g| g.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(4_999), ["a", "b"]);
        assert_eq!(ids(5_000), ["a"], "expiry is exclusive");

        let revoked = store.revoke_grant("a", 6_000).unwrap().unwrap();
        assert_eq!(revoked.revoked_at_ms, Some(6_000));
        assert!(ids(6_000).is_empty());
        assert_eq!(store.revoke_grant("a", 7_000).unwrap(), None, "already revoked");
        assert_eq!(store.revoke_grant("missing", 7_000).unwrap(), None);
    }

    #[test]
    fn conversation_scope_needs_a_conversation() {
        let store = Store::open_in_memory().unwrap();
        let mut g = grant("c", None);
        g.scope = "conversation".into();
        assert!(store.insert_grant(&g).is_err());
        g.conversation = Some("conv-1".into());
        store.insert_grant(&g).unwrap();
    }
}
