import { useRef, useState, type KeyboardEvent, type SyntheticEvent } from "react";

interface Props {
  /** A reply is being written in this conversation. */
  busy: boolean;
  /** Why sending is not possible right now, or null when it is. */
  blockedReason: string | null;
  onSend: (text: string) => Promise<boolean>;
  onStop: () => void;
}

export function Composer({ busy, blockedReason, onSend, onStop }: Props) {
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const input = useRef<HTMLTextAreaElement>(null);
  const canSend = !busy && !sending && blockedReason === null && text.trim().length > 0;

  async function submit(event?: SyntheticEvent) {
    event?.preventDefault();
    if (!canSend) return;
    // Clear the box at once, as the message moves to the transcript, rather
    // than when the reply finishes.
    const sent = text;
    setText("");
    setSending(true);
    const accepted = await onSend(sent);
    setSending(false);
    // The core refused it, so nothing was saved: put the text back unless
    // something new has been typed meanwhile, so nothing typed is lost.
    if (!accepted) setText((current) => (current === "" ? sent : current));
    input.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      void submit();
    } else if (event.key === "Escape" && busy) {
      event.preventDefault();
      onStop();
    }
  }

  return (
    <form className="composer" onSubmit={(e) => void submit(e)}>
      <textarea
        ref={input}
        className="composer-input"
        aria-label="Message"
        placeholder="Write a message"
        rows={2}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
        }}
        onKeyDown={onKeyDown}
      />
      <div className="composer-bar">
        <span className="composer-hint mono">
          {blockedReason ?? (busy ? "Esc stops the reply" : "Enter sends · Shift+Enter adds a line")}
        </span>
        {busy ? (
          <button type="button" className="button" onClick={onStop}>
            Stop
          </button>
        ) : (
          <button type="submit" className="button button-primary" disabled={!canSend}>
            Send
          </button>
        )}
      </div>
    </form>
  );
}
