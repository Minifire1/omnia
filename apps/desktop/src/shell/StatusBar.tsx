import type { AppInfo, OllamaStatus } from "../api/client";

interface Props {
  info: AppInfo | undefined;
  ollama: OllamaStatus | null;
}

export function StatusBar({ info, ollama }: Props) {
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
          <span>local only</span>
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
