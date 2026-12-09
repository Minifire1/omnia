import { useEffect, useId, useRef, useState } from "react";

import type { ApprovalRequest } from "../api/client";
import type { DialogAnswer } from "./ApprovalProvider";
import { CloudConsentView } from "./CloudConsent";
import { actionTitle, subjectLabel } from "./describe";

interface Props {
  request: ApprovalRequest;
  onAnswer: (answer: DialogAnswer) => void;
}

const TIER_LABEL = {
  ordinary: "Ordinary",
  sensitive: "Needs approval",
  critical: "Critical",
} as const;

/**
 * Asks the user about one action the core is holding back. Modal: focus
 * stays inside until it is answered. Deny has focus first, and Escape
 * denies, so the safe answer is always one key away.
 */
export function ApprovalDialog({ request, onAnswer }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  const [answered, setAnswered] = useState(false);
  const titleId = useId();
  const summaryId = useId();
  const consent = request.consent;
  // Messages the user unticked on a cloud consent screen.
  const [excluded, setExcluded] = useState<ReadonlySet<string>>(() => new Set(consent?.exclude ?? []));
  const edited =
    consent !== undefined &&
    (excluded.size !== consent.exclude.length || consent.exclude.some((id) => !excluded.has(id)));

  useEffect(() => {
    const dialog = ref.current;
    if (dialog && !dialog.open) dialog.showModal();
    // Deny takes focus first, so Enter never approves by accident.
    dialog?.querySelector<HTMLButtonElement>("[data-safe-answer]")?.focus();
    return () => {
      dialog?.close();
    };
  }, []);

  function answer(value: DialogAnswer) {
    if (answered) return;
    setAnswered(true);
    onAnswer(value);
  }

  return (
    <dialog
      ref={ref}
      className={consent ? "approval approval-consent" : "approval"}
      data-tier={request.tier}
      aria-labelledby={titleId}
      aria-describedby={summaryId}
      onCancel={(e) => {
        e.preventDefault();
        answer({ decision: "deny" });
      }}
    >
      <p className="label approval-kicker">
        <span className="approval-tier">{TIER_LABEL[request.tier]}</span>
        <span aria-hidden="true"> · </span>
        <span>Requested by {subjectLabel(request.subject).toLowerCase()}</span>
      </p>
      <h2 id={titleId} className="approval-title">
        {consent ? `Send to ${consent.modelLabel}?` : actionTitle(request.action)}
      </h2>
      <p id={summaryId} className="approval-summary">
        {consent
          ? `This goes to ${consent.providerLabel}, outside this PC. Nothing is sent until you allow it, and allowing covers this one request only.`
          : request.summary}
      </p>
      {consent ? (
        <CloudConsentView
          consent={consent}
          excluded={excluded}
          onToggle={(id) => {
            setExcluded((prev) => {
              const next = new Set(prev);
              if (next.has(id)) next.delete(id);
              else next.add(id);
              return next;
            });
          }}
          edited={edited}
        />
      ) : (
        <dl className="facts approval-facts">
          <dt>Action</dt>
          <dd>{request.action}</dd>
          <dt>Resource</dt>
          <dd>{request.resource}</dd>
        </dl>
      )}
      {request.tier === "critical" && !consent && (
        <p className="hint">Critical actions are approved one at a time and can never be allowed for good.</p>
      )}
      <div className="approval-actions">
        <button
          type="button"
          className="button"
          data-safe-answer
          disabled={answered}
          onClick={() => {
            answer({ decision: "deny" });
          }}
        >
          Deny
        </button>
        {consent && (
          <button
            type="button"
            className="button"
            disabled={answered || !edited}
            onClick={() => {
              answer({ decision: "edit", exclude: [...excluded] });
            }}
          >
            Update request
          </button>
        )}
        {request.choices.map((choice) => (
          <button
            key={choice.scope}
            type="button"
            className={choice.scope === "once" ? "button button-primary" : "button"}
            // Only the request shown can be allowed: after an edit, update it first.
            disabled={answered || edited}
            onClick={() => {
              answer({ decision: "allow", scope: choice.scope });
            }}
          >
            {choice.label}
          </button>
        ))}
      </div>
      <p className="hint">
        Every answer is recorded in the audit log. Standing permissions can be revoked in Settings.
      </p>
    </dialog>
  );
}
