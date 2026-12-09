//! What cloud requests used and cost. The chat domain decides what to record
//! and the spending rules; this module only reads and writes rows.
//! Costs are in billionths of a US dollar so the cheapest models still add up
//! exactly; times are Unix milliseconds.

use rusqlite::{Row, params};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRow {
    pub id: String,
    pub at_ms: i64,
    pub provider: String,
    pub model: String,
    pub conversation_id: Option<String>,
    pub message_id: Option<String>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_nano_usd: i64,
    /// True when the reply was cut off and part of the usage is OMNIA's own
    /// estimate rather than the provider's count.
    pub estimated: bool,
}

const COLUMNS: &str = "id, at_ms, provider, model, conversation_id, message_id, input_tokens, output_tokens, \
                       cache_read_tokens, cache_write_tokens, cost_nano_usd, estimated";

fn usage_row(row: &Row<'_>) -> rusqlite::Result<UsageRow> {
    let tokens = |i: usize| row.get::<_, i64>(i).map(|v| v.max(0) as u64);
    Ok(UsageRow {
        id: row.get(0)?,
        at_ms: row.get(1)?,
        provider: row.get(2)?,
        model: row.get(3)?,
        conversation_id: row.get(4)?,
        message_id: row.get(5)?,
        input_tokens: tokens(6)?,
        output_tokens: tokens(7)?,
        cache_read_tokens: tokens(8)?,
        cache_write_tokens: tokens(9)?,
        cost_nano_usd: row.get(10)?,
        estimated: row.get::<_, i64>(11)? != 0,
    })
}

impl Store {
    pub fn insert_usage(&self, usage: &UsageRow) -> Result<()> {
        self.conn().execute(
            &format!("INSERT INTO cloud_usage ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)"),
            params![
                usage.id,
                usage.at_ms,
                usage.provider,
                usage.model,
                usage.conversation_id,
                usage.message_id,
                usage.input_tokens as i64,
                usage.output_tokens as i64,
                usage.cache_read_tokens as i64,
                usage.cache_write_tokens as i64,
                usage.cost_nano_usd,
                usage.estimated as i64,
            ],
        )?;
        Ok(())
    }

    /// Total cost and number of requests at or after `since_ms`.
    pub fn usage_total_since(&self, since_ms: i64) -> Result<(i64, u64)> {
        let (cost, count): (i64, i64) = self.conn().query_row(
            "SELECT COALESCE(SUM(cost_nano_usd), 0), COUNT(*) FROM cloud_usage WHERE at_ms >= ?1",
            [since_ms],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((cost, count.max(0) as u64))
    }

    /// The newest rows, newest first.
    pub fn recent_usage(&self, limit: u32) -> Result<Vec<UsageRow>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {COLUMNS} FROM cloud_usage ORDER BY at_ms DESC, rowid DESC LIMIT ?1"))?;
        let rows = stmt.query_map([limit], usage_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every row of one conversation, oldest first.
    pub fn conversation_usage(&self, conversation_id: &str) -> Result<Vec<UsageRow>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare(&format!("SELECT {COLUMNS} FROM cloud_usage WHERE conversation_id = ?1 ORDER BY at_ms, rowid"))?;
        let rows = stmt.query_map([conversation_id], usage_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, at_ms: i64, conversation: Option<&str>, cost: i64) -> UsageRow {
        UsageRow {
            id: id.into(),
            at_ms,
            provider: "anthropic".into(),
            model: "claude-opus-5-5".into(),
            conversation_id: conversation.map(Into::into),
            message_id: None,
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cost_nano_usd: cost,
            estimated: false,
        }
    }

    #[test]
    fn totals_count_from_a_point_in_time() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.usage_total_since(0).unwrap(), (0, 0));
        store.insert_usage(&row("u1", 1_000, Some("c1"), 1_400_000)).unwrap();
        store.insert_usage(&row("u2", 2_000, Some("c2"), 600_000)).unwrap();
        store.insert_usage(&row("u3", 3_000, None, 1)).unwrap();
        assert_eq!(store.usage_total_since(0).unwrap(), (2_000_001, 3));
        assert_eq!(store.usage_total_since(2_000).unwrap(), (600_001, 2), "the boundary is included");
        assert_eq!(store.usage_total_since(3_001).unwrap(), (0, 0));

        let recent: Vec<_> = store.recent_usage(2).unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(recent, ["u3", "u2"]);
        assert_eq!(store.conversation_usage("c1").unwrap(), [row("u1", 1_000, Some("c1"), 1_400_000)]);
    }

    #[test]
    fn spending_survives_deleting_the_conversation() {
        let store = Store::open_in_memory().unwrap();
        store.create_conversation("c1", "Costly", "anthropic", Some("claude-opus-5-5")).unwrap();
        store.insert_usage(&row("u1", 1_000, Some("c1"), 5_000)).unwrap();
        assert!(store.delete_conversation("c1").unwrap());
        assert_eq!(store.usage_total_since(0).unwrap(), (5_000, 1));
    }
}
