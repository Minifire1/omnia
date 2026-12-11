import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";

interface Props {
  /** Where the conversation is shown; only message text inside it is searched. */
  root: RefObject<HTMLElement | null>;
  /** Changes whenever the shown text may have changed, so matches are found again. */
  content: unknown;
  onClose: () => void;
}

/** Message text: what the user wrote and the replies, not buttons or labels. */
const SEARCHED = ".turn-user-text, .turn-body .md";
const ALL = "chat-find";
const CURRENT = "chat-find-current";

/**
 * Ctrl+F inside the open conversation. Matches are painted with the CSS
 * Custom Highlight API, so the transcript's DOM is never changed; where it
 * is missing (tests), counting and scrolling still work.
 */
export function FindBar({ root, content, onClose }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [ranges, setRanges] = useState<Range[]>([]);
  const [current, setCurrent] = useState(0);

  useEffect(() => {
    input.current?.focus();
  }, []);

  // Find every match again when the query or the conversation changes.
  // The matches live in the DOM the transcript just rendered, so they can
  // only be read after it is committed.
  useLayoutEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setRanges(findRanges(root.current, query));
  }, [root, query, content]);

  // Keep the current match in range as matches come and go.
  const index = ranges.length === 0 ? -1 : Math.min(current, ranges.length - 1);

  useEffect(() => {
    const highlights = typeof CSS !== "undefined" ? CSS.highlights : undefined;
    const match = index >= 0 ? ranges[index] : undefined;
    if (highlights) {
      highlights.set(ALL, new Highlight(...ranges));
      if (match) highlights.set(CURRENT, new Highlight(match));
      else highlights.delete(CURRENT);
    }
    const target = match?.startContainer.parentElement;
    target?.scrollIntoView({ block: "center" });
    return () => {
      highlights?.delete(ALL);
      highlights?.delete(CURRENT);
    };
  }, [ranges, index]);

  function step(by: number) {
    if (ranges.length === 0) return;
    setCurrent((index + by + ranges.length) % ranges.length);
  }

  const count = query.trim() === "" ? "" : ranges.length === 0 ? "No matches" : `${String(index + 1)} of ${String(ranges.length)}`;

  return (
    <div className="find-bar" role="search" aria-label="Find in this chat">
      <input
        ref={input}
        type="search"
        className="field"
        placeholder="Find in this chat"
        aria-label="Find in this chat"
        aria-describedby="find-count"
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setCurrent(0);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            step(e.shiftKey ? -1 : 1);
          } else if (e.key === "Escape") {
            e.preventDefault();
            onClose();
          }
        }}
      />
      <span id="find-count" className="find-count mono" aria-live="polite">
        {count}
      </span>
      <button
        type="button"
        className="button button-quiet"
        disabled={ranges.length === 0}
        onClick={() => {
          step(-1);
        }}
        title="Previous match (Shift+Enter)"
      >
        Previous
      </button>
      <button
        type="button"
        className="button button-quiet"
        disabled={ranges.length === 0}
        onClick={() => {
          step(1);
        }}
        title="Next match (Enter)"
      >
        Next
      </button>
      <button type="button" className="button button-quiet" onClick={onClose} title="Close (Esc)">
        Close
      </button>
    </div>
  );
}

/** Every case-insensitive occurrence of `query` in the message text under `root`, in reading order. */
export function findRanges(root: HTMLElement | null, query: string): Range[] {
  const needle = query.trim().toLocaleLowerCase();
  if (!root || needle === "") return [];
  const ranges: Range[] = [];
  for (const block of root.querySelectorAll(SEARCHED)) {
    const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const text = (node.textContent ?? "").toLocaleLowerCase();
      for (let at = text.indexOf(needle); at !== -1; at = text.indexOf(needle, at + needle.length)) {
        const range = document.createRange();
        range.setStart(node, at);
        range.setEnd(node, at + needle.length);
        ranges.push(range);
      }
    }
  }
  return ranges;
}
