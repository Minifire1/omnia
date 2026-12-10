import { Selection } from "@tiptap/pm/state";
import { EditorContent, useEditor, useEditorState, type Editor } from "@tiptap/react";
import { useCallback, useEffect, useRef, useState } from "react";

import { api, toUiError, type Folder, type Note } from "../api/client";
import { useApproval } from "../permissions/ApprovalProvider";
import { noteExtensions, noteMarkdown } from "./extensions";
import { HistoryPanel } from "./HistoryPanel";
import { SourceEditor } from "./SourceEditor";
import { savedAt } from "./time";

/** How long typing must pause before the note is saved. */
export const SAVE_DELAY_MS = 1000;

type SaveState =
  | { kind: "saved" }
  | { kind: "pending" }
  | { kind: "saving" }
  | { kind: "failed"; message: string }
  /** Someone else saved first; autosave stops until the user decides. */
  | { kind: "conflict"; revision: number };

interface Props {
  initial: Note;
  folders: Folder[];
  /** The note was saved, moved or restored: the list should show it. */
  onChanged: (note: Note) => void;
  /** The note was moved to the trash. */
  onTrashed: (note: Note) => void;
  /** A new note was made (a copy after a conflict): open it. */
  onCreated: (note: Note) => void;
  /** Attaches the note to a new chat message, once its edits are saved. */
  onAttachToChat: (note: { id: string; title: string }) => void;
}

/**
 * One note: its title, a Markdown editor and the actions on it. Edits are
 * saved on their own after a short pause, and when the note is closed. A
 * save names the revision it started from, so if the note was saved from
 * somewhere else in between, nothing is overwritten: the user chooses.
 */
