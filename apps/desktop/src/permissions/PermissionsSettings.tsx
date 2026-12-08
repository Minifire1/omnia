import { useCallback, useEffect, useState } from "react";

import { api, toUiError, type Grant, type UiError } from "../api/client";
import { grantTarget, localTime, subjectLabel } from "./describe";

const SCOPE_LABEL = {
  once: "Once",
  conversation: "This conversation",
  always: "Always",
} as const;

/** Standing permissions, each revocable. A revoke applies to the next action. */
export function PermissionsSettings() {
  const [grants, setGrants] = useState<Grant[] | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [revoking, setRevoking] = useState<string | null>(null);

  const load = useCallback(() => {
    api
      .grants()
      .then((list) => {
        setGrants(list);
        setError(null);
      })
      .catch((e: unknown) => {
        setError(toUiError(e));
      });
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  async function revoke(grant: Grant) {
    setRevoking(grant.id);
    try {
      await api.revokeGrant(grant.id);
      setError(null);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      setRevoking(null);
      load();
    }
  }

  return (
    <div className="group">
      <h2 className="group-title">Permissions</h2>
      <p className="hint">
        Sensitive actions ask first. When you choose “Always allow”, the permission is listed here until you revoke it.
        Critical actions always ask.
      </p>
      {error && (
        <p className="notice-error" role="alert">
          {error.message}
        </p>
      )}
      {grants === null ? (
        <p className="hint">Loading…</p>
      ) : grants.length === 0 ? (
        <p className="permissions-empty">No standing permissions. Every sensitive action will ask first.</p>
      ) : (
        <table className="data-table">
          <caption className="label">Standing permissions</caption>
          <thead>
            <tr>
              <th scope="col">Permission</th>
              <th scope="col">Applies to</th>
              <th scope="col">For</th>
              <th scope="col">Scope</th>
              <th scope="col">Granted</th>
              <th scope="col">
                <span className="visually-hidden">Revoke</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {grants.map((grant) => (
              <tr key={grant.id}>
                <td>{grant.label}</td>
                <td className="mono">{grantTarget(grant)}</td>
                <td>{subjectLabel(grant.subject)}</td>
                <td>{SCOPE_LABEL[grant.scope]}</td>
                <td className="mono">{localTime(grant.createdAt)}</td>
                <td>
                  <button
                    type="button"
                    className="button button-quiet"
                    aria-label={`Revoke: ${grant.label}`}
                    disabled={revoking !== null}
                    onClick={() => void revoke(grant)}
                  >
                    {revoking === grant.id ? "Revoking…" : "Revoke"}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
