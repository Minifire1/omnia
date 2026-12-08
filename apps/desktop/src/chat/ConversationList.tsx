import type { Conversation } from "../api/client";
import { shortDate } from "./format";

interface Props {
  conversations: Conversation[];
  query: string;
  onQuery: (query: string) => void;
  selectedId: string | null;
  onSelect: (id: string) => void;
  onNew: () => void;
  /** Conversations with a reply being written right now. */
  busyIds: ReadonlySet<string>;
}

export function ConversationList({ conversations, query, onQuery, selectedId, onSelect, onNew, busyIds }: Props) {
  return (
    <div className="conversations">
      <div className="conversations-tools">
        <input
          type="search"
          className="field"
          placeholder="Search titles"
          aria-label="Search conversation titles"
          value={query}
          onChange={(e) => {
            onQuery(e.target.value);
          }}
        />
        <button
          type="button"
          className="new-conversation"
          aria-current={selectedId === null ? "true" : undefined}
          aria-keyshortcuts="Control+N"
          onClick={onNew}
        >
          <span>New conversation</span>
          <span className="nav-shortcut mono" aria-hidden="true">
            Ctrl N
          </span>
        </button>
      </div>
      {conversations.length === 0 ? (
        <p className="conversations-empty hint">
          {query.trim() ? `No titles contain “${query.trim()}”.` : "Conversations you start appear here."}
        </p>
      ) : (
        <ul className="conversation-list" aria-label="Conversations">
          {conversations.map((c) => (
            <li key={c.id}>
              <button
                type="button"
                className="conversation-item"
                aria-current={c.id === selectedId ? "true" : undefined}
                onClick={() => {
                  onSelect(c.id);
                }}
              >
                <span className="conversation-title">{c.title}</span>
                <span className="conversation-meta mono">
                  {busyIds.has(c.id) ? <span className="busy-dot" aria-label="writing" /> : null}
                  {shortDate(c.updatedAt)}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
