/**
 * The UI's only door into the core. Each function maps to one Rust command
 * in crates/api; the types come from Rust (src/api/bindings, generated).
 */
import { invoke } from "@tauri-apps/api/core";

import type { ApiError } from "./bindings/ApiError";
import type { AppInfo } from "./bindings/AppInfo";
import type { Preferences } from "./bindings/Preferences";
import type { ThemePreference } from "./bindings/ThemePreference";

export type { ApiError, AppInfo, Preferences, ThemePreference };

/** An error from the core, or one raised before reaching it. */
export interface UiError {
  code: ApiError["code"] | "unexpected";
  message: string;
}

function isApiError(value: unknown): value is ApiError {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as Record<string, unknown>).code === "string" &&
    typeof (value as Record<string, unknown>).message === "string"
  );
}

export function toUiError(error: unknown): UiError {
  if (isApiError(error)) return error;
  const message = error instanceof Error ? error.message : String(error);
  return { code: "unexpected", message };
}

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  preferences: () => invoke<Preferences>("preferences"),
  setTheme: (theme: ThemePreference) => invoke<Preferences>("set_theme", { theme }),
};
