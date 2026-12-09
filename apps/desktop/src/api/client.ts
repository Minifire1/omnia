/**
 * The UI's only door into the core. Each function maps to one Rust command
 * in crates/api; the types come from Rust (src/api/bindings, generated).
 */
import { Channel, invoke } from "@tauri-apps/api/core";

import type { ApiError } from "./bindings/ApiError";
import type { AppInfo } from "./bindings/AppInfo";
import type { ApprovalAnswer } from "./bindings/ApprovalAnswer";
import type { ApprovalRequest } from "./bindings/ApprovalRequest";
import type { AuditChain } from "./bindings/AuditChain";
import type { AuditEntry } from "./bindings/AuditEntry";
import type { AuditExport } from "./bindings/AuditExport";
import type { AuditFilter } from "./bindings/AuditFilter";
import type { AuditPage } from "./bindings/AuditPage";
import type { BudgetInfo } from "./bindings/BudgetInfo";
import type { ChatEvent } from "./bindings/ChatEvent";
import type { CloudConsent } from "./bindings/CloudConsent";
import type { CloudModelInfo } from "./bindings/CloudModelInfo";
import type { CloudStatus } from "./bindings/CloudStatus";
import type { CloudUsage } from "./bindings/CloudUsage";
import type { ConsentMessage } from "./bindings/ConsentMessage";
import type { Conversation } from "./bindings/Conversation";
import type { KeyCheck } from "./bindings/KeyCheck";
import type { Grant } from "./bindings/Grant";
import type { Message } from "./bindings/Message";
import type { ModelInfo } from "./bindings/ModelInfo";
import type { OllamaStatus } from "./bindings/OllamaStatus";
import type { Preferences } from "./bindings/Preferences";
import type { ThemePreference } from "./bindings/ThemePreference";
import type { UsageEntry } from "./bindings/UsageEntry";

export type {
  ApiError,
  AppInfo,
  ApprovalAnswer,
  ApprovalRequest,
  AuditChain,
  AuditEntry,
  AuditExport,
  AuditFilter,
  AuditPage,
  BudgetInfo,
  Grant,
  ChatEvent,
  CloudConsent,
  CloudModelInfo,
  CloudStatus,
  CloudUsage,
  ConsentMessage,
  Conversation,
  KeyCheck,
  Message,
  ModelInfo,
  OllamaStatus,
  Preferences,
  ThemePreference,
  UsageEntry,
};

/** Where replies come from: `ollama` on this PC, `anthropic` in the cloud. */
export type Provider = "ollama" | "anthropic";

/** A model and the provider that serves it. */
export interface ModelChoice {
  provider: Provider;
  model: string;
}

/** An error from the core, or one raised before reaching it. */
export interface UiError {
  code: ApiError["code"] | "unexpected";
  message: string;
  approval?: ApprovalRequest;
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

/** Fired after any command that can add an audit row, so open views refresh. */
export const AUDIT_CHANGED = "omnia:audit-changed";

/** Runs a command that may record a decision, then tells open views. */
async function recorded<T>(run: Promise<T>): Promise<T> {
  try {
    return await run;
  } finally {
    window.dispatchEvent(new Event(AUDIT_CHANGED));
  }
}

function channel(onEvent: (event: ChatEvent) => void): Channel<ChatEvent> {
  const ch = new Channel<ChatEvent>();
  ch.onmessage = onEvent;
  return ch;
}

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  preferences: () => invoke<Preferences>("preferences"),
  setTheme: (theme: ThemePreference) => recorded(invoke<Preferences>("set_theme", { theme })),
  setOllamaUrl: (url: string) => recorded(invoke<Preferences>("set_ollama_url", { url })),
  ollamaStatus: () => invoke<OllamaStatus>("ollama_status"),

  conversations: (query: string) => invoke<Conversation[]>("conversations", { query }),
  messages: (conversationId: string) => invoke<Message[]>("messages", { conversationId }),
  /**
   * Resolves with the reply in its final state; progress arrives on `onEvent`
   * first. A cloud model rejects with `approval_required` and the consent
   * screen first; `exclude` lists messages the user left out of it.
   */
  sendMessage: (
    conversationId: string | null,
    choice: ModelChoice,
    text: string,
    exclude: string[],
    onEvent: (event: ChatEvent) => void,
  ) =>
    recorded(
      invoke<Message>("send_message", {
        conversationId,
        provider: choice.provider,
        model: choice.model,
        text,
        exclude,
        onEvent: channel(onEvent),
      }),
    ),
  /** With `choice`, a one-off retry with another model ("Try with Claude"). */
  retryReply: (
    conversationId: string,
    choice: ModelChoice | null,
    exclude: string[],
    onEvent: (event: ChatEvent) => void,
  ) =>
    recorded(
      invoke<Message>("retry_reply", {
        conversationId,
        provider: choice?.provider ?? null,
        model: choice?.model ?? null,
        exclude,
        onEvent: channel(onEvent),
      }),
    ),
  stopReply: (conversationId: string) => invoke<boolean>("stop_reply", { conversationId }),
  renameConversation: (conversationId: string, title: string) =>
    invoke<Conversation>("rename_conversation", { conversationId, title }),
  setConversationModel: (conversationId: string, choice: ModelChoice) =>
    recorded(
      invoke<Conversation>("set_conversation_model", { conversationId, provider: choice.provider, model: choice.model }),
    ),
  /** Sensitive: rejects with `approval_required` unless a grant covers it. */
  deleteConversation: (conversationId: string) => recorded(invoke<null>("delete_conversation", { conversationId })),

  /** Answers a request the core raised. Resolves with the standing grant it created, if any. */
  answerApproval: (requestId: string, answer: ApprovalAnswer) =>
    recorded(invoke<Grant | null>("answer_approval", { requestId, answer })),
  grants: () => invoke<Grant[]>("grants"),
  revokeGrant: (grantId: string) => recorded(invoke<Grant>("revoke_grant", { grantId })),
  auditLog: (filter: AuditFilter) => invoke<AuditPage>("audit_log", { filter }),
  verifyAuditLog: () => invoke<AuditChain>("verify_audit_log"),
  /** Sensitive: rejects with `approval_required` unless a grant covers it. */
  exportAuditLog: () => recorded(invoke<AuditExport>("export_audit_log")),

  /** While a key is saved, also checks that Anthropic can be reached (no content sent). */
  cloudStatus: () => invoke<CloudStatus>("cloud_status"),
  /** The key goes in once and never comes back out. */
  saveAnthropicKey: (key: string) => recorded(invoke<CloudStatus>("save_anthropic_key", { key })),
  checkAnthropicKey: () => recorded(invoke<KeyCheck>("check_anthropic_key")),
  removeAnthropicKey: () => recorded(invoke<CloudStatus>("remove_anthropic_key")),
  /** Raising the cap is critical: rejects with `approval_required` every time. */
  setSpendCap: (cents: number) => recorded(invoke<CloudStatus>("set_spend_cap", { cents })),
  cloudUsage: () => invoke<CloudUsage>("cloud_usage"),
};
