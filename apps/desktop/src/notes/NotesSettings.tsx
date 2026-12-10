import { useEffect, useState } from "react";

import { api, toUiError, type SearchIndexStatus } from "../api/client";
import { useApproval } from "../permissions/ApprovalProvider";

/** Settings for notes: the search index and exporting every note. */
export function NotesSettings() {
  const withApproval = useApproval();
  const [status, setStatus] = useState<SearchIndexStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ tone: "ok" | "error"; text: string } | null>(null);

  useEffect(() => {
    let cancelled = false;
    api.searchIndexStatus().then(
      (s) => {
        if (!cancelled) setStatus(s);
      },
      (e: unknown) => {
        if (!cancelled) setMessage({ tone: "error", text: toUiError(e).message });
      },
    );
    return () => {
      cancelled = true;
    };
  }, []);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setMessage(null);
    try {
      await action();
    } catch (e) {
      setMessage({ tone: "error", text: toUiError(e).message });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="group">
      <h2 className="group-title">Notes</h2>
      <p className="mono hint">
        {status === null
          ? "Search index: checking…"
          : `Search index: ${String(status.indexed)} of ${String(status.notes)} notes · ${status.inStep ? "up to date" : "out of date"}`}
      </p>
      <div className="inline-form">
        <button
          type="button"
          className="button"
          disabled={busy}
          onClick={() =>
            void run(async () => {
              setStatus(await api.rebuildSearchIndex());
              setMessage({ tone: "ok", text: "Search index rebuilt from your notes." });
            })
          }
        >
          Rebuild search index
        </button>
        <button
          type="button"
          className="button"
          disabled={busy}
          onClick={() =>
            void run(async () => {
              const done = await withApproval(() => api.exportNotes(null));
              if (done) {
                setMessage({ tone: "ok", text: `${String(done.notes)} notes saved to ${done.path}` });
              }
            })
          }
        >
          Export all notes as .md
        </button>
      </div>
      {message && (
        <p className={message.tone === "ok" ? "mono hint audit-exported" : "notice-error"} role={message.tone === "ok" ? "status" : "alert"}>
          {message.text}
        </p>
      )}
      <p className="hint">
        Notes are kept in OMNIA&apos;s database with their history. The search index is a separate file (index.db)
        built from them; it is rebuilt by itself when it is missing or damaged. Exports are written to the exports
        folder in the data folder and never replace an existing file.
      </p>
    </div>
  );
}
