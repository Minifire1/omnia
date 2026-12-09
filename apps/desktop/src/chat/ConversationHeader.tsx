import { useState, type RefObject } from "react";

import type { CloudStatus, Conversation, ModelChoice } from "../api/client";
import { usd } from "./format";

interface Props {
  /** null for a new conversation that has no messages yet. */
  conversation: Conversation | null;
  choice: ModelChoice | null;
  /** Models installed in Ollama. */
  models: string[];
  /** Cloud models and whether they can be used; null while unknown. */
  cloud: CloudStatus | null;
  /** What this conversation's cloud replies cost so far, in billionths of a dollar. */
  cloudCost: number;
  busy: boolean;
  onModel: (choice: ModelChoice) => void;
  onRename: (title: string) => Promise<boolean>;
  onDelete: () => void;
  headingRef: RefObject<HTMLHeadingElement | null>;
}

/**
 * Select values: a local model is its Ollama name; a cloud model is
 * prefixed with "cloud " (Ollama names never contain spaces).
 */
const CLOUD_PREFIX = "cloud ";

function encode(choice: ModelChoice): string {
  return choice.provider === "anthropic" ? CLOUD_PREFIX + choice.model : choice.model;
}

function decode(value: string): ModelChoice | null {
  if (!value) return null;
  return value.startsWith(CLOUD_PREFIX)
    ? { provider: "anthropic", model: value.slice(CLOUD_PREFIX.length) }
    : { provider: "ollama", model: value };
}

export function ConversationHeader({
  conversation,
  choice,
  models,
  cloud,
  cloudCost,
  busy,
  onModel,
  onRename,
  onDelete,
  headingRef,
}: Props) {
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState("");

  const local = choice?.provider === "ollama" ? choice.model : null;
  // A conversation's model may have been removed from Ollama since; keep it
  // listed so the choice stays visible.
  const options = local && !models.includes(local) ? [local, ...models] : models;
  const cloudModels = cloud?.models ?? [];
  const cloudReady = cloud?.available === true;
  const empty = options.length === 0 && cloudModels.length === 0;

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
            value={choice ? encode(choice) : ""}
            disabled={busy || empty}
            onChange={(e) => {
              const next = decode(e.target.value);
              if (next) onModel(next);
            }}
          >
            {empty && <option value="">none installed</option>}
            {choice === null && !empty && <option value="">pick a model</option>}
            <optgroup label="On this PC · Ollama">
              {options.length === 0 && (
                <option value="" disabled>
                  none installed
                </option>
              )}
              {options.map((name) => (
                <option key={name} value={encode({ provider: "ollama", model: name })}>
                  {models.includes(name) ? name : `${name} (not installed)`}
                </option>
              ))}
            </optgroup>
            {cloudModels.length > 0 && (
              <optgroup label={cloudReady ? "Cloud · Anthropic · asks before each message" : "Cloud · Anthropic · not available"}>
                {cloudModels.map((m) => {
                  const value = encode({ provider: "anthropic", model: m.id });
                  const current = choice?.provider === "anthropic" && choice.model === m.id;
                  return (
                    // A conversation already on a cloud model keeps showing it.
                    <option key={m.id} value={value} disabled={!cloudReady && !current}>
                      {m.label}
                    </option>
                  );
                })}
              </optgroup>
            )}
          </select>
        </label>
      </div>
      {cloudCost > 0 && (
        <p className="chat-cost mono" title="What this conversation's cloud replies cost so far">
          cloud cost {usd(cloudCost)}
        </p>
      )}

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
            {/* The core asks for approval first, unless a standing permission covers it. */}
            <button type="button" className="button button-quiet" onClick={onDelete}>
              Delete
            </button>
          </div>
        )}
      </div>
    </header>
  );
}
