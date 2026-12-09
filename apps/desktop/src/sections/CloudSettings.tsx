import { useCallback, useEffect, useState } from "react";

import { AUDIT_CHANGED, api, toUiError, type CloudUsage, type KeyCheck, type UiError } from "../api/client";
import { count, usd } from "../chat/format";
import { useApproval } from "../permissions/ApprovalProvider";
import { localTime } from "../permissions/describe";
import type { CloudCheck } from "../shell/cloud";

interface Props {
  cloud: CloudCheck;
}

/**
 * The Anthropic key, the monthly cap and what cloud requests have cost.
 * The key field is write-only: OMNIA never shows a saved key again.
 */
export function CloudSettings({ cloud }: Props) {
  const withApproval = useApproval();
  const { status, update } = cloud;
  const [key, setKey] = useState("");
  const [cap, setCap] = useState<string | null>(null);
  const [usage, setUsage] = useState<CloudUsage | null>(null);
  const [check, setCheck] = useState<KeyCheck | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<UiError | null>(null);

  const loadUsage = useCallback(() => {
    api
      .cloudUsage()
      .then(setUsage)
      .catch((e: unknown) => {
        setError(toUiError(e));
      });
  }, []);

  useEffect(() => {
    loadUsage();
    // Replies and cap changes add audit rows; refresh the numbers with them.
    window.addEventListener(AUDIT_CHANGED, loadUsage);
    return () => {
      window.removeEventListener(AUDIT_CHANGED, loadUsage);
    };
  }, [loadUsage]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setBusy(false);
    }
  }

  const budget = usage?.budget ?? status?.budget ?? null;
  const capText = cap ?? (budget ? (budget.capCents / 100).toFixed(2) : "");
  const capCents = Math.round(Number(capText) * 100);
  const capValid = capText.trim() !== "" && Number.isFinite(capCents) && capCents >= 0;
  const capChanged = budget !== null && capValid && capCents !== budget.capCents;

  return (
    <div className="group">
      <h2 className="group-title">Cloud models</h2>
      <p className="hint">
        Optional. With an Anthropic API key, a conversation can use Claude. Every message to Claude shows exactly what
        would be sent and what it may cost, and nothing leaves this PC until you allow it. Local models keep working
        without any of this.
      </p>

      {status && (
        <p className="mono cloud-state" data-available={status.available}>
          {status.keySaved ? "Key saved in Windows Credential Manager" : "No key saved"}
          {status.keySaved &&
            (status.online === false ? " · Anthropic not reachable" : status.online ? " · Anthropic reachable" : "")}
          {status.available ? " · ready" : ""}
        </p>
      )}

      <form
        className="inline-form"
        onSubmit={(e) => {
          e.preventDefault();
          void run(async () => {
            update(await api.saveAnthropicKey(key));
            setKey("");
            setCheck(null);
          });
        }}
      >
        <label className="inline-field">
          <span>{status?.keySaved ? "Replace key" : "Anthropic API key"}</span>
          <input
            className="field mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            placeholder="sk-ant-…"
            value={key}
            onChange={(e) => {
              setKey(e.target.value);
            }}
          />
        </label>
        <button type="submit" className="button" disabled={busy || key.trim() === ""}>
          Save key
        </button>
        {status?.keySaved && (
          <>
            <button
              type="button"
              className="button button-quiet"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  setCheck(await api.checkAnthropicKey());
                  cloud.refresh();
                })
              }
            >
              Test key
            </button>
            <button
              type="button"
              className="button button-quiet"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  update(await api.removeAnthropicKey());
                  setCheck(null);
                })
              }
            >
              Remove key
            </button>
          </>
        )}
      </form>
      <p className="hint">
        Create a key in the Anthropic Console. Testing it sends the key to Anthropic and nothing else.
      </p>
      {check && (
        <p className={check.ok ? "mono cloud-check" : "notice-error"} role="status">
          {check.message}
        </p>
      )}

      <form
        className="inline-form"
        onSubmit={(e) => {
          e.preventDefault();
          void run(async () => {
            // Raising the cap asks every time; lowering it does not.
            const saved = await withApproval(() => api.setSpendCap(capCents));
            if (saved) update(saved);
            setCap(null);
            loadUsage();
          });
        }}
      >
        <label className="inline-field">
          <span>Monthly cap (US$)</span>
          <input
            className="field mono"
            inputMode="decimal"
            value={capText}
            onChange={(e) => {
              setCap(e.target.value);
            }}
          />
        </label>
        <button type="submit" className="button" disabled={busy || !capChanged}>
          Save cap
        </button>
      </form>
      {budget && (
        <p className="mono cloud-budget">
          {usd(budget.spentNanoUsd)} spent of {usd(budget.capCents * 1e7)} this month · {usd(budget.leftNanoUsd)} left
          {budget.reservedNanoUsd > 0 ? ` (${usd(budget.reservedNanoUsd)} held for replies in progress)` : ""} · resets{" "}
          {new Date(budget.resetsAt).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })}
        </p>
      )}
      <p className="hint">
        A request whose highest possible cost does not fit in what is left is not sent. With no cap set, nothing can be
        sent to the cloud. Raising the cap always asks first.
      </p>
      {error && (
        <p className="notice-error" role="alert">
          {error.message}
        </p>
      )}

      {status && (
        <table className="models">
          <caption className="label">Models and prices, as of {status.pricesAsOf}</caption>
          <thead>
            <tr>
              <th scope="col">Model</th>
              <th scope="col">Input per million tokens</th>
              <th scope="col">Output per million tokens</th>
            </tr>
          </thead>
          <tbody>
            {status.models.map((m) => (
              <tr key={m.id}>
                <td>
                  {m.label} <span className="mono hint-inline">{m.id}</span>
                </td>
                <td className="mono">${m.inputUsdPerMtok.toFixed(2)}</td>
                <td className="mono">${m.outputUsdPerMtok.toFixed(2)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}

      {usage && usage.recent.length > 0 && (
        <table className="models usage">
          <caption className="label">
            Recent cloud requests · {usage.requestsThisMonth} this month
          </caption>
          <thead>
            <tr>
              <th scope="col">When</th>
              <th scope="col">Model</th>
              <th scope="col">Tokens in / out</th>
              <th scope="col">Cost</th>
            </tr>
          </thead>
          <tbody>
            {usage.recent.map((u) => (
              <tr key={u.id}>
                <td>{localTime(u.at)}</td>
                <td className="mono">{u.model}</td>
                <td className="mono">
                  {count(u.inputTokens)} / {count(u.outputTokens)}
                </td>
                <td className="mono">
                  {usd(u.costNanoUsd)}
                  {u.estimated ? " (estimate)" : ""}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
