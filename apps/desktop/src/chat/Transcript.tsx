import { memo, useEffect, useRef } from "react";

import type { Message } from "../api/client";
import { MessageBody } from "./MessageBody";
import { replyFacts, wordCount } from "./format";

/** A one-off retry with a cloud model, offered after a local reply failed. */
export interface Escalation {
  label: string;
  run: () => void;
}

interface Props {
  messages: Message[];
  onRetry: () => void;
  /** Retry is offered only on the last reply, and not while one is running. */
  canRetry: boolean;
  escalation: Escalation | null;
  onOpenSettings: () => void;
}

/** Failures the user fixes in Settings: the key, its access, or the cap. */
const SETTINGS_ERRORS = new Set(["no_key", "cloud_auth", "cloud_forbidden", "credential_error"]);

/**
 * The conversation as a ledger: who spoke in a mono gutter on the left, the
 * text at reading width on the right, turns separated by hairlines.
 */
export function Transcript({ messages, onRetry, canRetry, escalation, onOpenSettings }: Props) {
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const last = messages.at(-1);

  // Follow a streaming reply only while the reader is at the bottom.
  useEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [last?.content, last?.thinking, messages.length]);

  return (
    <div
      className="transcript"
      ref={scroller}
      onScroll={() => {
        const el = scroller.current;
        if (el) stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
      }}
    >
      <ol className="turns" aria-label="Messages">
        {messages.map((m) => (
          <Turn
            key={m.id}
            message={m}
            onRetry={canRetry && m === last ? onRetry : undefined}
            escalation={m === last ? escalation : null}
            onOpenSettings={onOpenSettings}
          />
        ))}
      </ol>
    </div>
  );
}

interface TurnProps {
  message: Message;
  onRetry?: (() => void) | undefined;
  escalation: Escalation | null;
  onOpenSettings: () => void;
}

const Turn = memo(function Turn({ message, onRetry, escalation, onOpenSettings }: TurnProps) {
  const isUser = message.role === "user";
  const streaming = message.status === "streaming";
  return (
    <li
      className={`turn turn-${message.role}`}
      data-status={message.status}
      aria-busy={streaming || undefined}
    >
      <div className="turn-who label">{isUser ? "You" : (message.model ?? "Model")}</div>
      <div className="turn-body">
        {message.thinking && <Reasoning text={message.thinking} live={streaming && !message.content} />}
        {isUser ? (
          <p className="turn-user-text">{message.content}</p>
        ) : message.content ? (
          <MessageBody text={message.content} />
        ) : streaming && !message.thinking ? (
          <p className="turn-waiting mono">Waiting for the model…</p>
        ) : null}
        {!isUser && (
          <Outcome message={message} onRetry={onRetry} escalation={escalation} onOpenSettings={onOpenSettings} />
        )}
        {!isUser && message.routeReason && !streaming && <p className="turn-route mono">{message.routeReason}</p>}
      </div>
    </li>
  );
});

function Reasoning({ text, live }: { text: string; live: boolean }) {
  return (
    <details className="reasoning">
      <summary className="label">
        {live ? "Reasoning…" : "Reasoning"} <span className="reasoning-count">· {wordCount(text)} words</span>
      </summary>
      <div className="reasoning-text">{text}</div>
    </details>
  );
}

/** What happened to a reply, in mono facts, with a way forward when it failed. */
function Outcome({ message, onRetry, escalation, onOpenSettings }: Omit<TurnProps, "message"> & { message: Message }) {
  const usage = message.usage && message.status !== "complete" ? replyFacts(message).join(" · ") : null;
  const hasActions = Boolean(onRetry ?? escalation ?? (message.errorCode && SETTINGS_ERRORS.has(message.errorCode)));
  const actions = hasActions && (
    <div className="turn-actions">
      {onRetry && <RetryButton onRetry={onRetry} />}
      {escalation && (
        <button type="button" className="button" onClick={escalation.run}>
          Try with {escalation.label}
        </button>
      )}
      {message.errorCode && SETTINGS_ERRORS.has(message.errorCode) && (
        <button type="button" className="button button-quiet" onClick={onOpenSettings}>
          Open Settings
        </button>
      )}
    </div>
  );
  switch (message.status) {
    case "streaming":
      return null;
    case "complete": {
      const facts = replyFacts(message);
      return facts.length ? <p className="turn-facts mono">{facts.join(" · ")}</p> : null;
    }
    case "stopped":
      return <p className="turn-facts mono">{usage ? `stopped · ${usage}` : "stopped"}</p>;
    case "interrupted":
      return (
        <div className="notice-error turn-error" role="note">
          <p>This reply was cut off when OMNIA closed.</p>
          {actions}
        </div>
      );
    case "failed":
      return (
        <div className="notice-error turn-error" role="note">
          <p>{message.errorMessage ?? "The reply could not be written."}</p>
          {message.errorCode === "model_not_found" && message.model && (
            <p className="mono turn-command">ollama pull {message.model}</p>
          )}
          {usage && <p className="mono">{usage}</p>}
          {actions}
        </div>
      );
  }
}

function RetryButton({ onRetry }: { onRetry: () => void }) {
  return (
    <button type="button" className="button" onClick={onRetry}>
      Retry
    </button>
  );
}
