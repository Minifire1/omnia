import type { AppInfo, CloudStatus, OllamaStatus } from "../api/client";
import { usd } from "../chat/format";

interface Props {
  info: AppInfo | undefined;
  ollama: OllamaStatus | null;
  cloud: CloudStatus | null;
}

export function StatusBar({ info, ollama, cloud }: Props) {
  return (
    <footer className="statusbar mono" aria-label="Status">
      {info ? (
        <>
          <span>OMNIA {info.appVersion}</span>
          <span className="statusbar-sep" aria-hidden="true" />
          <span>schema {info.schemaVersion}</span>
          <span className="statusbar-sep" aria-hidden="true" />
          <span data-state={ollama?.state ?? "checking"} className="statusbar-ollama">
            {ollamaLabel(ollama)}
          </span>
          <span className="statusbar-sep" aria-hidden="true" />
          <span className="statusbar-audit" data-intact={info.auditChain.intact}>
            {info.auditChain.intact ? "audit ok" : "audit chain broken"}
          </span>
          <span className="statusbar-sep" aria-hidden="true" />
          <span className="statusbar-cloud" data-available={cloud?.available ?? false}>
            {cloudLabel(cloud)}
          </span>
        </>
      ) : (
        <span>Opening workspace…</span>
      )}
    </footer>
  );
}

function ollamaLabel(status: OllamaStatus | null): string {
  if (!status) return "ollama: checking";
  switch (status.state) {
    case "ready":
      return `ollama ${status.version ?? ""} · ${status.models.length} ${status.models.length === 1 ? "model" : "models"}`;
    case "unreachable":
      return "ollama: not running";
    case "error":
      return "ollama: not answering";
  }
}

/** Cloud models are off unless a key is saved; then the month's spending. */
function cloudLabel(status: CloudStatus | null): string {
  if (!status?.keySaved) return "local only";
  const spent = `${usd(status.budget.spentNanoUsd)} of ${usd(status.budget.capCents * 1e7)}`;
  if (status.online === false) return `cloud offline · ${spent}`;
  return `cloud ${status.available ? "ready" : "paused"} · ${spent}`;
}
