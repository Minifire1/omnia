import { useLayoutEffect, useRef, useState } from "react";

import { api, toUiError, type AppInfo, type Preferences, type ThemePreference } from "../api/client";
import type { OllamaCheck } from "./ollama";

interface Props {
  info: AppInfo;
  prefs: Preferences;
  ollama: OllamaCheck;
  onPreferencesSaved: (prefs: Preferences) => void;
  /** The welcome screen was closed; `then` says where to go. */
  onDone: (prefs: Preferences, then: "chat" | "settings") => void;
}

const THEMES: { value: ThemePreference; label: string }[] = [
  { value: "system", label: "System" },
  { value: "light", label: "Light" },
  { value: "dark", label: "Dark" },
];

/** The model suggested when none is installed: small enough for most GPUs. */
const SUGGESTED_MODEL = "qwen3:8b";

/**
 * Shown once, on the first start: what OMNIA promises, whether Ollama is
 * ready, and a theme. Nothing here is required; closing it records that it
 * was seen, so it does not come back.
 */
export function Welcome({ info, prefs, ollama, onPreferencesSaved, onDone }: Props) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [closing, setClosing] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // Layout effect: the heading has focus as soon as it is on screen, so a
  // screen reader announces it first (and tests that find it see the focus).
  useLayoutEffect(() => {
    heading.current?.focus();
  }, []);

  async function finish(then: "chat" | "settings") {
    setClosing(true);
    setError(null);
    try {
      onDone(await api.finishWelcome(), then);
    } catch (e) {
      setError(toUiError(e).message);
      setClosing(false);
    }
  }

  async function chooseTheme(theme: ThemePreference) {
    setError(null);
    try {
      onPreferencesSaved(await api.setTheme(theme));
    } catch (e) {
      setError(toUiError(e).message);
    }
  }

  return (
    <main className="welcome" aria-labelledby="welcome-heading">
      <div className="welcome-page">
        <p className="label">OMNIA {info.appVersion}</p>
        <h1 id="welcome-heading" className="section-heading" tabIndex={-1} ref={heading}>
          Welcome to OMNIA
        </h1>
        <p className="welcome-lead">
          A workspace for talking with AI models and keeping notes, built to run on this PC.
        </p>

        <ol className="welcome-promises">
          <li>
            <strong>Local first.</strong> Replies come from models running on this PC through Ollama. Conversations
            and notes are kept in one folder on this PC: <span className="mono">{info.dataDir}</span>
          </li>
          <li>
            <strong>Nothing leaves without your approval.</strong> Claude, at Anthropic, is optional. Before every
            cloud request OMNIA shows exactly what would be sent and what it may cost, and sends nothing until you
            allow it.
          </li>
          <li>
            <strong>Everything is on the record.</strong> OMNIA&apos;s core checks every sensitive action and writes
            it to an audit log you can read in Settings.
          </li>
        </ol>

        <section className="group" aria-labelledby="welcome-models">
          <h2 id="welcome-models" className="group-title">
            Local models
          </h2>
          <OllamaStep ollama={ollama} />
        </section>

        <section className="group" aria-labelledby="welcome-theme">
          <h2 id="welcome-theme" className="group-title">
            Appearance
          </h2>
          <fieldset className="segmented">
            <legend>Theme</legend>
            {THEMES.map((option) => (
              <label key={option.value} className="segment">
                <input
                  type="radio"
                  name="welcome-theme"
                  value={option.value}
                  checked={prefs.theme === option.value}
                  onChange={() => void chooseTheme(option.value)}
                />
                <span>{option.label}</span>
              </label>
            ))}
          </fieldset>
          <p className="hint">System follows the light or dark mode set in Windows. You can change it later in Settings.</p>
        </section>

        <section className="group" aria-labelledby="welcome-cloud">
          <h2 id="welcome-cloud" className="group-title">
            Claude (optional)
          </h2>
          <p>
            To use Claude as well, add an Anthropic API key and a monthly spending cap in Settings, now or later.
            Without them nothing is ever sent outside this PC.
          </p>
        </section>

        {error && (
          <p className="notice-error" role="alert">
            {error}
          </p>
        )}
        <div className="welcome-actions">
          <button
            type="button"
            className="button button-primary"
            disabled={closing}
            onClick={() => void finish("chat")}
          >
            Start using OMNIA
          </button>
          <button
            type="button"
            className="button button-quiet"
            disabled={closing}
            onClick={() => void finish("settings")}
          >
            Open Settings
          </button>
        </div>
      </div>
    </main>
  );
}

function OllamaStep({ ollama }: { ollama: OllamaCheck }) {
  const { status, checking, refresh } = ollama;
  let message: React.ReactNode;
  let ready = false;
  if (status === null) {
    message = <p>Looking for Ollama on this PC…</p>;
  } else if (status.state !== "ready") {
    message = (
      <>
        <p>
          Ollama is not running at <span className="mono">{status.address}</span>. Install it from ollama.com (it
          runs in the Windows tray), start it, then install a model in a terminal:
        </p>
        <p className="mono welcome-command">ollama pull {SUGGESTED_MODEL}</p>
      </>
    );
  } else if (status.models.length === 0) {
    message = (
      <>
        <p>Ollama {status.version} is running, but no model is installed yet. Install one in a terminal:</p>
        <p className="mono welcome-command">ollama pull {SUGGESTED_MODEL}</p>
      </>
    );
  } else {
    ready = true;
    const count = status.models.length;
    message = (
      <p>
        Ollama {status.version} is running with {count} {count === 1 ? "model" : "models"} (
        {status.models
          .slice(0, 3)
          .map((m) => m.name)
          .join(", ")}
        {count > 3 ? ", …" : ""}). You are ready to chat.
      </p>
    );
  }
  return (
    <div className="welcome-step" data-ready={ready} aria-live="polite">
      {message}
      {!ready && status !== null && (
        <button type="button" className="button" onClick={refresh} disabled={checking}>
          {checking ? "Checking…" : "Check again"}
        </button>
      )}
    </div>
  );
}
