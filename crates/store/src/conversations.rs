//! Conversations and their messages. The chat domain owns the rules (titles,
//! which messages form the history); this module only reads and writes rows.

use rusqlite::{OptionalExtension, Row, params};

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationRow {
    pub id: String,
    pub title: String,
    /// The provider `model` belongs to: `ollama` or a cloud provider id.
    pub provider: String,
    pub model: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
}

/// Where a message stands. Only assistant replies are ever anything but
/// `Complete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageStatus {
    Complete,
    /// Being written right now.
    Streaming,
    /// The user stopped it; the text so far is kept.
    Stopped,
    /// It could not be produced; `error_*` says why.
    Failed,
    /// OMNIA closed while it was being written.
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub id: String,
    pub conversation_id: String,
    pub role: MessageRole,
    pub content: String,
    pub thinking: Option<String>,
    pub model: Option<String>,
    pub status: MessageStatus,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub eval_count: Option<u64>,
    pub eval_duration_ms: Option<u64>,
    pub created_at: String,
    /// The provider that wrote a reply (`None` on replies older than M3,
    /// which all came from Ollama).
    pub provider: Option<String>,
    /// Why the router sent the reply where it did, in one line.
    pub route_reason: Option<String>,
}

/// The final state of a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageOutcome {
    pub content: String,
    pub thinking: Option<String>,
    pub status: MessageStatus,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub eval_count: Option<u64>,
    pub eval_duration_ms: Option<u64>,
}

impl MessageRole {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

impl MessageStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Streaming => "streaming",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }
}

const CONVERSATION_COLUMNS: &str = "id, title, model, created_at, updated_at, provider";
const MESSAGE_COLUMNS: &str = "id, conversation_id, role, content, thinking, model, status, error_code, \
                               error_message, eval_count, eval_duration_ms, created_at, provider, route_reason";
const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%fZ', 'now')";

fn conversation_row(row: &Row<'_>) -> rusqlite::Result<ConversationRow> {
    Ok(ConversationRow {
        id: row.get(0)?,
        title: row.get(1)?,
        model: row.get(2)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
        provider: row.get(5)?,
    })
}

fn message_row(row: &Row<'_>) -> rusqlite::Result<MessageRow> {
    let role = match row.get_ref(2)?.as_str()? {
        "user" => MessageRole::User,
        _ => MessageRole::Assistant,
    };
    // The CHECK constraint limits the values; anything else cannot be stored.
    let status = match row.get_ref(6)?.as_str()? {
        "complete" => MessageStatus::Complete,
        "streaming" => MessageStatus::Streaming,
        "stopped" => MessageStatus::Stopped,
        "failed" => MessageStatus::Failed,
        _ => MessageStatus::Interrupted,
    };
    Ok(MessageRow {
        id: row.get(0)?,
        conversation_id: row.get(1)?,
        role,
        content: row.get(3)?,
        thinking: row.get(4)?,
        model: row.get(5)?,
        status,
        error_code: row.get(7)?,
        error_message: row.get(8)?,
        eval_count: row.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64),
        eval_duration_ms: row.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
        created_at: row.get(11)?,
        provider: row.get(12)?,
        route_reason: row.get(13)?,
    })
}

