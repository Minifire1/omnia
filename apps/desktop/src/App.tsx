import { useCallback, useEffect, useState } from "react";

import { api, toUiError, type AppInfo, type AuditChain, type Preferences, type UiError } from "./api/client";
import { ChatSection } from "./chat/ChatSection";
import { ApprovalProvider } from "./permissions/ApprovalProvider";
import { NotesSection, type OpenNote } from "./notes/NotesSection";
import { SearchPalette } from "./notes/SearchPalette";
import { SettingsSection } from "./sections/SettingsSection";
import { SECTIONS, type SectionId } from "./shell/sections";
import { Sidebar } from "./shell/Sidebar";
import { StartupError } from "./shell/StartupError";
import { StatusBar } from "./shell/StatusBar";
import { useCloudStatus } from "./shell/cloud";
import { useOllamaStatus } from "./shell/ollama";
import { useAppliedTheme } from "./shell/theme";
import { Welcome } from "./shell/Welcome";
import type { NoteRef } from "./chat/Composer";

type Boot =
  | { state: "loading" }
  | { state: "ready"; info: AppInfo; prefs: Preferences }
  | { state: "failed"; error: UiError };

export function App() {
  const [boot, setBoot] = useState<Boot>({ state: "loading" });
  const [section, setSection] = useState<SectionId>("chat");
  // True only when the section was opened from the keyboard shortcut.
  const [focusHeading, setFocusHeading] = useState(false);
  const [searching, setSearching] = useState(false);
  const [openNote, setOpenNote] = useState<OpenNote | null>(null);
  /** A note the Notes section asked to attach to the next chat message. */
  const [incomingNote, setIncomingNote] = useState<{ note: NoteRef; seq: number } | null>(null);

  useEffect(() => {
    let cancelled = false;
    Promise.all([api.appInfo(), api.preferences()])
      .then(([info, prefs]) => {
        if (!cancelled) setBoot({ state: "ready", info, prefs });
      })
      .catch((e: unknown) => {
        if (!cancelled) setBoot({ state: "failed", error: toUiError(e) });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const prefs = boot.state === "ready" ? boot.prefs : undefined;
  useAppliedTheme(prefs?.theme);
  const ollama = useOllamaStatus(boot.state === "ready", prefs?.ollamaUrl);
  const cloud = useCloudStatus(boot.state === "ready");

  const setPrefs = useCallback((next: Preferences) => {
    setBoot((current) => (current.state === "ready" ? { ...current, prefs: next } : current));
  }, []);

  const setChain = useCallback((auditChain: AuditChain) => {
    setBoot((current) => (current.state === "ready" ? { ...current, info: { ...current.info, auditChain } } : current));
  }, []);

  const select = useCallback((id: SectionId, fromKeyboard: boolean) => {
    setSection(id);
    setFocusHeading(fromKeyboard);
  }, []);

  const showNote = useCallback((noteId: string) => {
    setSearching(false);
    setSection("notes");
    setFocusHeading(false);
    setOpenNote((prev) => ({ noteId, seq: (prev?.seq ?? 0) + 1 }));
  }, []);

  const attachToChat = useCallback((note: NoteRef) => {
    setSection("chat");
    setFocusHeading(false);
    setIncomingNote((prev) => ({ note, seq: (prev?.seq ?? 0) + 1 }));
  }, []);

  const openSettings = useCallback(() => {
    select("settings", false);
  }, [select]);

  const welcoming = boot.state === "ready" && !boot.prefs.welcomeDone;

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (welcoming) return;
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
      if (event.key.toLowerCase() === "k") {
        event.preventDefault();
        setSearching(true);
        return;
      }
      const target = SECTIONS.find((s) => s.key === event.key);
      if (target) {
        event.preventDefault();
        select(target.id, true);
      }
    }
    // Capture, so Ctrl+K works while typing in the note editor too.
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
    };
  }, [select, welcoming]);

  if (boot.state === "failed") return <StartupError error={boot.error} />;

  if (welcoming) {
    return (
      <Welcome
        info={boot.info}
        prefs={boot.prefs}
        ollama={ollama}
        onPreferencesSaved={setPrefs}
        onDone={(next, then) => {
          setPrefs(next);
          select(then, true);
        }}
      />
    );
  }

  return (
    <ApprovalProvider>
      <div className="shell">
        <Sidebar
          current={section}
          onSelect={(id) => {
            select(id, false);
          }}
        />
        <main className="shell-main">
          {boot.state === "loading" ? (
            <p className="loading">Opening workspace…</p>
          ) : section === "chat" ? (
            <ChatSection
              key="chat"
              ollama={ollama}
              cloud={cloud}
              defaultModel={boot.prefs.defaultModel}
              onModelUsed={(model) => {
                setPrefs({ ...boot.prefs, defaultModel: model });
              }}
              onOpenSettings={openSettings}
              onOpenNote={showNote}
              incomingNote={incomingNote}
              focusOnMount={focusHeading}
            />
          ) : section === "notes" ? (
            <NotesSection
              key="notes"
              focusOnMount={focusHeading}
              open={openNote}
              onSearch={() => {
                setSearching(true);
              }}
              onAttachToChat={attachToChat}
            />
          ) : (
            <SettingsSection
              key="settings"
              info={boot.info}
              prefs={boot.prefs}
              onPreferencesSaved={setPrefs}
              onChainChecked={setChain}
              ollama={ollama}
              cloud={cloud}
              focusOnMount={focusHeading}
            />
          )}
        </main>
        {searching && boot.state === "ready" && (
          <SearchPalette
            onClose={() => {
              setSearching(false);
            }}
            onOpen={(note) => {
              showNote(note.id);
            }}
          />
        )}
        <StatusBar info={boot.state === "ready" ? boot.info : undefined} ollama={ollama.status} cloud={cloud.status} />
      </div>
    </ApprovalProvider>
  );
}
