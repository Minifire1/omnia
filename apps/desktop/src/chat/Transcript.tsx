import { memo, useEffect, useRef, useState, type KeyboardEvent } from "react";

import type { Message, Note } from "../api/client";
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
  onOpenNote: (noteId: string) => void;
  /** Replies already saved as notes, by message id. */
  savedNotes: ReadonlyMap<string, Note>;
  onSaveAsNote: (message: Message) => void;
  /** Writes the finished last reply again. */
  onRegenerate: () => void;
  /** Continues the last reply after it was cut off at its length limit. */
  onContinue: () => void;
  /**
   * Replaces one of the user's messages and sends it again. Resolves false
   * when nothing was sent (refused or denied), so the edit stays open.
   * Stable across renders, like `onSaveAsNote`.
   */
  onEdit: (message: Message, text: string) => Promise<boolean>;
  /** No reply is being written, so messages can be edited and replies redone. */
  idle: boolean;
  /** Why sending is not possible right now, or null when it is. */
  blockedReason: string | null;
}

/** Failures the user fixes in Settings: the key, its access, or the cap. */
const SETTINGS_ERRORS = new Set(["no_key", "cloud_auth", "cloud_forbidden", "credential_error"]);

/**
 * The conversation as a ledger: who spoke in a mono gutter on the left, the
 * text at reading width on the right, turns separated by hairlines.
 */
export function Transcript({
  messages,
  onRetry,
  canRetry,
  escalation,
  onOpenSettings,
  onOpenNote,
  savedNotes,
  onSaveAsNote,
  onRegenerate,
  onContinue,
  onEdit,
  idle,
  blockedReason,
}: Props) {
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
        {messages.map((m, i) => {
          const isLast = m === last;
          const finished = m.status === "complete" || m.status === "stopped";
          return (
            <Turn
              key={m.id}
              message={m}
              onRetry={canRetry && isLast ? onRetry : undefined}
              escalation={isLast ? escalation : null}
              onOpenSettings={onOpenSettings}
              onOpenNote={onOpenNote}
              savedNote={savedNotes.get(m.id) ?? null}
              onSaveAsNote={onSaveAsNote}
              onRegenerate={idle && isLast && m.role === "assistant" && finished ? onRegenerate : undefined}
              onContinue={
                idle && isLast && m.status === "complete" && m.cutOff && m.content.trim() ? onContinue : undefined
              }
              onEdit={idle && m.role === "user" ? onEdit : undefined}
              later={messages.length - i - 1}
              blockedReason={blockedReason}
            />
          );
        })}
      </ol>
    </div>
  );
}

interface TurnProps {
  message: Message;
  onRetry?: (() => void) | undefined;
  escalation: Escalation | null;
  onOpenSettings: () => void;
  onOpenNote: (noteId: string) => void;
  savedNote: Note | null;
  onSaveAsNote: (message: Message) => void;
  onRegenerate?: (() => void) | undefined;
  onContinue?: (() => void) | undefined;
  onEdit?: ((message: Message, text: string) => Promise<boolean>) | undefined;
  /** How many messages come after this one. */
  later: number;
  blockedReason: string | null;
}

/** After this long without a word, say what is probably happening. */
const LOADING_HINT_AFTER_S = 10;

/**
 * Shown until the first word of a reply arrives. Ollama loads a model into
 * memory on its first use, which can take a minute, so the wait is timed and
 * explained instead of looking stuck.
 */
function Waiting() {
  const [seconds, setSeconds] = useState(0);
  useEffect(() => {
    const started = Date.now();
    const timer = setInterval(() => {
      setSeconds(Math.floor((Date.now() - started) / 1000));
    }, 1000);
    return () => {
      clearInterval(timer);
    };
  }, []);
  const clock = `${String(Math.floor(seconds / 60))}:${String(seconds % 60).padStart(2, "0")}`;
  return (
    <div className="turn-waiting mono" role="status">
      <p>
        Waiting for the model… <span className="turn-waiting-clock">{clock}</span>
      </p>
      {seconds >= LOADING_HINT_AFTER_S && (
        <p className="turn-waiting-hint">
          The model is probably still loading into memory. The first reply after it starts can take a minute; the next
          ones come quickly.
        </p>
      )}
    </div>
  );
}

