import { useEffect } from "react";

import type { ThemePreference } from "../api/client";

const DARK_QUERY = "(prefers-color-scheme: dark)";

/** Applies the preference to <html data-theme>, following Windows when "system". */
export function useAppliedTheme(preference: ThemePreference | undefined): void {
  useEffect(() => {
    const root = document.documentElement;
    if (preference === "light" || preference === "dark") {
      root.dataset.theme = preference;
      return;
    }
    const media = window.matchMedia(DARK_QUERY);
    const apply = () => {
      root.dataset.theme = media.matches ? "dark" : "light";
    };
    apply();
    media.addEventListener("change", apply);
    return () => {
      media.removeEventListener("change", apply);
    };
  }, [preference]);
}
