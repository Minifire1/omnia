import type { OllamaCheck } from "../shell/ollama";

/** Explains why chat cannot run yet, and what to do about it. */
export function OllamaNotice({ check }: { check: OllamaCheck }) {
  const { status, checking, refresh } = check;
  if (!status) return null;

  const noModels = status.state === "ready" && status.models.length === 0;
  return (
    <div className="ollama-notice" role="status">
      <p className="ollama-notice-title">
        {noModels
          ? "Ollama is running, but no models are installed"
          : status.state === "unreachable"
            ? "Ollama is not running"
            : "Ollama is not answering as expected"}
      </p>
      {noModels ? (
        <p>
          Install one from a terminal, for example <span className="mono">ollama pull qwen3:8b</span>, then check
          again.
        </p>
      ) : status.state === "unreachable" ? (
        <p>
          Nothing answered at the address below. Start Ollama from the Start menu (it then runs in the tray) and
          check again, or change the address in Settings.
        </p>
      ) : (
        <p>{status.message}</p>
      )}
      <div className="ollama-notice-bar">
        <span className="mono hint">{status.address}</span>
        <button type="button" className="button" onClick={refresh} disabled={checking}>
          {checking ? "Checking…" : "Check again"}
        </button>
      </div>
    </div>
  );
}
