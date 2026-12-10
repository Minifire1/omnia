import { useCallback, useEffect, useRef, useState } from "react";

import { api, toUiError, type Folder, type Note, type NoteSummary } from "../api/client";
import { useApproval } from "../permissions/ApprovalProvider";
import { NoteEditor } from "./NoteEditor";
import { NoteList } from "./NoteList";
import { TrashView } from "./TrashView";

/** Asks the section to open a note, for example from Ctrl+K search. */
export interface OpenNote {
  noteId: string;
  /** Changes on every request, so asking twice for one note still opens it. */
  seq: number;
}

interface Props {
  focusOnMount: boolean;
  open: OpenNote | null;
  onSearch: () => void;
  onAttachToChat: (note: { id: string; title: string }) => void;
}

interface Notice {
  tone: "ok" | "error";
  text: string;
  /** Puts back a note that was just moved to the trash. */
  undo?: string;
}

function toSummary(note: Note): NoteSummary {
  return {
    id: note.id,
    folderId: note.folderId,
    title: note.title,
    revision: note.revision,
    createdAt: note.createdAt,
    updatedAt: note.updatedAt,
    trashedAt: note.trashedAt,
  };
}

function byRecent(a: NoteSummary, b: NoteSummary) {
  return b.updatedAt.localeCompare(a.updatedAt);
}

export function NotesSection({ focusOnMount, open, onSearch, onAttachToChat }: Props) {
  const heading = useRef<HTMLHeadingElement>(null);
  const withApproval = useApproval();
  const [notes, setNotes] = useState<NoteSummary[] | null>(null);
  const [trash, setTrash] = useState<NoteSummary[]>([]);
  const [folders, setFolders] = useState<Folder[]>([]);
  const [current, setCurrent] = useState<Note | null>(null);
  const [trashOpen, setTrashOpen] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);

  const reload = useCallback(async () => {
    const [list, trashed, folderList] = await Promise.all([api.notes(), api.trashedNotes(), api.folders()]);
    setNotes(list);
    setTrash(trashed);
    setFolders(folderList);
  }, []);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.notes(), api.trashedNotes(), api.folders()])
      .then(([list, trashed, folderList]) => {
        if (cancelled) return;
        setNotes(list);
        setTrash(trashed);
        setFolders(folderList);
      })
      .catch((e: unknown) => {
        if (!cancelled) setNotice({ tone: "error", text: toUiError(e).message });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (focusOnMount) heading.current?.focus();
  }, [focusOnMount]);

  const select = useCallback(async (id: string) => {
    setNotice(null);
    try {
      const note = await api.note(id);
      setCurrent(note);
      setTrashOpen(false);
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }, []);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    api.note(open.noteId).then(
      (note) => {
        if (cancelled) return;
        setCurrent(note);
        setTrashOpen(false);
      },
      (e: unknown) => {
        if (!cancelled) setNotice({ tone: "error", text: toUiError(e).message });
      },
    );
    return () => {
      cancelled = true;
    };
  }, [open]);

  const upsert = useCallback(
    (note: Note) => {
      setNotes((list) => [toSummary(note), ...(list ?? []).filter((n) => n.id !== note.id)].sort(byRecent));
      void api.folders().then(setFolders, () => undefined);
    },
    [],
  );

  const create = useCallback(
    async (folderId: string | null) => {
      setNotice(null);
      try {
        const note = await api.createNote(folderId, "");
        upsert(note);
        setCurrent(note);
        setTrashOpen(false);
      } catch (e) {
        setNotice({ tone: "error", text: toUiError(e).message });
      }
    },
    [upsert],
  );

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        void create(current?.folderId ?? null);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
    };
  }, [create, current?.folderId]);

  async function attempt(run: () => Promise<unknown>): Promise<boolean> {
    setNotice(null);
    try {
      await run();
      await reload();
      return true;
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
      return false;
    }
  }

  async function undoTrash(id: string) {
    if (await attempt(() => api.restoreNote(id))) await select(id);
  }

  async function exportFolder(id: string) {
    setNotice(null);
    try {
      const done = await withApproval(() => api.exportNotes(id));
      if (done) setNotice({ tone: "ok", text: `${String(done.notes)} notes saved to ${done.path}` });
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }

  return (
    <div className="chat notes">
      <div className="notes-column">
        <h1 className="notes-heading" tabIndex={-1} ref={heading}>
          Notes
        </h1>
        <NoteList
          notes={notes ?? []}
          folders={folders}
          trashCount={trash.length}
          selectedId={trashOpen ? null : (current?.id ?? null)}
          trashOpen={trashOpen}
          onSelect={(id) => void select(id)}
          onNew={(folderId) => void create(folderId)}
          onSearch={onSearch}
          onOpenTrash={() => {
            setNotice(null);
            setTrashOpen(true);
          }}
          onCreateFolder={(parentId, name) => attempt(() => api.createFolder(parentId, name))}
          onRenameFolder={(id, name) => attempt(() => api.renameFolder(id, name))}
          onDeleteFolder={(id) => void attempt(() => api.deleteFolder(id))}
          onExportFolder={(id) => void exportFolder(id)}
        />
      </div>
      <div className="chat-main">
        {notice && (
          <p
            className={notice.tone === "ok" ? "notes-notice" : "notice-error notes-error"}
            role={notice.tone === "ok" ? "status" : "alert"}
          >
            <span>{notice.text}</span>
            {notice.undo && (
              <button
                type="button"
                className="link-button"
                onClick={() => {
                  if (notice.undo) void undoTrash(notice.undo);
                }}
              >
                Undo
              </button>
            )}
          </p>
        )}
        {trashOpen ? (
          <TrashView
            notes={trash}
            onRestored={(id) => {
              void reload();
              setNotice({ tone: "ok", text: "Note restored." });
              if (current?.id === id) setCurrent(null);
            }}
            onDeleted={(ids) => {
              setTrash((list) => list.filter((n) => !ids.includes(n.id)));
              if (current && ids.includes(current.id)) setCurrent(null);
              void reload();
            }}
          />
        ) : current ? (
          <NoteEditor
            key={current.id}
            initial={current}
            folders={folders}
            onChanged={upsert}
            onAttachToChat={onAttachToChat}
            onCreated={(note) => {
              upsert(note);
              setCurrent(note);
            }}
            onTrashed={(note) => {
              setCurrent(null);
              void reload();
              setNotice({ tone: "ok", text: `“${note.title}” moved to the trash.`, undo: note.id });
            }}
          />
        ) : (
          <div className="transcript-empty notes-empty">
            <div className="empty-state">
              <p>
                {notes === null
                  ? "Opening notes…"
                  : notes.length === 0
                    ? "No notes yet. A note is Markdown text kept in OMNIA's data folder, with its history and full-text search."
                    : "Pick a note on the left, or find one by its words with Ctrl K."}
              </p>
              {notes !== null && (
                <button type="button" className="button" onClick={() => void create(null)}>
                  New note
                </button>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
