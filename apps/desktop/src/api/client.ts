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
import type { ChatEvent } from "./bindings/ChatEvent";
import type { Conversation } from "./bindings/Conversation";
import type { Grant } from "./bindings/Grant";
import type { Message } from "./bindings/Message";
import type { ModelInfo } from "./bindings/ModelInfo";
import type { OllamaStatus } from "./bindings/OllamaStatus";
import type { Preferences } from "./bindings/Preferences";
import type { ThemePreference } from "./bindings/ThemePreference";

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
  Grant,
  ChatEvent,
  Conversation,
  Message,
  ModelInfo,
  OllamaStatus,
  Preferences,
  ThemePreference,
};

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
  /** Resolves with the reply in its final state; progress arrives on `onEvent` first. */
  sendMessage: (conversationId: string | null, model: string, text: string, onEvent: (event: ChatEvent) => void) =>
    recorded(invoke<Message>("send_message", { conversationId, model, text, onEvent: channel(onEvent) })),
  retryReply: (conversationId: string, onEvent: (event: ChatEvent) => void) =>
    recorded(invoke<Message>("retry_reply", { conversationId, onEvent: channel(onEvent) })),
  stopReply: (conversationId: string) => invoke<boolean>("stop_reply", { conversationId }),
  renameConversation: (conversationId: string, title: string) =>
    invoke<Conversation>("rename_conversation", { conversationId, title }),
  setConversationModel: (conversationId: string, model: string) =>
    recorded(invoke<Conversation>("set_conversation_model", { conversationId, model })),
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
};
