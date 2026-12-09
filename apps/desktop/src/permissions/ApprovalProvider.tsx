import { createContext, useCallback, useContext, useState, type ReactNode } from "react";

import { api, toUiError, type ApprovalAnswer, type ApprovalRequest } from "../api/client";
import { ApprovalDialog } from "./ApprovalDialog";

/**
 * Runs a command; if the core answers `approval_required`, shows the
 * question, sends the user's answer, and runs the command once more if it
 * was allowed. Resolves with null when the user denied. Any other error is
 * thrown as usual.
 *
 * On a cloud consent screen the user can also leave messages out: the
 * request is then closed as edited and the command runs again with
 * `exclude`, which builds a new request and asks again. Nothing is ever
 * sent that the user did not see and allow.
 */
export type WithApproval = <T>(run: (exclude: string[]) => Promise<T>) => Promise<T | null>;

/** The user's answer in the dialog: an edit carries the messages left out. */
export type DialogAnswer =
  | Exclude<ApprovalAnswer, { decision: "edit" }>
  | { decision: "edit"; exclude: string[] };

const ApprovalContext = createContext<WithApproval | null>(null);

export function useApproval(): WithApproval {
  const withApproval = useContext(ApprovalContext);
  if (!withApproval) throw new Error("useApproval needs an ApprovalProvider");
  return withApproval;
}

interface Pending {
  request: ApprovalRequest;
  resolve: (answer: DialogAnswer) => void;
}

export function ApprovalProvider({ children }: { children: ReactNode }) {
  // Requests are shown one at a time, in the order they arrived.
  const [queue, setQueue] = useState<Pending[]>([]);

  const ask = useCallback(
    (request: ApprovalRequest) =>
      new Promise<DialogAnswer>((resolve) => {
        setQueue((q) => [...q, { request, resolve }]);
      }),
    [],
  );

  const withApproval = useCallback<WithApproval>(
    async <T,>(run: (exclude: string[]) => Promise<T>) => {
      let exclude: string[] = [];
      // Each pass either finishes, or waits for the user's answer.
      for (;;) {
        try {
          return await run(exclude);
        } catch (e) {
          const error = toUiError(e);
          if (error.code !== "approval_required" || !error.approval) throw e;
          const answer = await ask(error.approval);
          await api.answerApproval(error.approval.id, answer.decision === "edit" ? { decision: "edit" } : answer);
          if (answer.decision === "deny") return null;
          if (answer.decision === "edit") exclude = answer.exclude;
        }
      }
    },
    [ask],
  );

  const current = queue[0];
  return (
    <ApprovalContext.Provider value={withApproval}>
      {children}
      {current && (
        <ApprovalDialog
          key={current.request.id}
          request={current.request}
          onAnswer={(answer) => {
            setQueue((q) => q.slice(1));
            current.resolve(answer);
          }}
        />
      )}
    </ApprovalContext.Provider>
  );
}
