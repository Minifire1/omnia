/**
 * The UI's only door into the core. Each function maps to one Rust command
 * in crates/api; the types come from Rust (src/api/bindings, generated).
 */
import { Channel, invoke } from "@tauri-apps/api/core";

import type { ApiError } from "./bindings/ApiError";
import type { AppInfo } from "./bindings/AppInfo";
import type { ChatEvent } from "./bindings/ChatEvent";
import type { Conversation } from "./bindings/Conversation";
import type { Message } from "./bindings/Message";
import type { ModelInfo } from "./bindings/ModelInfo";
import type { OllamaStatus } from "./bindings/OllamaStatus";
import type { Preferences } from "./bindings/Preferences";
import type { ThemePreference } from "./bindings/ThemePreference";

export type {
  ApiError,
  AppInfo,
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

function channel(onEvent: (event: ChatEvent) => void): Channel<ChatEvent> {
  const ch = new Channel<ChatEvent>();
  ch.onmessage = onEvent;
  return ch;
}

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  preferences: () => invoke<Preferences>("preferences"),
  setTheme: (theme: ThemePreference) => invoke<Preferences>("set_theme", { theme }),
  setOllamaUrl: (url: string) => invoke<Preferences>("set_ollama_url", { url }),
  ollamaStatus: () => invoke<OllamaStatus>("ollama_status"),

  conversations: (query: string) => invoke<Conversation[]>("conversations", { query }),
  messages: (conversationId: string) => invoke<Message[]>("messages", { conversationId }),
  /** Resolves with the reply in its final state; progress arrives on `onEvent` first. */
  sendMessage: (conversationId: string | null, model: string, text: string, onEvent: (event: ChatEvent) => void) =>
    invoke<Message>("send_message", { conversationId, model, text, onEvent: channel(onEvent) }),
  retryReply: (conversationId: string, onEvent: (event: ChatEvent) => void) =>
    invoke<Message>("retry_reply", { conversationId, onEvent: channel(onEvent) }),
  stopReply: (conversationId: string) => invoke<boolean>("stop_reply", { conversationId }),
  renameConversation: (conversationId: string, title: string) =>
    invoke<Conversation>("rename_conversation", { conversationId, title }),
  setConversationModel: (conversationId: string, model: string) =>
    invoke<Conversation>("set_conversation_model", { conversationId, model }),
  deleteConversation: (conversationId: string) => invoke<null>("delete_conversation", { conversationId }),
};
