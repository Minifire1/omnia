import { useState } from "react";

import { api, toUiError, type AppInfo, type ThemePreference, type UiError } from "../api/client";
import { SectionFrame } from "./SectionFrame";

const THEMES: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

interface Props {
  info: AppInfo;
  theme: ThemePreference;
  onThemeSaved: (theme: ThemePreference) => void;
  focusOnMount: boolean;
}

export function SettingsSection({ info, theme, onThemeSaved, focusOnMount }: Props) {
  const [error, setError] = useState<UiError | null>(null);
  // The choice being saved, shown as selected right away; cleared once the
  // core answers, so a failed save falls back to the stored theme.
  const [pending, setPending] = useState<ThemePreference | null>(null);
  const shown = pending ?? theme;

  async function choose(next: ThemePreference) {
    setPending(next);
    setError(null);
    try {
      const saved = await api.setTheme(next);
      onThemeSaved(saved.theme);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setPending(null);
    }
  }

  return (
    <SectionFrame label="Settings" title="Settings" focusOnMount={focusOnMount}>
      <div className="group">
        <h2 className="group-title">Appearance</h2>
        <fieldset className="segmented" disabled={pending !== null}>
          <legend>Theme</legend>
          {THEMES.map((option) => (
            <label key={option.value} className="segment">
              <input
                type="radio"
                name="theme"
                value={option.value}
                checked={shown === option.value}
                onChange={() => void choose(option.value)}
              />
              <span>{option.label}</span>
            </label>
          ))}
        </fieldset>
        <p className="hint">System follows the light or dark mode set in Windows.</p>
        {error && (
          <p className="notice-error" role="alert">
            The theme could not be saved: {error.message}
          </p>
        )}
      </div>

      <div className="group">
        <h2 className="group-title">About this installation</h2>
        <dl className="facts">
          <dt>Version</dt>
          <dd>{info.appVersion}</dd>
          <dt>Database schema</dt>
          <dd>v{info.schemaVersion}</dd>
          <dt>Command API</dt>
          <dd>v{info.apiVersion}</dd>
          <dt>Data folder</dt>
          <dd>{info.dataDir}</dd>
          <dt>Logs</dt>
          <dd>{info.logsDir}</dd>
        </dl>
        <p className="hint">Everything OMNIA stores is in the data folder. Nothing in this build leaves your PC.</p>
      </div>
    </SectionFrame>
  );
}
