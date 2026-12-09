import { useState } from "react";

import { api, toUiError, type NoteSummary } from "../api/client";
import { useApproval } from "../permissions/ApprovalProvider";
import { savedAt } from "./time";

interface Props {
  notes: NoteSummary[];
  onRestored: (id: string) => void;
  onDeleted: (ids: string[]) => void;
}

/**
 * Notes moved to the trash. Restoring puts a note back where it was (or
 * outside any folder, if its folder is gone). Deleting for good asks first.
 */
export function TrashView({ notes, onRestored, onDeleted }: Props) {
  const withApproval = useApproval();
  const [error, setError] = useState<string | null>(null);

  async function attempt(run: () => Promise<void>) {
    setError(null);
    try {
      await run();
    } catch (e) {
      setError(toUiError(e).message);
    }
  }

  return (
    <section className="trash" aria-labelledby="trash-heading">
      <div className="trash-head">
        <div>
          <span className="label">Notes</span>
          <h2 id="trash-heading" className="chat-title">
            Trash
          </h2>
        </div>
        {notes.length > 0 && (
          <button
            type="button"
            className="button button-quiet button-danger"
            onClick={() =>
              void attempt(async () => {
                const deleted = await withApproval(() => api.emptyTrash());
                if (deleted !== null) onDeleted(notes.map((n) => n.id));
              })
            }
          >
            Empty trash
          </button>
        )}
      </div>
      {error && (
        <p className="notice-error" role="alert">
          {error}
        </p>
      )}
      {notes.length === 0 ? (
        <div className="empty-state trash-empty">
          <p>The trash is empty. Notes you move to the trash stay here, with their history, until you delete them.</p>
        </div>
      ) : (
        <ul className="trash-list" aria-label="Notes in the trash">
          {notes.map((note) => (
            <li key={note.id} className="trash-item">
              <span className="trash-title">{note.title}</span>
              <span className="trash-when mono">Trashed {note.trashedAt ? savedAt(note.trashedAt) : ""}</span>
              <span className="trash-actions">
                <button
                  type="button"
                  className="button"
                  aria-label={`Restore ${note.title}`}
                  onClick={() =>
                    void attempt(async () => {
                      await api.restoreNote(note.id);
                      onRestored(note.id);
                    })
                  }
                >
                  Restore
                </button>
                <button
                  type="button"
                  className="button button-quiet button-danger"
                  aria-label={`Delete ${note.title} for good`}
                  onClick={() =>
                    void attempt(async () => {
                      const done = await withApproval(async () => {
                        await api.deleteNote(note.id);
                        return true;
                      });
                      if (done) onDeleted([note.id]);
                    })
                  }
                >
                  Delete for good
                </button>
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
