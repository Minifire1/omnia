import { useEffect, useState } from "react";

import { api, toUiError, type NoteVersion, type NoteVersionText } from "../api/client";
import { MessageBody } from "../chat/MessageBody";
import { savedAt } from "./time";

interface Props {
  noteId: string;
  /** The note's current revision; the list reloads when it changes. */
  revision: number;
  onRestore: (versionId: string) => void;
  onClose: () => void;
}

/**
 * The note's kept versions, newest first. Edits made within a few minutes
 * of each other are one version. Picking one shows it read-only; restoring
 * makes it the current text and keeps the replaced text as a version too.
 */
export function HistoryPanel({ noteId, revision, onRestore, onClose }: Props) {
  const [versions, setVersions] = useState<NoteVersion[] | null>(null);
  const [selected, setSelected] = useState<NoteVersionText | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    api
      .noteHistory(noteId)
      .then((list) => {
        if (!cancelled) setVersions(list);
      })
      .catch((e: unknown) => {
        if (!cancelled) setError(toUiError(e).message);
      });
    return () => {
      cancelled = true;
    };
  }, [noteId, revision]);

  async function pick(id: string) {
    try {
      setSelected(await api.noteVersion(id));
    } catch (e) {
      setError(toUiError(e).message);
    }
  }

  const current = versions?.[0]?.id;
  return (
    <aside className="history" aria-label="Note history">
      <div className="history-head">
        <h2 className="label">History</h2>
        <button type="button" className="link-button" onClick={onClose}>
          Close
        </button>
      </div>
      {error && (
        <p className="notice-error" role="alert">
          {error}
        </p>
      )}
      {versions === null ? (
        <p className="hint history-empty">Loading…</p>
      ) : (
        <ol className="history-list">
          {versions.map((v) => (
            <li key={v.id}>
              <button
                type="button"
                className="history-item"
                aria-current={selected?.id === v.id ? "true" : undefined}
                onClick={() => void pick(v.id)}
              >
                <span className="history-when mono">
                  {savedAt(v.savedAt)}
                  {v.id === current ? " · current" : ""}
                </span>
                <span className="history-title">{v.title}</span>
                <span className="history-size mono">
                  rev {v.revision} · {v.chars} chars
                </span>
              </button>
            </li>
          ))}
        </ol>
      )}
      {selected && (
        <div className="history-preview">
          <div className="history-preview-head">
            <span className="label">Saved {savedAt(selected.savedAt)}</span>
            <button
              type="button"
              className="button"
              disabled={selected.id === current}
              title={selected.id === current ? "This is the current text" : undefined}
              onClick={() => {
                onRestore(selected.id);
              }}
            >
              Restore this version
            </button>
          </div>
          <h3 className="history-preview-title">{selected.title}</h3>
          {selected.body.trim() ? <MessageBody text={selected.body} /> : <p className="hint">Empty</p>}
        </div>
      )}
    </aside>
  );
}
