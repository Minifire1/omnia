export type SectionId = "chat" | "notes" | "settings";

export interface SectionDef {
  id: SectionId;
  label: string;
  /** Digit used with Ctrl to jump to the section. */
  key: string;
}

export const SECTIONS: readonly SectionDef[] = [
  { id: "chat", label: "Chat", key: "1" },
  { id: "notes", label: "Notes", key: "2" },
  { id: "settings", label: "Settings", key: "3" },
];
