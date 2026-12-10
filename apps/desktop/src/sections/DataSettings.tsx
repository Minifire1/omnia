import { useState } from "react";

import { api, toUiError, type DataExport, type Diagnostics } from "../api/client";
import { count, fileSize } from "../chat/format";
import { useApproval } from "../permissions/ApprovalProvider";

type Outcome = { tone: "ok"; text: string } | { tone: "error"; text: string } | null;

function savedText(what: string, saved: DataExport) {
  return `${what} saved: ${String(saved.files)} files, ${fileSize(saved.bytes)}, in ${saved.path}`;
}

/** Settings › Your data: one ZIP with everything, except provider keys. */
export function DataExportSettings() {
  const withApproval = useApproval();
  const [busy, setBusy] = useState(false);
  const [outcome, setOutcome] = useState<Outcome>(null);

  async function exportAll() {
    setBusy(true);
    setOutcome(null);
    try {
      const saved = await withApproval(() => api.exportAllData());
      if (saved) setOutcome({ tone: "ok", text: savedText("Export", saved) });
    } catch (e) {
      setOutcome({ tone: "error", text: toUiError(e).message });
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="group">
      <h2 className="group-title">Your data</h2>
      <p>
        Save everything OMNIA keeps as one ZIP file: the database itself, every note as a Markdown file, every
        conversation as a transcript, and the audit log. Provider keys are never included.
      </p>
      <div className="inline-form">
        <button type="button" className="button" disabled={busy} onClick={() => void exportAll()}>
          {busy ? "Exporting…" : "Export everything"}
        </button>
      </div>
      <Outcome outcome={outcome} />
    </div>
  );
}

/** Settings › Diagnostics: health checks and a report to attach to a bug report. */
export function DiagnosticsSettings() {
  const withApproval = useApproval();
  const [result, setResult] = useState<Diagnostics | null>(null);
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [outcome, setOutcome] = useState<Outcome>(null);

  async function check() {
    setChecking(true);
    setOutcome(null);
    try {
      setResult(await api.diagnostics());
    } catch (e) {
      setOutcome({ tone: "error", text: toUiError(e).message });
    } finally {
      setChecking(false);
    }
  }

  async function save() {
    setSaving(true);
    setOutcome(null);
    try {
      const saved = await withApproval(() => api.saveDiagnostics());
      if (saved) setOutcome({ tone: "ok", text: savedText("Report", saved) });
    } catch (e) {
      setOutcome({ tone: "error", text: toUiError(e).message });
    } finally {
      setSaving(false);
    }
  }

  const c = result?.counts;
  return (
    <div className="group">
      <h2 className="group-title">Diagnostics</h2>
      <p>
        Checks the database, the search index and the audit log, and lists what is stored. The report holds versions,
        counts and states only, never message or note text, titles or keys.
      </p>
      <div className="inline-form">
        <button type="button" className="button" disabled={checking} onClick={() => void check()}>
          {checking ? "Checking…" : result ? "Run checks again" : "Run checks"}
        </button>
        <button type="button" className="button button-quiet" disabled={saving} onClick={() => void save()}>
          {saving ? "Saving…" : "Save report with logs"}
        </button>
      </div>
      <Outcome outcome={outcome} />
      {result && c && (
        <div className="diagnostics" aria-live="polite">
          <dl className="facts">
            <dt>Database</dt>
            <dd data-state={result.databaseOk ? "ok" : "problem"}>
              {result.databaseOk
                ? `No problems found · ${fileSize(result.databaseBytes)}`
                : `Problems found: ${result.databaseProblems.join("; ")}`}
            </dd>
            <dt>Search index</dt>
            <dd data-state={result.searchIndex.inStep ? "ok" : "problem"}>
              {result.searchIndex.inStep
                ? `In step · ${count(result.searchIndex.indexed)} notes · ${fileSize(result.indexBytes)}`
                : `Out of step: ${count(result.searchIndex.indexed)} of ${count(result.searchIndex.notes)} notes indexed. Rebuild it under Notes above.`}
            </dd>
            <dt>Audit log</dt>
            <dd data-state={result.auditChain.intact ? "ok" : "problem"}>
              {result.auditChain.intact
                ? `Intact · ${count(result.auditChain.rows)} entries`
                : (result.auditChain.problem ?? "The chain is broken.")}
            </dd>
            <dt>Ollama</dt>
            <dd>
              {result.ollama.state === "ready"
                ? `Running · version ${result.ollama.version ?? "?"} · ${String(result.ollama.models.length)} models`
                : (result.ollama.message ?? "Not available")}
            </dd>
            <dt>Stored</dt>
            <dd>
              {count(c.conversations)} conversations ({count(c.messages)} messages) · {count(c.notes)} notes,{" "}
              {count(c.trashedNotes)} in the trash, {count(c.noteVersions)} versions · {count(c.folders)} folders
            </dd>
            <dt>Logs</dt>
            <dd>
              {String(result.logFiles)} files · {fileSize(result.logsBytes)}
            </dd>
            <dt>Platform</dt>
            <dd className="mono">{result.platform}</dd>
          </dl>
          <details className="diagnostics-report">
            <summary className="label">Report text</summary>
            <pre className="mono" tabIndex={0}>
              {result.report}
            </pre>
          </details>
        </div>
      )}
    </div>
  );
}

function Outcome({ outcome }: { outcome: Outcome }) {
  if (!outcome) return null;
  return outcome.tone === "ok" ? (
    <p className="hint mono export-result" role="status">
      {outcome.text}
    </p>
  ) : (
    <p className="notice-error" role="alert">
      {outcome.text}
    </p>
  );
}
