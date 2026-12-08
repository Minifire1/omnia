import { useCallback, useEffect, useRef, useState } from "react";

import { api, toUiError, type OllamaStatus } from "../api/client";

export interface OllamaCheck {
  /** The last answer, or null before the first one arrives. */
  status: OllamaStatus | null;
  checking: boolean;
  refresh: () => void;
}

/**
 * Asks the core whether Ollama is running. It checks on start, when the
 * address changes, when the window regains focus (the user may have just
 * started Ollama or pulled a model) and on request. It never polls.
 */
export function useOllamaStatus(enabled: boolean, address: string | undefined): OllamaCheck {
  const [status, setStatus] = useState<OllamaStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const latest = useRef(0);

  /** Fetches the status. Only sets state once the answer arrives. */
  const load = useCallback(() => {
    if (!enabled) return;
    const request = ++latest.current;
    api
      .ollamaStatus()
      .then((next) => {
        if (request === latest.current) setStatus(next);
      })
      .catch((e: unknown) => {
        if (request === latest.current) {
          setStatus({ address: address ?? "", state: "error", version: null, models: [], message: toUiError(e).message });
        }
      })
      .finally(() => {
        if (request === latest.current) setChecking(false);
      });
  }, [enabled, address]);

  const refresh = useCallback(() => {
    setChecking(true);
    load();
  }, [load]);

  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => {
      window.removeEventListener("focus", load);
    };
  }, [load]);

  return { status, checking, refresh };
}
