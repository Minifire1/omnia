import { SECTIONS, type SectionId } from "./sections";

interface Props {
  current: SectionId;
  onSelect: (id: SectionId) => void;
}

export function Sidebar({ current, onSelect }: Props) {
  return (
    <aside className="sidebar">
      <div className="wordmark" aria-hidden="true">
        OMNIA
        <span className="wordmark-dot" />
      </div>
      <nav aria-label="Sections">
        <ul className="nav-list">
          {SECTIONS.map((section) => (
            <li key={section.id}>
              <button
                type="button"
                className="nav-item"
                aria-current={section.id === current ? "page" : undefined}
                aria-keyshortcuts={`Control+${section.key}`}
                onClick={() => {
                  onSelect(section.id);
                }}
              >
                <span>{section.label}</span>
                <span className="nav-shortcut mono" aria-hidden="true">
                  Ctrl {section.key}
                </span>
              </button>
            </li>
          ))}
        </ul>
      </nav>
    </aside>
  );
}
