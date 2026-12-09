import { useCallback, useEffect, useRef, useState } from "react";

import {
  AUDIT_CHANGED,
  api,
  toUiError,
  type AuditChain,
  type AuditEntry,
  type AuditExport,
  type UiError,
} from "../api/client";
import { useApproval } from "./ApprovalProvider";
import { actionTitle, localTime, subjectLabel } from "./describe";

interface Props {
  /** The chain check from startup; replaced when the user checks again. */
  chain: AuditChain;
  onChainChecked: (chain: AuditChain) => void;
}

/**
 * The audit log viewer: every question, allow and deny, newest first, with filters,
 * the chain check and CSV export. It reloads whenever a command that can
 * record a decision finishes, and when the window regains focus.
 */
export function AuditLog({ chain, onChainChecked }: Props) {
  const withApproval = useApproval();
  const [action, setAction] = useState("");
  const [decision, setDecision] = useState("");
  const [entries, setEntries] = useState<AuditEntry[] | null>(null);
  const [actions, setActions] = useState<string[]>([]);
  const [more, setMore] = useState(false);
  const [error, setError] = useState<UiError | null>(null);
  const [checking, setChecking] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [exported, setExported] = useState<AuditExport | null>(null);
  const latest = useRef(0);

  const load = useCallback(() => {
    const request = ++latest.current;
    api
      .auditLog({
        action: action || null,
        decision: decision || null,
        beforeSeq: null,
      })
      .then((page) => {
        if (request !== latest.current) return;
        setEntries(page.entries);
        setActions(page.actions);
        setMore(page.more);
        setError(null);
      })
      .catch((e: unknown) => {
        if (request === latest.current) setError(toUiError(e));
      });
  }, [action, decision]);

  useEffect(() => {
    load();
    window.addEventListener(AUDIT_CHANGED, load);
    window.addEventListener("focus", load);
    return () => {
      window.removeEventListener(AUDIT_CHANGED, load);
      window.removeEventListener("focus", load);
    };
  }, [load]);

  async function loadOlder() {
    const oldest = entries?.at(-1);
    if (!oldest) return;
    try {
      const page = await api.auditLog({
        action: action || null,
        decision: decision || null,
        beforeSeq: oldest.seq,
      });
      setEntries((current) => [...(current ?? []), ...page.entries]);
      setMore(page.more);
    } catch (e) {
      setError(toUiError(e));
    }
  }

  async function check() {
    setChecking(true);
    try {
      onChainChecked(await api.verifyAuditLog());
      setError(null);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setChecking(false);
    }
  }

  async function exportCsv() {
    setExporting(true);
    setExported(null);
    try {
      const result = await withApproval(() => api.exportAuditLog());
      setExported(result);
      setError(null);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setExporting(false);
    }
  }

  return (
    <div className="group audit">
      <h2 className="group-title">Audit log</h2>
      <p className="hint">
        Every permission decision, newest first. Entries hold names and ids only, never message text. Each entry carries
        a hash of the one before it, so changes made outside OMNIA are detected.
      </p>

      <div className="audit-chain mono" data-intact={chain.intact} role={chain.intact ? undefined : "alert"}>
        {chain.intact ? (
          <span>
            Chain intact · {chain.rows} {chain.rows === 1 ? "entry" : "entries"} checked {localTime(chain.checkedAt)}
          </span>
        ) : (
          <span>Chain broken: {chain.problem}</span>
        )}
        <button type="button" className="button button-quiet" onClick={() => void check()} disabled={checking}>
          {checking ? "Checking…" : "Check again"}
        </button>
      </div>

      <div className="inline-form audit-tools">
        <label className="inline-field">
          <span>Action</span>
          <select
            className="field mono"
            value={action}
            onChange={(e) => {
              setAction(e.target.value);
            }}
          >
            <option value="">all actions</option>
            {actions.map((a) => (
              <option key={a} value={a}>
                {a}
              </option>
            ))}
          </select>
        </label>
        <label className="inline-field">
          <span>Decision</span>
          <select
            className="field mono"
            value={decision}
            onChange={(e) => {
              setDecision(e.target.value);
            }}
          >
            <option value="">every decision</option>
            <option value="allow">allow</option>
            <option value="deny">deny</option>
            <option value="ask">ask</option>
          </select>
        </label>
        <button type="button" className="button" onClick={() => void exportCsv()} disabled={exporting}>
          {exporting ? "Exporting…" : "Export CSV…"}
        </button>
      </div>

      {exported && (
        <p className="audit-exported" role="status">
          Saved {exported.rows} {exported.rows === 1 ? "entry" : "entries"} to{" "}
          <span className="mono">{exported.path}</span>
        </p>
      )}
      {error && (
        <p className="notice-error" role="alert">
          {error.message}
        </p>
      )}

      {entries === null ? (
        <p className="hint">Loading…</p>
      ) : entries.length === 0 ? (
        <p className="permissions-empty">
          {action || decision ? "No entries match these filters." : "Nothing recorded yet."}
        </p>
      ) : (
        <div className="data-table-scroll">
          <table className="data-table audit-table">
            <caption className="label">Audit entries</caption>
            <thead>
              <tr>
                <th scope="col">#</th>
                <th scope="col">Time</th>
                <th scope="col">Who</th>
                <th scope="col">Action</th>
                <th scope="col">Resource</th>
                <th scope="col">Decision</th>
                <th scope="col">Reason</th>
              </tr>
            </thead>
            <tbody>
              {entries.map((entry) => (
                <tr
                  key={entry.seq}
                  data-decision={entry.decision}
                  data-broken={chain.problemSeq !== null && entry.seq >= chain.problemSeq ? true : undefined}
                >
                  <td className="mono">{entry.seq}</td>
                  <td className="mono">{localTime(entry.at)}</td>
                  <td>{subjectLabel(entry.subject)}</td>
                  <td className="mono" title={actionTitle(entry.action)}>
                    {entry.action}
                  </td>
                  <td className="mono audit-resource">{entry.resource}</td>
                  <td className="mono audit-decision">{entry.decision}</td>
                  <td className="audit-reason" title={entry.reason}>
                    {shortenIds(entry.reason)}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {more && (
        <button type="button" className="button button-quiet audit-older" onClick={() => void loadOlder()}>
          Load older entries
        </button>
      )}
    </div>
  );
}

/** Grant ids are UUIDs; the first eight characters are enough to tell them apart on screen. */
function shortenIds(text: string): string {
  return text.replace(/\b([0-9a-f]{8})-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, "$1…");
}
