import { useState } from "react";

import type { Folder, NoteSummary } from "../api/client";
import { shortDate } from "../chat/format";

interface Props {
  notes: NoteSummary[];
  folders: Folder[];
  trashCount: number;
  selectedId: string | null;
  trashOpen: boolean;
  onSelect: (id: string) => void;
  onNew: (folderId: string | null) => void;
  onSearch: () => void;
  onOpenTrash: () => void;
  onCreateFolder: (parentId: string | null, name: string) => Promise<boolean>;
  onRenameFolder: (id: string, name: string) => Promise<boolean>;
  onDeleteFolder: (id: string) => void;
  onExportFolder: (id: string) => void;
}

/**
 * The notes column: search and new-note tools, then notes outside any
 * folder, then the folder tree, then the trash. Within a folder the most
 * recently changed note comes first.
 */
export function NoteList(props: Props) {
  const { notes, folders, selectedId, onSelect, onNew, onSearch } = props;
  const [creating, setCreating] = useState(false);
  const known = new Set(folders.map((f) => f.id));
  const loose = notes.filter((n) => n.folderId === null || !known.has(n.folderId));
  const top = folders.filter((f) => f.parentId === null || !known.has(f.parentId));

  return (
    <div className="conversations notes-list">
      <div className="conversations-tools">
        <button type="button" className="search-trigger field" aria-keyshortcuts="Control+K" onClick={onSearch}>
          <span>Search notes</span>
          <span className="nav-shortcut mono" aria-hidden="true">
            Ctrl K
          </span>
        </button>
        <button
          type="button"
          className="new-conversation"
          aria-keyshortcuts="Control+N"
          onClick={() => {
            onNew(null);
          }}
        >
          <span>New note</span>
          <span className="nav-shortcut mono" aria-hidden="true">
            Ctrl N
          </span>
        </button>
        {creating ? (
          <NameForm
            label="New folder name"
            initial=""
            submitLabel="Add"
            onCancel={() => {
              setCreating(false);
            }}
            onSubmit={async (name) => {
              if (await props.onCreateFolder(null, name)) setCreating(false);
            }}
          />
        ) : (
          <button
            type="button"
            className="new-conversation quiet"
            onClick={() => {
              setCreating(true);
            }}
          >
            <span>New folder</span>
          </button>
        )}
      </div>
      <div className="notes-groups">
        {notes.length === 0 && folders.length === 0 ? (
          <p className="conversations-empty hint">Notes you write appear here.</p>
        ) : null}
        {loose.length > 0 && <NoteItems label="Notes" notes={loose} selectedId={selectedId} onSelect={onSelect} />}
        {top.map((folder) => (
          <FolderGroup key={folder.id} folder={folder} {...props} />
        ))}
      </div>
      <button
        type="button"
        className="conversation-item notes-trash"
        aria-current={props.trashOpen ? "true" : undefined}
        onClick={props.onOpenTrash}
      >
        <span className="conversation-title">Trash</span>
        <span className="conversation-meta mono">{props.trashCount > 0 ? props.trashCount : ""}</span>
      </button>
    </div>
  );
}

function NoteItems({
  label,
  notes,
  selectedId,
  onSelect,
}: {
  label: string;
  notes: NoteSummary[];
  selectedId: string | null;
  onSelect: (id: string) => void;
}) {
  return (
    <ul className="conversation-list notes-items" aria-label={label}>
      {notes.map((n) => (
        <li key={n.id}>
          <button
            type="button"
            className="conversation-item"
            aria-current={n.id === selectedId ? "true" : undefined}
            onClick={() => {
              onSelect(n.id);
            }}
          >
            <span className="conversation-title">{n.title}</span>
            <span className="conversation-meta mono">{shortDate(n.updatedAt)}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}

function FolderGroup(props: Props & { folder: Folder }) {
  const { folder, notes, folders, selectedId, onSelect, onNew } = props;
  const [form, setForm] = useState<"rename" | "subfolder" | null>(null);
  const inside = notes.filter((n) => n.folderId === folder.id);
  const children = folders.filter((f) => f.parentId === folder.id);
  const empty = inside.length === 0 && children.length === 0;
  const tool = (label: string, name: string, run: () => void) => (
    <button type="button" className="link-button" aria-label={`${name} ${folder.name}`} onClick={run}>
      {label}
    </button>
  );

  return (
    <section className="folder" aria-label={`Folder ${folder.name}`}>
      <div className="folder-head">
        {form === "rename" ? (
          <NameForm
            label="Folder name"
            initial={folder.name}
            submitLabel="Save"
            onCancel={() => {
              setForm(null);
            }}
            onSubmit={async (name) => {
              if (await props.onRenameFolder(folder.id, name)) setForm(null);
            }}
          />
        ) : (
          <>
            <h2 className="folder-name label">{folder.name}</h2>
            <span className="folder-tools">
              {tool("+note", "New note in", () => {
                onNew(folder.id);
              })}
              {tool("+folder", "New folder in", () => {
                setForm("subfolder");
              })}
              {tool("rename", "Rename", () => {
                setForm("rename");
              })}
              {!empty &&
                tool("export", "Export", () => {
                  props.onExportFolder(folder.id);
                })}
              {empty &&
                tool("delete", "Delete", () => {
                  props.onDeleteFolder(folder.id);
                })}
            </span>
          </>
        )}
      </div>
      {form === "subfolder" && (
        <div className="folder-head">
          <NameForm
            label={`New folder in ${folder.name}`}
            initial=""
            submitLabel="Add"
            onCancel={() => {
              setForm(null);
            }}
            onSubmit={async (name) => {
              if (await props.onCreateFolder(folder.id, name)) setForm(null);
            }}
          />
        </div>
      )}
      {empty ? <p className="folder-empty hint">Empty</p> : null}
      {inside.length > 0 && (
        <NoteItems label={folder.name} notes={inside} selectedId={selectedId} onSelect={onSelect} />
      )}
      {children.map((child) => (
        <FolderGroup key={child.id} {...props} folder={child} />
      ))}
    </section>
  );
}

function NameForm({
  label,
  initial,
  submitLabel,
  onSubmit,
  onCancel,
}: {
  label: string;
  initial: string;
  submitLabel: string;
  onSubmit: (name: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [name, setName] = useState(initial);
  return (
    <form
      className="name-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (name.trim()) void onSubmit(name);
      }}
    >
      <input
        className="field"
        aria-label={label}
        value={name}
        maxLength={80}
        autoFocus
        onChange={(e) => {
          setName(e.target.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            onCancel();
          }
        }}
      />
      <button type="submit" className="button" disabled={!name.trim()}>
        {submitLabel}
      </button>
    </form>
  );
}
