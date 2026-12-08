import { useCallback, useEffect, useState } from "react";

import { api, toUiError, type AppInfo, type ThemePreference, type UiError } from "./api/client";
import { ChatSection, NotesSection } from "./sections/Placeholders";
import { SettingsSection } from "./sections/SettingsSection";
import { SECTIONS, type SectionId } from "./shell/sections";
import { Sidebar } from "./shell/Sidebar";
import { StartupError } from "./shell/StartupError";
import { StatusBar } from "./shell/StatusBar";
import { useAppliedTheme } from "./shell/theme";

type Boot =
  | { state: "loading" }
  | { state: "ready"; info: AppInfo; theme: ThemePreference }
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
        if (!cancelled) setBoot({ state: "ready", info, theme: prefs.theme });
      })
      .catch((e: unknown) => {
        if (!cancelled) setBoot({ state: "failed", error: toUiError(e) });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useAppliedTheme(boot.state === "ready" ? boot.theme : undefined);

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
          <ChatSection key="chat" focusOnMount={focusHeading} />
        ) : section === "notes" ? (
          <NotesSection key="notes" focusOnMount={focusHeading} />
        ) : (
          <SettingsSection
            key="settings"
            info={boot.info}
            theme={boot.theme}
            onThemeSaved={(theme) => {
              setBoot({ ...boot, theme });
            }}
            focusOnMount={focusHeading}
          />
        )}
      </main>
      <StatusBar info={boot.state === "ready" ? boot.info : undefined} />
    </div>
  );
}
