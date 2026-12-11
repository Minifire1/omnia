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
import type { ReplyLength } from "./bindings/ReplyLength";
import type { ThemePreference } from "./bindings/ThemePreference";
import type { UsageEntry } from "./bindings/UsageEntry";
import type { Folder } from "./bindings/Folder";
import type { Note } from "./bindings/Note";
import type { NoteSummary } from "./bindings/NoteSummary";
import type { NoteVersion } from "./bindings/NoteVersion";
import type { NoteVersionText } from "./bindings/NoteVersionText";
import type { NotesExport } from "./bindings/NotesExport";
import type { SearchHit } from "./bindings/SearchHit";
import type { SearchIndexStatus } from "./bindings/SearchIndexStatus";
import type { DataCounts } from "./bindings/DataCounts";
import type { DataExport } from "./bindings/DataExport";
import type { Diagnostics } from "./bindings/Diagnostics";
import type { MessageAttachment } from "./bindings/MessageAttachment";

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
  ReplyLength,
  ThemePreference,
  UsageEntry,
  Folder,
  Note,
  NoteSummary,
  NoteVersion,
  NoteVersionText,
  NotesExport,
  SearchHit,
  SearchIndexStatus,
  DataCounts,
  DataExport,
  Diagnostics,
  MessageAttachment,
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
  /** Applies to every reply written from now on, local and cloud. */
  setReplyLength: (length: ReplyLength) => recorded(invoke<Preferences>("set_reply_length", { length })),
  ollamaStatus: () => invoke<OllamaStatus>("ollama_status"),
  /** Records that the welcome screen was closed; it is not shown again. */
  finishWelcome: () => recorded(invoke<Preferences>("finish_welcome")),

  conversations: (query: string) => invoke<Conversation[]>("conversations", { query }),
  messages: (conversationId: string) => invoke<Message[]>("messages", { conversationId }),
  /**
   * Resolves with the reply in its final state; progress arrives on `onEvent`
   * first. A cloud model rejects with `approval_required` and the consent
   * screen first; `exclude` lists messages the user left out of it.
   * `notes` attaches notes by id: a copy of each goes with the message.
   */
  sendMessage: (
    conversationId: string | null,
    choice: ModelChoice,
    text: string,
    notes: string[],
    exclude: string[],
    onEvent: (event: ChatEvent) => void,
  ) =>
    recorded(
      invoke<Message>("send_message", {
        conversationId,
        provider: choice.provider,
        model: choice.model,
        text,
        notes,
        exclude,
        onEvent: channel(onEvent),
      }),
    ),
  /**
   * Writes the last reply again: Retry after a failure, Regenerate after a
   * finished or stopped reply. With `choice`, a one-off retry with another
   * model ("Try with Claude").
   */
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
  /**
   * Replaces one of the user's messages with `text` and writes a new reply
   * with the conversation's model. Every message after it is deleted. A cloud
   * model rejects with `approval_required` and the consent screen first.
   */
  editMessage: (
    conversationId: string,
    messageId: string,
    text: string,
    exclude: string[],
    onEvent: (event: ChatEvent) => void,
  ) =>
    recorded(
      invoke<Message>("edit_message", { conversationId, messageId, text, exclude, onEvent: channel(onEvent) }),
    ),
  /** Continues a reply cut off at its length limit; the new text is added to it. */
  continueReply: (conversationId: string, exclude: string[], onEvent: (event: ChatEvent) => void) =>
    recorded(invoke<Message>("continue_reply", { conversationId, exclude, onEvent: channel(onEvent) })),
  stopReply: (conversationId: string) => invoke<boolean>("stop_reply", { conversationId }),
  /** The local model titles a new conversation after its first reply; null keeps the title. */
  nameConversation: (conversationId: string) => invoke<Conversation | null>("name_conversation", { conversationId }),
  renameConversation: (conversationId: string, title: string) =>
    invoke<Conversation>("rename_conversation", { conversationId, title }),
  setConversationModel: (conversationId: string, choice: ModelChoice) =>
    recorded(
      invoke<Conversation>("set_conversation_model", { conversationId, provider: choice.provider, model: choice.model }),
    ),
  /** A finished reply becomes a new note, titled after its conversation. */
  saveReplyAsNote: (messageId: string, folderId: string | null) =>
    recorded(invoke<Note>("save_reply_as_note", { messageId, folderId })),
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

  folders: () => invoke<Folder[]>("folders"),
  createFolder: (parentId: string | null, name: string) =>
    recorded(invoke<Folder>("create_folder", { parentId, name })),
  renameFolder: (folderId: string, name: string) => recorded(invoke<Folder>("rename_folder", { folderId, name })),
  /** Only an empty folder can be deleted. Recorded in the audit log. */
  deleteFolder: (folderId: string) => recorded(invoke<null>("delete_folder", { folderId })),
  /** Notes not in the trash. */
  notes: () => invoke<NoteSummary[]>("notes"),
  trashedNotes: () => invoke<NoteSummary[]>("trashed_notes"),
  note: (noteId: string) => invoke<Note>("note", { noteId }),
  createNote: (folderId: string | null, title: string) => recorded(invoke<Note>("create_note", { folderId, title })),
  /** Rejects with `conflict` (writing nothing) if the note is no longer at `baseRevision`. */
  saveNote: (noteId: string, baseRevision: number, title: string, body: string) =>
    recorded(invoke<Note>("save_note", { noteId, baseRevision, title, body })),
  moveNote: (noteId: string, folderId: string | null) => recorded(invoke<Note>("move_note", { noteId, folderId })),
  /** Recoverable: the note can be restored from the trash. */
  trashNote: (noteId: string) => recorded(invoke<Note>("trash_note", { noteId })),
  restoreNote: (noteId: string) => recorded(invoke<Note>("restore_note", { noteId })),
  /** For good, from the trash only. Sensitive: rejects with `approval_required` unless a grant covers it. */
  deleteNote: (noteId: string) => recorded(invoke<null>("delete_note", { noteId })),
  /** Sensitive. Resolves with how many notes were deleted. */
  emptyTrash: () => recorded(invoke<number>("empty_trash")),
  noteHistory: (noteId: string) => invoke<NoteVersion[]>("note_history", { noteId }),
  noteVersion: (versionId: string) => invoke<NoteVersionText>("note_version", { versionId }),
  restoreNoteVersion: (noteId: string, versionId: string, baseRevision: number) =>
    recorded(invoke<Note>("restore_note_version", { noteId, versionId, baseRevision })),
  searchNotes: (query: string) => invoke<SearchHit[]>("search_notes", { query }),
  searchIndexStatus: () => invoke<SearchIndexStatus>("search_index_status"),
  rebuildSearchIndex: () => invoke<SearchIndexStatus>("rebuild_search_index"),
  /** Sensitive: rejects with `approval_required` unless a grant covers it. */
  exportNote: (noteId: string) => recorded(invoke<NotesExport>("export_note", { noteId })),
  /** Every note, or one folder and what is in it. Sensitive: rejects with `approval_required` unless a grant covers it. */
  exportNotes: (folderId: string | null) => recorded(invoke<NotesExport>("export_notes", { folderId })),

  /** Everything except provider keys, as one ZIP. Sensitive: rejects with `approval_required` unless a grant covers it. */
  exportAllData: () => recorded(invoke<DataExport>("export_all_data")),
  /** Checks the database, index, audit chain and Ollama now. */
  diagnostics: () => invoke<Diagnostics>("diagnostics"),
  /** The report and the log files as a ZIP. Sensitive. */
  saveDiagnostics: () => recorded(invoke<DataExport>("save_diagnostics")),
};
