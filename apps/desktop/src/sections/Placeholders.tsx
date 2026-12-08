import { SectionFrame } from "./SectionFrame";

interface Props {
  focusOnMount: boolean;
}

export function ChatSection({ focusOnMount }: Props) {
  return (
    <SectionFrame label="Chat" title="No conversations yet" focusOnMount={focusOnMount}>
      <div className="empty-state">
        <p>
          Chat with local models through Ollama is not built yet. Conversations will be stored on this PC and
          work without an internet connection.
        </p>
        <span className="label">Planned for milestone M1</span>
      </div>
    </SectionFrame>
  );
}

export function NotesSection({ focusOnMount }: Props) {
  return (
    <SectionFrame label="Notes" title="No notes yet" focusOnMount={focusOnMount}>
      <div className="empty-state">
        <p>
          Markdown notes with folders, history and full-text search are not built yet. They will live in the
          OMNIA data folder and export to plain .md files.
        </p>
        <span className="label">Planned for milestone M4</span>
      </div>
    </SectionFrame>
  );
}