/// Escapes `%`, `_` and `\` so a search for "100%" matches literally.
fn like_pattern(query: &str) -> String {
    let mut pattern = String::from("%");
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

impl Store {
    pub fn create_conversation(
        &self,
        id: &str,
        title: &str,
        provider: &str,
        model: Option<&str>,
    ) -> Result<ConversationRow> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO conversations (id, title, provider, model) VALUES (?1, ?2, ?3, ?4)",
            params![id, title, provider, model],
        )?;
        Ok(conn.query_row(
            &format!("SELECT {CONVERSATION_COLUMNS} FROM conversations WHERE id = ?1"),
            [id],
            conversation_row,
        )?)
    }

    pub fn conversation(&self, id: &str) -> Result<Option<ConversationRow>> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {CONVERSATION_COLUMNS} FROM conversations WHERE id = ?1"),
                [id],
                conversation_row,
            )
            .optional()?)
    }

    /// Conversations whose title contains `query` (case-insensitive for
    /// ASCII), most recently active first. An empty query lists all.
    pub fn list_conversations(&self, query: &str) -> Result<Vec<ConversationRow>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {CONVERSATION_COLUMNS} FROM conversations
             WHERE ?1 = '' OR title LIKE ?2 ESCAPE '\\'
             ORDER BY updated_at DESC, rowid DESC"
        ))?;
        let rows = stmt.query_map(params![query, like_pattern(query)], conversation_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Returns false if the conversation does not exist.
    pub fn rename_conversation(&self, id: &str, title: &str) -> Result<bool> {
        Ok(self.conn().execute("UPDATE conversations SET title = ?2 WHERE id = ?1", params![id, title])? > 0)
    }

    pub fn set_conversation_model(&self, id: &str, provider: &str, model: &str) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE conversations SET provider = ?2, model = ?3 WHERE id = ?1",
            params![id, provider, model],
        )? > 0)
    }

    /// Deletes the conversation and all its messages.
    pub fn delete_conversation(&self, id: &str) -> Result<bool> {
        Ok(self.conn().execute("DELETE FROM conversations WHERE id = ?1", [id])? > 0)
    }

    pub fn messages(&self, conversation_id: &str) -> Result<Vec<MessageRow>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare(&format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE conversation_id = ?1 ORDER BY rowid"))?;
        let rows = stmt.query_map([conversation_id], message_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a message and marks the conversation as just active.
    pub fn insert_message(
        &self,
        id: &str,
        conversation_id: &str,
        role: MessageRole,
        content: &str,
        model: Option<&str>,
        status: MessageStatus,
    ) -> Result<MessageRow> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO messages (id, conversation_id, role, content, model, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, conversation_id, role.as_str(), content, model, status.as_str()],
        )?;
        tx.execute(&format!("UPDATE conversations SET updated_at = {NOW} WHERE id = ?1"), [conversation_id])?;
        let row = tx.query_row(&format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"), [id], message_row)?;
        tx.commit()?;
        Ok(row)
    }

    /// Records which provider writes a reply and why the router chose it.
    pub fn set_message_route(&self, id: &str, provider: &str, route_reason: &str) -> Result<MessageRow> {
        let conn = self.conn();
        conn.execute(
            "UPDATE messages SET provider = ?2, route_reason = ?3 WHERE id = ?1",
            params![id, provider, route_reason],
        )?;
        Ok(conn.query_row(&format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"), [id], message_row)?)
    }

    /// Writes the final text and state of a reply.
    pub fn finish_message(&self, id: &str, outcome: &MessageOutcome) -> Result<MessageRow> {
        let conn = self.conn();
        conn.execute(
            "UPDATE messages SET content = ?2, thinking = ?3, status = ?4, error_code = ?5, error_message = ?6,
                                 eval_count = ?7, eval_duration_ms = ?8
             WHERE id = ?1",
            params![
                id,
                outcome.content,
                outcome.thinking,
                outcome.status.as_str(),
                outcome.error_code,
                outcome.error_message,
                outcome.eval_count.map(|v| v as i64),
                outcome.eval_duration_ms.map(|v| v as i64),
            ],
        )?;
        Ok(conn.query_row(&format!("SELECT {MESSAGE_COLUMNS} FROM messages WHERE id = ?1"), [id], message_row)?)
    }

    pub fn delete_message(&self, id: &str) -> Result<bool> {
        Ok(self.conn().execute("DELETE FROM messages WHERE id = ?1", [id])? > 0)
    }

    /// Replies still marked as streaming when OMNIA starts were cut off by
    /// the app closing. Marks them interrupted and returns how many.
    pub fn mark_streaming_interrupted(&self) -> Result<usize> {
        Ok(self.conn().execute("UPDATE messages SET status = 'interrupted' WHERE status = 'streaming'", [])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_with_conversation() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.create_conversation("c1", "Rust lifetimes", "ollama", Some("qwen3:8b")).unwrap();
        store
    }

    #[test]
    fn conversation_round_trip_rename_and_model() {
        let store = store_with_conversation();
        let row = store.conversation("c1").unwrap().unwrap();
        assert_eq!(row.title, "Rust lifetimes");
        assert_eq!(row.model.as_deref(), Some("qwen3:8b"));

        assert!(store.rename_conversation("c1", "Borrowing").unwrap());
        assert!(store.set_conversation_model("c1", "anthropic", "claude-opus-5-5").unwrap());
        let row = store.conversation("c1").unwrap().unwrap();
        assert_eq!(
            (row.title.as_str(), row.provider.as_str(), row.model.as_deref()),
            ("Borrowing", "anthropic", Some("claude-opus-5-5"))
        );

        assert!(!store.rename_conversation("missing", "x").unwrap());
        assert_eq!(store.conversation("missing").unwrap(), None);
    }

    #[test]
    fn search_matches_titles_literally_and_lists_recent_first() {
        let store = store_with_conversation();
        store.create_conversation("c2", "Budget 100% done", "ollama", None).unwrap();
        store.create_conversation("c3", "Trip to Rome", "ollama", None).unwrap();
        // c1 becomes the most recently active.
        std::thread::sleep(std::time::Duration::from_millis(5));
        store.insert_message("m1", "c1", MessageRole::User, "hi", None, MessageStatus::Complete).unwrap();

        let all: Vec<_> = store.list_conversations("").unwrap().into_iter().map(|c| c.id).collect();
        assert_eq!(all, ["c1", "c3", "c2"]);

        let ids = |q: &str| store.list_conversations(q).unwrap().into_iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids("rust"), ["c1"], "case-insensitive");
        assert_eq!(ids("100%"), ["c2"]);
        assert_eq!(ids("%"), ["c2"], "% is literal, not a wildcard");
        assert_eq!(ids("_"), Vec::<String>::new(), "_ is literal, not a wildcard");
        assert!(ids("nothing like this").is_empty());
    }

    #[test]
    fn messages_keep_order_and_a_reply_is_finished_in_place() {
        let store = store_with_conversation();
        store.insert_message("b", "c1", MessageRole::User, "Question", None, MessageStatus::Complete).unwrap();
        let reply = store
            .insert_message("a", "c1", MessageRole::Assistant, "", Some("qwen3:8b"), MessageStatus::Streaming)
            .unwrap();
        assert_eq!(reply.status, MessageStatus::Streaming);
        assert_eq!(reply.provider, None);
        let routed = store.set_message_route("a", "ollama", "Local: qwen3:8b, chosen for this conversation").unwrap();
        assert_eq!(routed.provider.as_deref(), Some("ollama"));
        assert_eq!(routed.route_reason.as_deref(), Some("Local: qwen3:8b, chosen for this conversation"));

        let done = store
            .finish_message(
                "a",
                &MessageOutcome {
                    content: "Answer".into(),
                    thinking: Some("Hmm".into()),
                    status: MessageStatus::Complete,
                    error_code: None,
                    error_message: None,
                    eval_count: Some(12),
                    eval_duration_ms: Some(300),
                },
            )
            .unwrap();
        assert_eq!(done.content, "Answer");
        assert_eq!(done.eval_count, Some(12));

        let messages = store.messages("c1").unwrap();
        let ids: Vec<_> = messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["b", "a"], "insertion order, not id order");
        assert_eq!(messages[1].thinking.as_deref(), Some("Hmm"));
    }

    #[test]
    fn deleting_a_conversation_deletes_its_messages() {
        let store = store_with_conversation();
        store.insert_message("m1", "c1", MessageRole::User, "hi", None, MessageStatus::Complete).unwrap();
        assert!(store.delete_conversation("c1").unwrap());
        assert!(store.messages("c1").unwrap().is_empty());
        assert!(!store.delete_conversation("c1").unwrap());
    }

    #[test]
    fn unfinished_replies_are_marked_interrupted() {
        let store = store_with_conversation();
        store.insert_message("m1", "c1", MessageRole::Assistant, "", None, MessageStatus::Streaming).unwrap();
        assert_eq!(store.mark_streaming_interrupted().unwrap(), 1);
        assert_eq!(store.messages("c1").unwrap()[0].status, MessageStatus::Interrupted);
        assert_eq!(store.mark_streaming_interrupted().unwrap(), 0);
    }
}
