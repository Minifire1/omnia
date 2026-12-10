import { Fragment, useEffect, useId, useRef, useState } from "react";

import { api, toUiError, type Folder, type NoteSummary, type SearchHit } from "../api/client";
import { shortDate } from "../chat/format";

interface Props {
  onOpen: (note: NoteSummary) => void;
  onClose: () => void;
  /**
   * `attach` picks a note to send with a chat message: the empty box lists
   * the most recent notes, and notes in `skip` (already attached) are left
   * out. `open` (the default) is the Ctrl+K search.
   */
  mode?: "open" | "attach";
  skip?: readonly string[];
}

/** Recent notes listed in attach mode before anything is typed. */
const RECENT_NOTES = 8;

/** How long typing must pause before searching. */
const SEARCH_DELAY_MS = 120;

/**
 * Ctrl+K: full-text search over every note, from anywhere in OMNIA. Every
 * word typed must appear (as a word or the start of one); titles count more
 * than text. Arrow keys move, Enter opens, Escape closes.
 */
export function SearchPalette({ onOpen, onClose, mode = "open", skip = [] }: Props) {
  const attach = mode === "attach";
  const title = attach ? "Attach a note" : "Search notes";
  const verb = attach ? "attaches" : "opens";
  const ref = useRef<HTMLDialogElement>(null);
  const listId = useId();
  const [query, setQuery] = useState("");
  const [hits, setHits] = useState<SearchHit[] | null>(null);
  const [folders, setFolders] = useState<Folder[]>([]);
  const [active, setActive] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [recent, setRecent] = useState<SearchHit[] | null>(null);

  useEffect(() => {
    const dialog = ref.current;
    if (dialog && !dialog.open) dialog.showModal();
    api.folders().then(setFolders, () => undefined);
    return () => {
      dialog?.close();
    };
  }, []);

  useEffect(() => {
    if (!attach) return;
    api.notes().then(
      (notes) => {
        setRecent(notes.slice(0, RECENT_NOTES + skip.length).map((note) => ({ note, snippet: "" })));
      },
      (e: unknown) => {
        setError(toUiError(e).message);
      },
    );
    // Listed once, when the picker opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [attach]);

  useEffect(() => {
    if (!query.trim()) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      api
        .searchNotes(query)
        .then((found) => {
          if (cancelled) return;
          setHits(found);
          setActive(0);
          setError(null);
        })
        .catch((e: unknown) => {
          if (!cancelled) setError(toUiError(e).message);
        });
    }, SEARCH_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [query]);

  // Results stay hidden while the box is empty, except recent notes when attaching.
  const found = query.trim() ? hits : recent;
  const shown = found?.filter((h) => !skip.includes(h.note.id)).slice(0, query.trim() ? undefined : RECENT_NOTES) ?? null;
  const words = query.split(/\s+/).filter(Boolean);
  const folderName = (id: string | null) => folders.find((f) => f.id === id)?.name;

  function onKey(e: React.KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    const hits = shown;
    if (!hits?.length) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((i) => (i + 1) % hits.length);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((i) => (i - 1 + hits.length) % hits.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const hit = hits[active];
      if (hit) onOpen(hit.note);
    }
  }

  const optionId = (i: number) => `${listId}-${String(i)}`;
  return (
    <dialog
      ref={ref}
      className="palette"
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onClick={(e) => {
        if (e.target === ref.current) onClose();
      }}
    >
      <div className="palette-field">
        <span className="label" aria-hidden="true">
          {title}
        </span>
        <input
          className="palette-input"
          type="search"
          role="combobox"
          aria-label={title}
          aria-expanded={Boolean(shown?.length)}
          aria-controls={listId}
          aria-activedescendant={shown?.length ? optionId(active) : undefined}
          placeholder="Words from a title or text"
          autoFocus
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
          }}
          onKeyDown={onKey}
        />
      </div>
      {error && (
        <p className="notice-error" role="alert">
          {error}
        </p>
      )}
      <ul id={listId} className="palette-results" role="listbox" aria-label="Matching notes">
        {shown?.map((hit, i) => (
          <li
            key={hit.note.id}
            id={optionId(i)}
            role="option"
            aria-selected={i === active}
            className="palette-hit"
            onMouseEnter={() => {
              setActive(i);
            }}
            onClick={() => {
              onOpen(hit.note);
            }}
          >
            <span className="palette-hit-title">
              <Highlight text={hit.note.title} words={words} />
            </span>
            <span className="palette-hit-meta mono">
              {folderName(hit.note.folderId) ?? "No folder"} · {shortDate(hit.note.updatedAt)}
            </span>
            {hit.snippet && (
              <span className="palette-hit-snippet">
                <Highlight text={hit.snippet} words={words} />
              </span>
            )}
          </li>
        ))}
      </ul>
      <p className="palette-foot mono hint" aria-live="polite">
        {shown === null
          ? `Type to search every note · Enter ${verb} · Esc closes`
          : shown.length === 0
            ? query.trim()
              ? `No note contains every word of “${query.trim()}”.`
              : "No notes to attach yet. Write one in Notes first."
            : query.trim()
              ? `${String(shown.length)} ${shown.length === 1 ? "note" : "notes"} · ↑↓ to move · Enter ${verb}`
              : `Recent notes · type to search · ↑↓ to move · Enter ${verb}`}
      </p>
    </dialog>
  );
}

/** Marks the start of each word that begins with a searched word. */
function Highlight({ text, words }: { text: string; words: string[] }) {
  const terms = words.map((w) => w.replace(/[^\p{L}\p{N}]/gu, "")).filter(Boolean);
  if (terms.length === 0) return <>{text}</>;
  const escaped = terms.map((t) => t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const pattern = new RegExp(`(?<![\\p{L}\\p{N}])(${escaped.join("|")})`, "giu");
  const parts = text.split(pattern);
  return (
    <>
      {parts.map((part, i) =>
        i % 2 === 1 ? <mark key={i}>{part}</mark> : <Fragment key={i}>{part}</Fragment>,
      )}
    </>
  );
}
