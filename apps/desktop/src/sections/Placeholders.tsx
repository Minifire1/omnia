import { SectionFrame } from "./SectionFrame";

interface Props {
  focusOnMount: boolean;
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
