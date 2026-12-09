import { useCallback, useEffect, useState } from "react";

import { api, toUiError, type AppInfo, type AuditChain, type Preferences, type UiError } from "./api/client";
import { ChatSection } from "./chat/ChatSection";
import { ApprovalProvider } from "./permissions/ApprovalProvider";
import { NotesSection } from "./sections/Placeholders";
import { SettingsSection } from "./sections/SettingsSection";
import { SECTIONS, type SectionId } from "./shell/sections";
import { Sidebar } from "./shell/Sidebar";
import { StartupError } from "./shell/StartupError";
import { StatusBar } from "./shell/StatusBar";
import { useCloudStatus } from "./shell/cloud";
import { useOllamaStatus } from "./shell/ollama";
import { useAppliedTheme } from "./shell/theme";

type Boot =
  | { state: "loading" }
  | { state: "ready"; info: AppInfo; prefs: Preferences }
  | { state: "failed"; error: UiError };

export function App() {
  const [boot, setBoot] = useState<Boot>({ state: "loading" });
  const [section, setSection] = useState<SectionId>("chat");
  // True only when the section was opened from the keyboard shortcut.
  const [focusHeading, setFocusHeading] = useState(false);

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

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
      const target = SECTIONS.find((s) => s.key === event.key);
      if (target) {
        event.preventDefault();
        select(target.id, true);
      }
    }
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
    };
  }, [select]);

  if (boot.state === "failed") return <StartupError error={boot.error} />;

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
              onOpenSettings={() => {
                select("settings", false);
              }}
              focusOnMount={focusHeading}
            />
          ) : section === "notes" ? (
            <NotesSection key="notes" focusOnMount={focusHeading} />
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
        <StatusBar info={boot.state === "ready" ? boot.info : undefined} ollama={ollama.status} cloud={cloud.status} />
      </div>
    </ApprovalProvider>
  );
}
