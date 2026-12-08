import { useState, type RefObject } from "react";

import type { Conversation } from "../api/client";

interface Props {
  /** null for a new conversation that has no messages yet. */
  conversation: Conversation | null;
  model: string | null;
  /** Models installed in Ollama. */
  models: string[];
  busy: boolean;
  onModel: (model: string) => void;
  onRename: (title: string) => Promise<boolean>;
  onDelete: () => void;
  headingRef: RefObject<HTMLHeadingElement | null>;
}

export function ConversationHeader({ conversation, model, models, busy, onModel, onRename, onDelete, headingRef }: Props) {
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);

  // A conversation's model may have been removed from Ollama since; keep it
  // listed so the choice stays visible.
  const options = model && !models.includes(model) ? [model, ...models] : models;

  async function saveTitle() {
    if (await onRename(title)) setEditing(false);
  }

  return (
    <header className="chat-header">
      <div className="chat-header-row">
        <span className="label">Chat</span>
        <label className="model-picker">
          <span className="label">Model</span>
          <select
            className="field mono"
            value={model ?? ""}
            disabled={busy || options.length === 0}
            onChange={(e) => {
              onModel(e.target.value);
            }}
          >
            {options.length === 0 && <option value="">none installed</option>}
            {model === null && options.length > 0 && <option value="">pick a model</option>}
            {options.map((name) => (
              <option key={name} value={name}>
                {models.includes(name) ? name : `${name} (not installed)`}
              </option>
            ))}
          </select>
        </label>
      </div>

      <div className="chat-header-row">
        {editing && conversation ? (
          <form
            className="rename"
            onSubmit={(e) => {
              e.preventDefault();
              void saveTitle();
            }}
          >
            <input
              className="field rename-input"
              aria-label="Conversation title"
              value={title}
              maxLength={200}
              autoFocus
              onChange={(e) => {
                setTitle(e.target.value);
              }}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  setEditing(false);
                }
              }}
            />
            <button type="submit" className="button button-primary">
              Save
            </button>
            <button
              type="button"
              className="button"
              onClick={() => {
                setEditing(false);
              }}
            >
              Cancel
            </button>
          </form>
        ) : (
          <h1 id="section-heading" className="section-heading chat-title" tabIndex={-1} ref={headingRef}>
            {conversation?.title ?? "New conversation"}
          </h1>
        )}

        {conversation && !editing && (
          <div className="chat-actions">
            {confirmDelete ? (
              <>
                <span className="hint">Delete this conversation and its messages?</span>
                <button type="button" className="button button-danger" onClick={onDelete}>
                  Delete
                </button>
                <button
                  type="button"
                  className="button"
                  autoFocus
                  onClick={() => {
                    setConfirmDelete(false);
                  }}
                >
                  Keep
                </button>
              </>
            ) : (
              <>
                <button
                  type="button"
                  className="button button-quiet"
                  onClick={() => {
                    setTitle(conversation.title);
                    setEditing(true);
                  }}
                >
                  Rename
                </button>
                <button
                  type="button"
                  className="button button-quiet"
                  onClick={() => {
                    setConfirmDelete(true);
                  }}
                >
                  Delete…
                </button>
              </>
            )}
          </div>
        )}
      </div>
    </header>
  );
}
