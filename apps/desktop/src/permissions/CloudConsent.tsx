import { useId } from "react";

import type { CloudConsent } from "../api/client";
import { count, usd } from "../chat/format";

interface Props {
  consent: CloudConsent;
  /** Ids of the messages the user has unticked. */
  excluded: ReadonlySet<string>;
  onToggle: (messageId: string) => void;
  /** True when the ticks differ from the request shown. */
  edited: boolean;
}

/**
 * Everything a cloud request would send and what it may cost. The messages
 * are listed with a tick each; unticking one and choosing "Update request"
 * builds a new request without it, which is shown again before anything is
 * sent. The exact body is one click away, byte for byte.
 */
export function CloudConsentView({ consent, excluded, onToggle, edited }: Props) {
  const bodyId = useId();
  const budget = consent.budget;
  const bytes = new TextEncoder().encode(consent.body).length;
  return (
    <div className="consent">
      <dl className="facts approval-facts">
        <dt>Model</dt>
        <dd className="mono">{consent.model}</dd>
        <dt>Endpoint</dt>
        <dd className="mono">{consent.endpoint}</dd>
        <dt>Why</dt>
        <dd>{consent.routeReason}</dd>
        <dt>Prompt</dt>
        <dd>about {count(consent.estimatedInputTokens)} tokens (OMNIA's own estimate, on the high side)</dd>
        <dt>Reply</dt>
        <dd>up to {count(consent.maxOutputTokens)} tokens</dd>
        {consent.instruction && (
          <>
            <dt>Instruction</dt>
            <dd>{consent.instruction}</dd>
          </>
        )}
        <dt>Cost</dt>
        <dd>
          {usd(consent.costLowNanoUsd)} to {usd(consent.costHighNanoUsd)}
        </dd>
        <dt>This month</dt>
        <dd>
          {usd(budget.leftNanoUsd)} left of {usd(budget.capCents * 1e7)}
        </dd>
      </dl>

      <fieldset className="consent-messages">
        <legend className="label">
          Messages sent ({consent.messages.filter((m) => m.id === null || !excluded.has(m.id)).length} of{" "}
          {consent.messages.length})
        </legend>
        <ol>
          {consent.messages.map((m, i) => {
            const included = m.id === null || !excluded.has(m.id);
            return (
              <li key={m.id ?? `new-${String(i)}`} className="consent-message" data-included={included}>
                <label>
                  <input
                    type="checkbox"
                    checked={included}
                    // The message being sent is the request; it cannot be left out.
                    disabled={m.id === null}
                    onChange={() => {
                      if (m.id !== null) onToggle(m.id);
                    }}
                  />
                  <span className="label consent-who">{m.id === null ? "New" : m.role === "user" ? "You" : "Reply"}</span>
                </label>
                {m.attachments.length > 0 && (
                  <p className="consent-attachments mono">
                    With {m.attachments.length === 1 ? "the note" : "the notes"}{" "}
                    {m.attachments.map((t) => `“${t}”`).join(", ")}, in full below
                  </p>
                )}
                <p className="consent-text">{m.text}</p>
              </li>
            );
          })}
        </ol>
      </fieldset>
      {edited && (
        <p className="hint" role="status">
          Choose Update request to see the request without the unticked messages. Nothing is sent yet.
        </p>
      )}

      <details className="consent-body">
        <summary className="label" aria-describedby={bodyId}>
          Exact request body · {count(bytes)} bytes
        </summary>
        <pre className="mono" tabIndex={0}>
          {consent.body}
        </pre>
        <p id={bodyId} className="hint mono">
          BLAKE3 {consent.payloadHash}
        </p>
      </details>
      <p className="hint">
        The API key is added when the request is sent and is not part of what you see here. Usage is recorded under
        the reply and in Settings.
      </p>
    </div>
  );
}