const Turn = memo(function Turn({
  message,
  onRetry,
  escalation,
  onOpenSettings,
  onOpenNote,
  savedNote,
  onSaveAsNote,
  onRegenerate,
  onContinue,
  onEdit,
  later,
  blockedReason,
}: TurnProps) {
  const [editing, setEditing] = useState(false);
  const isUser = message.role === "user";
  const streaming = message.status === "streaming";
  const finished = message.status === "complete" || message.status === "stopped";
  const saveable = !isUser && finished && message.content.trim();
  const copyable = isUser || (finished && message.content.trim());
  return (
    <li
      className={`turn turn-${message.role}`}
      data-status={message.status}
      aria-busy={streaming || undefined}
    >
      <div className="turn-who label">{isUser ? "You" : (message.model ?? "Model")}</div>
      <div className="turn-body">
        {message.thinking && <Reasoning text={message.thinking} live={streaming && !message.content} />}
        {message.attachments.length > 0 && (
          <ul className="attachments attachments-sent" aria-label="Notes sent with this message">
            {message.attachments.map((a) => (
              <li key={a.noteId} className="attachment">
                <span className="label attachment-kind">Note</span>
                <button
                  type="button"
                  className="attachment-open"
                  title={`Open the note. The model received it as it was at revision ${String(a.revision)}.`}
                  onClick={() => {
                    onOpenNote(a.noteId);
                  }}
                >
                  {a.title || "Untitled"}
                </button>
                <span className="mono attachment-meta">rev {a.revision}</span>
              </li>
            ))}
          </ul>
        )}
        {isUser && editing && onEdit ? (
          <EditForm
            message={message}
            later={later}
            blockedReason={blockedReason}
            onSend={onEdit}
            onClose={() => {
              setEditing(false);
            }}
          />
        ) : isUser ? (
          <p className="turn-user-text">{message.content}</p>
        ) : message.content ? (
          <MessageBody text={message.content} />
        ) : streaming && !message.thinking ? (
          <Waiting />
        ) : null}
        {!isUser && (
          <Outcome message={message} onRetry={onRetry} escalation={escalation} onOpenSettings={onOpenSettings} />
        )}
        {!isUser && message.routeReason && !streaming && <p className="turn-route mono">{message.routeReason}</p>}
        {onContinue && (
          <div className="turn-cut">
            <p className="mono">Cut off at the reply length limit.</p>
            <button type="button" className="button" onClick={onContinue}>
              Continue
            </button>
          </div>
        )}
        {copyable && !editing && (
          <div className="turn-actions turn-actions-quiet" role="group" aria-label={isUser ? "Your message" : "Reply"}>
            <CopyButton text={message.content} />
            {onEdit && (
              <button
                type="button"
                className="button button-quiet"
                onClick={() => {
                  setEditing(true);
                }}
              >
                Edit
              </button>
            )}
            {onRegenerate && (
              <button type="button" className="button button-quiet" onClick={onRegenerate}>
                Regenerate
              </button>
            )}
            {saveable && !savedNote && (
              <button
                type="button"
                className="button button-quiet"
                onClick={() => {
                  onSaveAsNote(message);
                }}
              >
                Save as note
              </button>
            )}
          </div>
        )}
        {saveable && savedNote && (
          <p className="turn-saved mono" role="status">
            Saved as the note “{savedNote.title}”{" "}
            <button
              type="button"
              className="link-button"
              onClick={() => {
                onOpenNote(savedNote.id);
              }}
            >
              Open note
            </button>
          </p>
        )}
      </div>
    </li>
  );
});

/** How long "Copied" stays on the button. */
const COPIED_MS = 1500;

/** Copies the message as written (Markdown for replies) to the clipboard. */
function CopyButton({ text }: { text: string }) {
  const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
  useEffect(() => {
    if (state === "idle") return;
    const timer = setTimeout(() => {
      setState("idle");
    }, COPIED_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [state]);
  return (
    <button
      type="button"
      className="button button-quiet"
      onClick={() => {
        navigator.clipboard.writeText(text).then(
          () => {
            setState("copied");
          },
          () => {
            setState("failed");
          },
        );
      }}
    >
      <span aria-live="polite">{state === "copied" ? "Copied" : state === "failed" ? "Copy failed" : "Copy"}</span>
    </button>
  );
}

/** One of the user's messages, being rewritten in place before it is sent again. */
function EditForm({
  message,
  later,
  blockedReason,
  onSend,
  onClose,
}: {
  message: Message;
  later: number;
  blockedReason: string | null;
  onSend: (message: Message, text: string) => Promise<boolean>;
  onClose: () => void;
}) {
  const [text, setText] = useState(message.content);
  const [sending, setSending] = useState(false);
  const canSend = !sending && blockedReason === null && text.trim().length > 0;

  async function submit() {
    if (!canSend) return;
    setSending(true);
    // On success this turn is replaced by the new message, so the form goes away.
    const sent = await onSend(message, text);
    setSending(false);
    if (sent) onClose();
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      void submit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      onClose();
    }
  }

  // The reply to this message is replaced too; anything beyond it is removed.
  const removed = later > 1 ? later - 1 : 0;
  return (
    <form
      className="turn-edit"
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <textarea
        className="composer-input"
        aria-label="Edit message"
        value={text}
        // Focus goes straight into the text, as it does in the composer.
        autoFocus
        onChange={(e) => {
          setText(e.target.value);
        }}
        onKeyDown={onKeyDown}
      />
      <p className="turn-edit-hint mono">
        {blockedReason ??
          (removed > 0
            ? `Sending writes a new reply and removes the ${String(removed)} later ${removed === 1 ? "message" : "messages"}.`
            : "Sending writes a new reply in place of the current one.")}
      </p>
      <div className="turn-actions">
        <button type="submit" className="button button-primary" disabled={!canSend}>
          Send
        </button>
        <button type="button" className="button button-quiet" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}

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
function Outcome({
  message,
  onRetry,
  escalation,
  onOpenSettings,
}: Pick<TurnProps, "onRetry" | "escalation" | "onOpenSettings"> & { message: Message }) {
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
