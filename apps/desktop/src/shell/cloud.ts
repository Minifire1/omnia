import { useCallback, useEffect, useRef, useState } from "react";

import { api, type CloudStatus } from "../api/client";

export interface CloudCheck {
  /** The last answer, or null before the first one arrives (or if it failed). */
  status: CloudStatus | null;
  refresh: () => void;
  /** Takes a status a command already returned, such as after saving a key. */
  update: (status: CloudStatus) => void;
}

/**
 * Whether cloud models can be used: a key saved, Anthropic reachable, and
 * budget left this month. Checked on start, when the window regains focus,
 * and on request. It never polls, and with no key saved it contacts nothing.
 */
export function useCloudStatus(enabled: boolean): CloudCheck {
  const [status, setStatus] = useState<CloudStatus | null>(null);
  const latest = useRef(0);

  const refresh = useCallback(() => {
    if (!enabled) return;
    const request = ++latest.current;
    api
      .cloudStatus()
      .then((next) => {
        if (request === latest.current) setStatus(next);
      })
      .catch(() => {
        // Cloud models are simply not offered; local chat is unaffected.
        if (request === latest.current) setStatus(null);
      });
  }, [enabled]);

  const update = useCallback((next: CloudStatus) => {
    latest.current++;
    setStatus(next);
  }, []);

  useEffect(() => {
    refresh();
    window.addEventListener("focus", refresh);
    return () => {
      window.removeEventListener("focus", refresh);
    };
  }, [refresh]);

  return { status, refresh, update };
}
