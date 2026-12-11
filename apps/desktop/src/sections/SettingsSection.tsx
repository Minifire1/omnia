import { useState } from "react";

import {
  api,
  toUiError,
  type AppInfo,
  type AuditChain,
  type Preferences,
  type ReplyLength,
  type ThemePreference,
  type UiError,
} from "../api/client";
import { fileSize } from "../chat/format";
import { NotesSettings } from "../notes/NotesSettings";
import { AuditLog } from "../permissions/AuditLog";
import { PermissionsSettings } from "../permissions/PermissionsSettings";
import type { CloudCheck } from "../shell/cloud";
import type { OllamaCheck } from "../shell/ollama";
import { CloudSettings } from "./CloudSettings";
import { DataExportSettings, DiagnosticsSettings } from "./DataSettings";
import { SectionFrame } from "./SectionFrame";

const THEMES: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

const LENGTHS: { value: ReplyLength; label: string; hint: string }[] = [
  {
    value: "short",
    label: "Short",
    hint: "Models are asked to answer in a few sentences. A reply stops at about 4,000 tokens on this PC and 8,000 with Claude, and can be continued.",
  },
  {
    value: "normal",
    label: "Normal",
    hint: "Models decide how much to write. A Claude reply stops at 16,000 tokens and can be continued.",
  },
  {
    value: "long",
    label: "Long",
    hint: "Models are asked for full, detailed answers. A Claude reply may run to 32,000 tokens, which raises the most it can cost.",
  },
];

interface Props {
  info: AppInfo;
  prefs: Preferences;
  onPreferencesSaved: (prefs: Preferences) => void;
  onChainChecked: (chain: AuditChain) => void;
  ollama: OllamaCheck;
  cloud: CloudCheck;
  focusOnMount: boolean;
}

export function SettingsSection({
  info,
  prefs,
  onPreferencesSaved,
  onChainChecked,
  ollama,
  cloud,
  focusOnMount,
}: Props) {
  const theme = prefs.theme;
  const [error, setError] = useState<UiError | null>(null);
  // The choice being saved, shown as selected right away; cleared once the
  // core answers, so a failed save falls back to the stored theme.
  const [pending, setPending] = useState<ThemePreference | null>(null);
  const shown = pending ?? theme;

  async function choose(next: ThemePreference) {
    setPending(next);
    setError(null);
    try {
      onPreferencesSaved(await api.setTheme(next));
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

      <ReplyLengthSettings prefs={prefs} onPreferencesSaved={onPreferencesSaved} />

      <OllamaSettings prefs={prefs} onPreferencesSaved={onPreferencesSaved} ollama={ollama} />

      <CloudSettings cloud={cloud} />

      <NotesSettings />

      <PermissionsSettings />

      <AuditLog chain={info.auditChain} onChainChecked={onChainChecked} />

      <DataExportSettings />

      <DiagnosticsSettings />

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
        <p className="hint">
          Everything OMNIA stores is in the data folder, except the Anthropic API key, which is kept in Windows
          Credential Manager. OMNIA connects only to services on this PC and, when you allow a request, to
          api.anthropic.com.
        </p>
      </div>
    </SectionFrame>
  );
}

/** How long replies should be, for every model. */
function ReplyLengthSettings({ prefs, onPreferencesSaved }: Pick<Props, "prefs" | "onPreferencesSaved">) {
  const [error, setError] = useState<UiError | null>(null);
  const [pending, setPending] = useState<ReplyLength | null>(null);
  const shown = pending ?? prefs.replyLength;

  async function choose(next: ReplyLength) {
    setPending(next);
    setError(null);
    try {
      onPreferencesSaved(await api.setReplyLength(next));
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setPending(null);
    }
  }

  return (
    <div className="group">
      <h2 className="group-title">Chat</h2>
      <fieldset className="segmented" disabled={pending !== null}>
        <legend>Reply length</legend>
        {LENGTHS.map((option) => (
          <label key={option.value} className="segment">
            <input
              type="radio"
              name="reply-length"
              value={option.value}
              checked={shown === option.value}
              onChange={() => void choose(option.value)}
            />
            <span>{option.label}</span>
          </label>
        ))}
      </fieldset>
      <p className="hint">{LENGTHS.find((l) => l.value === shown)?.hint}</p>
      {error && (
        <p className="notice-error" role="alert">
          The reply length could not be saved: {error.message}
        </p>
      )}
    </div>
  );
}

function OllamaSettings({ prefs, onPreferencesSaved, ollama }: Pick<Props, "prefs" | "onPreferencesSaved" | "ollama">) {
  const [address, setAddress] = useState(prefs.ollamaUrl);
  const [error, setError] = useState<UiError | null>(null);
  const [saving, setSaving] = useState(false);
  const { status, checking, refresh } = ollama;
  const changed = address.trim() !== prefs.ollamaUrl;

  async function save() {
    setSaving(true);
    setError(null);
    try {
      const saved = await api.setOllamaUrl(address);
      onPreferencesSaved(saved);
      setAddress(saved.ollamaUrl);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="group">
      <h2 className="group-title">Local models</h2>
      <form
        className="inline-form"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <label className="inline-field">
          <span>Ollama address</span>
          <input
            className="field mono"
            value={address}
            spellCheck={false}
            onChange={(e) => {
              setAddress(e.target.value);
            }}
          />
        </label>
        <button type="submit" className="button" disabled={!changed || saving}>
          Save
        </button>
        <button type="button" className="button button-quiet" onClick={refresh} disabled={checking}>
          {checking ? "Checking…" : "Check again"}
        </button>
      </form>
      <p className="hint">Only addresses on this PC are accepted, such as 127.0.0.1:11434 or localhost:11434.</p>
      {error && (
        <p className="notice-error" role="alert">
          The address was not saved: {error.message}
        </p>
      )}
      {status && (
        <p className="mono ollama-state" data-state={status.state}>
          {status.state === "ready"
            ? `Ollama ${status.version ?? ""} at ${status.address}`
            : (status.message ?? "Ollama is not available.")}
        </p>
      )}
      {status?.state === "ready" &&
        (status.models.length === 0 ? (
          <p className="hint">No models installed. Install one with: ollama pull qwen3:8b</p>
        ) : (
          <table className="models">
            <caption className="label">Installed models</caption>
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Parameters</th>
                <th scope="col">Quantization</th>
                <th scope="col">Size</th>
              </tr>
            </thead>
            <tbody>
              {status.models.map((m) => (
                <tr key={m.name}>
                  <td className="mono">{m.name}</td>
                  <td>{m.parameterSize ?? "–"}</td>
                  <td>{m.quantization ?? "–"}</td>
                  <td>{fileSize(m.sizeBytes)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ))}
    </div>
  );
}