export function NoteEditor({ initial, folders, onChanged, onTrashed, onCreated, onAttachToChat }: Props) {
  const withApproval = useApproval();
  const [title, setTitle] = useState(initial.title);
  const [note, setNote] = useState(initial);
  const [state, setState] = useState<SaveState>({ kind: "saved" });
  const [notice, setNotice] = useState<{ tone: "ok" | "error"; text: string } | null>(null);
  const [historyOpen, setHistoryOpen] = useState(false);
  // Rich text (Tiptap) or the Markdown itself (CodeMirror).
  const [source, setSource] = useState(false);
  // Bumped when the text is replaced from outside, so the source view reloads.
  const [loads, setLoads] = useState(0);

  // What the core holds, and what is on screen. Refs, so timers and the
  // final save on close always see the latest values.
  const saved = useRef({ revision: initial.revision, title: initial.title, body: initial.body });
  const draft = useRef({ title: initial.title, body: initial.body });
  const timer = useRef<number | undefined>(undefined);
  const inFlight = useRef<Promise<void> | null>(null);
  const blocked = useRef(false);

  const editor = useEditor({
    extensions: noteExtensions("Write here. Markdown shortcuts work: # heading, - list, > quote, ``` code."),
    content: initial.body,
    contentType: "markdown",
    editorProps: { attributes: { class: "note-body md", "aria-label": "Note text", spellcheck: "true" } },
    onUpdate: ({ editor: e }) => {
      draft.current.body = noteMarkdown(e);
      schedule();
    },
  });

  const isDirty = () => draft.current.title !== saved.current.title || draft.current.body !== saved.current.body;

  const save = useCallback(async (): Promise<void> => {
    window.clearTimeout(timer.current);
    if (blocked.current) return;
    if (inFlight.current) {
      await inFlight.current;
      return save();
    }
    if (!isDirty()) {
      setState({ kind: "saved" });
      return;
    }
    const { title: t, body } = draft.current;
    setState({ kind: "saving" });
    const run = (async () => {
      try {
        const next = await api.saveNote(initial.id, saved.current.revision, t, body);
        // The core trims the title and fills in "Untitled"; the text is kept as written.
        saved.current = { revision: next.revision, title: t, body: next.body };
        setNote(next);
        onChanged(next);
        setState(isDirty() ? { kind: "pending" } : { kind: "saved" });
      } catch (e) {
        const error = toUiError(e);
        if (error.code === "conflict") {
          blocked.current = true;
          const current = await api.note(initial.id).catch(() => null);
          setState({ kind: "conflict", revision: current?.revision ?? saved.current.revision + 1 });
        } else {
          setState({ kind: "failed", message: error.message });
        }
      }
    })();
    inFlight.current = run;
    await run;
    inFlight.current = null;
    // Typing during the save left more to save. (`blocked` may have been
    // set while awaiting; TypeScript cannot see that.)
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition
    if (isDirty() && !blocked.current) schedule();
  }, [initial.id, onChanged]);

  const saveRef = useRef(save);
  saveRef.current = save;

  function schedule() {
    if (blocked.current) return;
    setState((s) => (s.kind === "saving" ? s : { kind: "pending" }));
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void saveRef.current(), SAVE_DELAY_MS);
  }

  // Closing the note (switching notes or sections) saves what is left.
  useEffect(() => {
    function onHide() {
      if (document.visibilityState === "hidden") void saveRef.current();
    }
    document.addEventListener("visibilitychange", onHide);
    return () => {
      document.removeEventListener("visibilitychange", onHide);
      if (isDirty() && !blocked.current) void saveRef.current();
    };
  }, []);

  /** Saves pending edits first, so an action works on what is on screen. */
  async function settle(): Promise<boolean> {
    await save();
    return !blocked.current && !isDirty();
  }

  function showLoaded(next: Note) {
    saved.current = { revision: next.revision, title: next.title, body: next.body };
    draft.current = { title: next.title, body: next.body };
    setTitle(next.title);
    setNote(next);
    editor.commands.setContent(next.body, { contentType: "markdown", emitUpdate: false });
    if (!source) {
      // The editor may write the same text slightly differently; that is not an edit.
      draft.current.body = noteMarkdown(editor);
      saved.current.body = draft.current.body;
    }
    setLoads((n) => n + 1);
    onChanged(next);
  }

  async function discardMine() {
    try {
      const current = await api.note(initial.id);
      blocked.current = false;
      showLoaded(current);
      setState({ kind: "saved" });
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }

  async function keepBoth() {
    try {
      const copy = await api.createNote(note.folderId, `${draft.current.title.trim() || "Untitled"} (my copy)`);
      const filled = await api.saveNote(copy.id, copy.revision, copy.title, draft.current.body);
      blocked.current = false;
      await discardMine();
      onCreated(filled);
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }

  async function trash() {
    if (!(await settle())) return;
    try {
      const trashed = await api.trashNote(initial.id);
      blocked.current = true;
      onTrashed(trashed);
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }

  function toggleSource() {
    if (source) {
      // Back to rich text: show what was typed in the source view.
      editor.commands.setContent(draft.current.body, { contentType: "markdown", emitUpdate: false });
    }
    setSource(!source);
  }

  async function exportMd() {
    setNotice(null);
    if (!(await settle())) return;
    try {
      const result = await withApproval(() => api.exportNote(initial.id));
      if (result) setNotice({ tone: "ok", text: `Saved to ${result.path}` });
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }

  async function move(folderId: string | null) {
    try {
      const next = await api.moveNote(initial.id, folderId);
      setNote(next);
      onChanged(next);
    } catch (e) {
      setNotice({ tone: "error", text: toUiError(e).message });
    }
  }

  async function restore(versionId: string) {
    if (!(await settle())) return;
    try {
      const next = await api.restoreNoteVersion(initial.id, versionId, saved.current.revision);
      showLoaded(next);
      setState({ kind: "saved" });
      setNotice({ tone: "ok", text: "Version restored. The text it replaced is kept in the history." });
    } catch (e) {
      const error = toUiError(e);
      if (error.code === "conflict") {
        blocked.current = true;
        setState({ kind: "conflict", revision: saved.current.revision + 1 });
      } else {
        setNotice({ tone: "error", text: error.message });
      }
    }
  }

  return (
    <div
      className="note"
      onKeyDownCapture={(e) => {
        if (e.ctrlKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "s") {
          e.preventDefault();
          void save();
        }
      }}
    >
      <div className="note-main">
        <header className="note-header">
          <input
            className="note-title"
            aria-label="Note title"
            placeholder="Untitled"
            maxLength={200}
            value={title}
            onChange={(e) => {
              setTitle(e.target.value);
              draft.current.title = e.target.value;
              schedule();
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                // Focus now, not on the next frame as Tiptap's focus command
                // does, so keys typed right after Enter land in the text.
                const { state, view } = editor;
                view.dispatch(state.tr.setSelection(Selection.atStart(state.doc)));
                view.focus();
              }
            }}
          />
          <div className="note-meta">
            <label className="note-folder">
              <span className="label">Folder</span>
              <select
                className="field"
                value={note.folderId ?? ""}
                onChange={(e) => void move(e.target.value || null)}
              >
                <option value="">No folder</option>
                {folders.map((f) => (
                  <option key={f.id} value={f.id}>
                    {f.name}
                  </option>
                ))}
              </select>
            </label>
            <SaveStatus state={state} updatedAt={note.updatedAt} revision={note.revision} onRetry={() => void save()} />
            <div className="note-actions">
              <button
                type="button"
                className="button button-quiet"
                aria-expanded={historyOpen}
                onClick={() => {
                  setHistoryOpen((open) => !open);
                }}
              >
                History
              </button>
              <button
                type="button"
                className="button button-quiet"
                title="Opens Chat with this note attached to your next message"
                onClick={() => {
                  // The model should read what is on screen: save it first.
                  void save().then(() => {
                    onAttachToChat({ id: note.id, title: draft.current.title });
                  });
                }}
              >
                Ask in chat
              </button>
              <button type="button" className="button button-quiet" onClick={() => void exportMd()}>
                Export .md
              </button>
              <button type="button" className="button button-quiet button-danger" onClick={() => void trash()}>
                Move to trash
              </button>
            </div>
          </div>
          {notice && (
            <p className={notice.tone === "ok" ? "note-notice mono" : "notice-error"} role={notice.tone === "ok" ? "status" : "alert"}>
              {notice.text}
            </p>
          )}
          {state.kind === "conflict" && (
            <div className="note-conflict" role="alert">
              <p>
                This note was saved somewhere else since you opened it (it is now at revision {state.revision}). Your
                latest edits were not saved, and nothing was overwritten.
              </p>
              <div className="note-conflict-actions">
                <button type="button" className="button" onClick={() => void keepBoth()}>
                  Keep both: save mine as a new note
                </button>
                <button type="button" className="button button-quiet" onClick={() => void discardMine()}>
                  Discard mine and load the saved note
                </button>
              </div>
            </div>
          )}
        </header>
        <div className="note-toolbar" role="toolbar" aria-label="Formatting">
          {!source && <FormatButtons editor={editor} />}
          <button
            type="button"
            className="tool mono tool-source"
            aria-pressed={source}
            title="Show the note as Markdown text"
            onClick={toggleSource}
          >
            Markdown
          </button>
        </div>
        <div className="note-scroll">
          {source && (
            <div className="note-editor">
              <SourceEditor
                key={loads}
                initial={draft.current.body}
                onChange={(text) => {
                  draft.current.body = text;
                  schedule();
                }}
              />
            </div>
          )}
          {/* Kept mounted (only hidden) so the rich editor keeps its state. */}
          <EditorContent editor={editor} className="note-editor" hidden={source} />
        </div>
      </div>
      {historyOpen && (
        <HistoryPanel
          noteId={initial.id}
          revision={note.revision}
          onRestore={(id) => void restore(id)}
          onClose={() => {
            setHistoryOpen(false);
          }}
        />
      )}
    </div>
  );
}

function SaveStatus({
  state,
  updatedAt,
  revision,
  onRetry,
}: {
  state: SaveState;
  updatedAt: string;
  revision: number;
  onRetry: () => void;
}) {
  const text =
    state.kind === "saving"
      ? "Saving…"
      : state.kind === "pending"
        ? "Edited"
        : state.kind === "saved"
          ? `Saved ${savedAt(updatedAt)} · rev ${String(revision)}`
          : state.kind === "conflict"
            ? "Not saved: changed elsewhere"
            : "Not saved";
  return (
    <p className="note-status mono" data-state={state.kind} role="status" aria-live="polite">
      {text}
      {state.kind === "failed" && (
        <>
          <span className="visually-hidden">: {state.message}</span>
          <button type="button" className="link-button" onClick={onRetry} title={state.message}>
            Retry
          </button>
        </>
      )}
    </p>
  );
}

const TOOLS = [
  { id: "bold", label: "B", name: "Bold", run: (e: Editor) => e.chain().focus().toggleBold().run() },
  { id: "italic", label: "I", name: "Italic", run: (e: Editor) => e.chain().focus().toggleItalic().run() },
  { id: "strike", label: "S", name: "Strikethrough", run: (e: Editor) => e.chain().focus().toggleStrike().run() },
  { id: "code", label: "`", name: "Inline code", run: (e: Editor) => e.chain().focus().toggleCode().run() },
  { id: "h1", label: "H1", name: "H1 heading", run: (e: Editor) => e.chain().focus().toggleHeading({ level: 1 }).run() },
  { id: "h2", label: "H2", name: "H2 heading", run: (e: Editor) => e.chain().focus().toggleHeading({ level: 2 }).run() },
  { id: "h3", label: "H3", name: "H3 heading", run: (e: Editor) => e.chain().focus().toggleHeading({ level: 3 }).run() },
  { id: "bulletList", label: "•", name: "Bulleted list", run: (e: Editor) => e.chain().focus().toggleBulletList().run() },
  { id: "orderedList", label: "1.", name: "1. Numbered list", run: (e: Editor) => e.chain().focus().toggleOrderedList().run() },
  { id: "blockquote", label: ">", name: "Quote", run: (e: Editor) => e.chain().focus().toggleBlockquote().run() },
  { id: "codeBlock", label: "{}", name: "Code block", run: (e: Editor) => e.chain().focus().toggleCodeBlock().run() },
] as const;

function FormatButtons({ editor }: { editor: Editor }) {
  const active = useEditorState({
    editor,
    selector: ({ editor: e }) => ({
      bold: e.isActive("bold"),
      italic: e.isActive("italic"),
      strike: e.isActive("strike"),
      code: e.isActive("code"),
      h1: e.isActive("heading", { level: 1 }),
      h2: e.isActive("heading", { level: 2 }),
      h3: e.isActive("heading", { level: 3 }),
      bulletList: e.isActive("bulletList"),
      orderedList: e.isActive("orderedList"),
      blockquote: e.isActive("blockquote"),
      codeBlock: e.isActive("codeBlock"),
    }),
  });
  return (
    <>
      {TOOLS.map((tool) => (
        <button
          key={tool.id}
          type="button"
          className="tool mono"
          aria-label={tool.name}
          title={tool.name}
          aria-pressed={active[tool.id]}
          onMouseDown={(e) => {
            e.preventDefault(); // keep the selection in the editor
          }}
          onClick={() => {
            tool.run(editor);
          }}
        >
          {tool.label}
        </button>
      ))}
    </>
  );
}
