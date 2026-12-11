/**
 * A fake OMNIA core for UI tests: answers the Tauri commands from memory the
 * way crates/api does, including streamed replies over a channel.
 *
 * Errors are thrown as plain objects because that is how Tauri rejects a
 * command that returned `Err(ApiError)`.
 */
/* eslint-disable @typescript-eslint/only-throw-error */
import type { Channel } from "@tauri-apps/api/core";
import { mockIPC } from "@tauri-apps/api/mocks";

import type {
  ApiError,
  AppInfo,
  ApprovalAnswer,
  ApprovalRequest,
  AuditChain,
  AuditEntry,
  AuditFilter,
  ChatEvent,
  CloudConsent,
  Diagnostics,
  CloudStatus,
  Grant,
  Conversation,
  Folder,
  Message,
  Note,
  OllamaStatus,
  ReplyLength,
  ThemePreference,
  UsageEntry,
} from "../api/client";

export const INFO: AppInfo = {
  apiVersion: 8,
  appVersion: "1.1.2",
  schemaVersion: 7,
  dataDir: "C:\\Users\\test\\AppData\\Local\\OMNIA",
  logsDir: "C:\\Users\\test\\AppData\\Local\\OMNIA\\logs",
  auditChain: { intact: true, rows: 0, problem: null, problemSeq: null, checkedAt: "2026-12-08T17:00:00.000Z" },
};

export function readyStatus(models: string[] = ["qwen3:8b", "llama3.2:3b"]): OllamaStatus {
  return {
    address: "http://127.0.0.1:11434",
    state: "ready",
    version: "0.13.0",
    models: models.map((name) => ({ name, sizeBytes: 5_200_000_000, parameterSize: "8.2B", quantization: "Q4_K_M" })),
    message: null,
  };
}

export const UNREACHABLE: OllamaStatus = {
  address: "http://127.0.0.1:11434",
  state: "unreachable",
  version: null,
  models: [],
  message: "Ollama is not running at http://127.0.0.1:11434. Start Ollama (it runs in the Windows tray).",
};

/** How the next reply behaves. */
export type ReplyScript =
  | { kind: "reply"; thinking?: string[]; content: string[] }
  /** Streams `content`, then waits until stopped (or `release()`d). */
  | { kind: "hold"; content: string[] }
  | { kind: "fail"; code: string; message: string; content?: string }
  /** Streams `content`, then ends at the length limit (cut off). */
  | { kind: "cutoff"; content: string[] };

/** What the model is asked when a cut-off reply is continued, as crates/chat writes it. */
export const CONTINUE_PROMPT =
  "Your last reply was cut off. Continue it exactly where it stopped, without repeating anything or starting over.";
const INSTRUCTIONS: Record<ReplyLength, string | null> = {
  short:
    "Keep your replies short: a few sentences or a brief list. Write more only when the question cannot be answered well in less.",
  normal: null,
  long: "Give full, detailed replies, with explanations and examples where they help.",
};

interface Options {
  startupError?: ApiError;
  setThemeError?: ApiError;
  /** Refuses `send_message` before anything is saved. */
  sendError?: ApiError;
  status?: OllamaStatus;
  defaultModel?: string | null;
  conversations?: { conversation: Conversation; messages: Message[] }[];
  /** The audit chain check reported at startup. */
  auditChain?: AuditChain;
  /** Standing grants that exist at startup. */
  grants?: Grant[];
  /** Cloud setup at startup: a saved key and a cap in cents. */
  cloud?: { keySaved?: boolean; capCents?: number; online?: boolean };
  /** Holds `set_conversation_model` until this settles, like a busy core. */
  modelChange?: Promise<void>;
  /** Notes and folders that exist at startup. */
  notes?: Note[];
  folders?: Folder[];
  /** False shows the welcome screen, as on a first start. Default true. */
  welcomeDone?: boolean;
}

/** A note as crates/api returns it. */
export function note(partial: Partial<Note> & Pick<Note, "title">): Note {
  const at = partial.updatedAt ?? now();
  return { id: nextId(), folderId: null, body: "", revision: 1, createdAt: at, updatedAt: at, trashedAt: null, ...partial };
}

export const TEST_KEY = "sk-ant-test-0123456789abcdef";
/** The fake's cost of every cloud reply, and its worst-case estimate. */
export const CLOUD_COST_NANO = 8_400_000;
export const CLOUD_WORST_NANO = 200_000_000;
const CLOUD_MODELS = [
  { id: "claude-opus-5-5", label: "Claude Opus 5.5", inputUsdPerMtok: 4, outputUsdPerMtok: 20 },
  { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5", inputUsdPerMtok: 2, outputUsdPerMtok: 10 },
  { id: "claude-haiku-5-5", label: "Claude Haiku 5.5", inputUsdPerMtok: 0.1, outputUsdPerMtok: 0.5 },
];

/** Choice labels as crates/api writes them. */
const ALWAYS_LABEL: Record<string, string> = {
  "conversation.delete": "Always allow deleting conversations",
  "data.export": "Always allow this export",
  "note.delete": "Always allow deleting notes",
};
const STANDING_LABEL: Record<string, string> = {
  "conversation.delete": "Delete conversations",
  "data.export": "Export data",
  "note.delete": "Delete notes",
};

let counter = 0;
const nextId = () => `id-${String(++counter).padStart(4, "0")}`;
const now = () => new Date().toISOString();

export function message(partial: Partial<Message> & Pick<Message, "conversationId" | "role" | "content">): Message {
  return {
    id: nextId(),
    thinking: null,
    model: partial.role === "assistant" ? "qwen3:8b" : null,
    provider: partial.role === "assistant" ? "ollama" : null,
    routeReason: null,
    usage: null,
    attachments: [],
    status: "complete",
    errorCode: null,
    errorMessage: null,
    evalCount: null,
    evalDurationMs: null,
    cutOff: false,
    createdAt: now(),
    ...partial,
  };
}

export function fakeCore(options: Options = {}) {
  let theme: ThemePreference = "system";
  let ollamaUrl = "http://127.0.0.1:11434";
  let defaultModel = options.defaultModel ?? null;
  let welcomeDone = options.welcomeDone ?? true;
  let replyLength: ReplyLength = "normal";
  /** What the model read for a message with notes attached, by message id. */
  const modelText = new Map<string, string>();
  let status = options.status ?? readyStatus();
  const conversations = new Map<string, Conversation>();
  const messages = new Map<string, Message[]>();
  for (const { conversation, messages: list } of options.conversations ?? []) {
    conversations.set(conversation.id, conversation);
    messages.set(conversation.id, list);
  }
  const scripts: ReplyScript[] = [];
  /** Titles `name_conversation` hands out, and each conversation's first title. */
  const titles: string[] = [];
  const firstTitles = new Map<string, string>();
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  const held = new Map<string, () => void>();

  // ---- Permissions and audit, as crates/security decides them ----
  let chain: AuditChain = options.auditChain ?? INFO.auditChain;
  const grants: Grant[] = [...(options.grants ?? [])];
  const pending = new Map<string, ApprovalRequest>();
  const once = new Set<string>();
  const audit: AuditEntry[] = [];
  const record = (action: string, resource: string, decision: "allow" | "deny" | "ask", reason: string) => {
    audit.push({
      seq: audit.length + 1,
      at: now(),
      subject: "user",
      action,
      resource,
      conversation: null,
      decision,
      reason,
      hash: `hash-${String(audit.length + 1)}`,
    });
  };
  /** Sensitive actions: allowed by a once-approval or a grant, otherwise asks. */
  const authorize = (action: string, resource: string, summary: string) => {
    const key = `${action}|${resource}`;
    if (once.delete(key)) {
      record(action, resource, "allow", "approved once");
      return;
    }
    const grant = grants.find((g) => g.action === action && (g.resource === "*" || g.resource === resource));
    if (grant) {
      record(action, resource, "allow", `grant ${grant.id}`);
      return;
    }
    const request: ApprovalRequest = {
      id: nextId(),
      subject: "user",
      action,
      resource,
      conversation: null,
      tier: "sensitive",
      summary,
      choices: [
        { scope: "once", label: "Allow once" },
        { scope: "always", label: ALWAYS_LABEL[action] ?? "Always allow" },
      ],
    };
    pending.set(request.id, request);
    throw {
      code: "approval_required",
      message: "This needs your approval first.",
      approval: request,
    } satisfies ApiError;
  };

  // ---- Cloud models, as crates/api decides them ----
  let keySaved = options.cloud?.keySaved ?? false;
  let capCents = options.cloud?.capCents ?? 0;
  const online = options.cloud?.online ?? true;
  let spentNano = 0;
  const usage: UsageEntry[] = [];
  /** Bodies the user allowed once, consumed by the next matching send. */
  const approvedBodies = new Set<string>();
  const sentBodies: string[] = [];
  const budget = () => ({
    capCents,
    spentNanoUsd: spentNano,
    reservedNanoUsd: 0,
    leftNanoUsd: Math.max(0, capCents * 1e7 - spentNano),
    monthStart: "2026-12-01T00:00:00.000Z",
    resetsAt: "2027-01-01T00:00:00.000Z",
  });
  const cloudStatus = (): CloudStatus => {
    const reason = !keySaved
      ? "Add an Anthropic API key in Settings to use Claude. Local models still work."
      : !online
        ? "This PC seems to be offline, so Claude cannot be reached. Local models still work."
        : capCents === 0
          ? "No monthly spending cap is set for cloud models, so nothing can be sent to Claude yet. Set a cap in Settings."
          : budget().leftNanoUsd === 0
            ? "This month's spending cap for cloud models is used up. Raise it in Settings, or use a local model."
            : null;
    return {
      provider: "anthropic",
      keySaved,
      online: keySaved ? online : null,
      available: reason === null,
      unavailableReason: reason,
      models: CLOUD_MODELS,
      escalationModel: "claude-opus-5-5",
      pricesAsOf: "2026-12-09",
      budget: budget(),
    };
  };
  /** The consent gate: refuses over the cap, else asks about these exact bytes once. */
  const consentGate = (
    conversation: Conversation | null,
    model: string,
    text: { text: string; titles: string[] } | null,
    exclude: string[],
    reason: string,
  ) => {
    const status = cloudStatus();
    if (!status.available) fail(capCents === 0 ? "spend_cap" : "cloud_unavailable", status.unavailableReason ?? "");
    if (CLOUD_WORST_NANO > budget().leftNanoUsd) {
      fail("spend_cap", `This request could cost up to $0.20, but only ${String(budget().leftNanoUsd / 1e9)} is left.`);
    }
    const history = (conversation ? (messages.get(conversation.id) ?? []) : []).filter((m) => m.content.trim());
    const turns = [
      ...history.map((m) => ({
        id: m.id,
        role: m.role,
        text: modelText.get(m.id) ?? m.content,
        attachments: m.attachments.map((a) => a.title),
        included: !exclude.includes(m.id),
      })),
      ...(text === null ? [] : [{ id: null, role: "user" as const, text: text.text, attachments: text.titles, included: true }]),
    ];
    const instruction = INSTRUCTIONS[replyLength];
    const body = JSON.stringify(
      {
        model,
        ...(instruction ? { system: instruction } : {}),
        messages: turns.filter((t) => t.included).map((t) => ({ role: t.role, content: t.text })),
      },
      null,
      2,
    );
    if (approvedBodies.delete(body)) {
      record("provider.send", "anthropic", "allow", "approved once");
      return body;
    }
    record("provider.send", "anthropic", "ask", "approval requested");
    const consent: CloudConsent = {
      provider: "anthropic",
      providerLabel: "Anthropic",
      model,
      modelLabel: CLOUD_MODELS.find((m) => m.id === model)?.label ?? model,
      endpoint: "https://api.anthropic.com/v1/messages",
      messages: turns,
      body,
      payloadHash: `hash-of-${String(body.length)}`,
      estimatedInputTokens: Math.ceil(body.length / 2),
      maxOutputTokens: { short: 8000, normal: 16000, long: 32000 }[replyLength],
      instruction,
      costLowNanoUsd: 1_000_000,
      costHighNanoUsd: CLOUD_WORST_NANO,
      budget: budget(),
      routeReason: reason,
      exclude,
    };
    const request: ApprovalRequest = {
      id: nextId(),
      subject: "user",
      action: "provider.send",
      resource: "anthropic",
      conversation: conversation?.id ?? null,
      tier: "critical",
      summary: "Send this conversation to Anthropic.",
      choices: [{ scope: "once", label: "Allow once" }],
      consent,
    };
    pending.set(request.id, request);
    throw { code: "approval_required", message: "This needs your approval first.", approval: request } satisfies ApiError;
  };

  // ---- Notes, as crates/api keeps them ----
  const notes = new Map<string, Note>((options.notes ?? []).map((n) => [n.id, { ...n }]));
  const folders = new Map<string, Folder>((options.folders ?? []).map((f) => [f.id, { ...f }]));
  const versions = new Map<string, { id: string; noteId: string; revision: number; title: string; body: string; savedAt: string }[]>();
  for (const n of notes.values()) {
    versions.set(n.id, [{ id: nextId(), noteId: n.id, revision: n.revision, title: n.title, body: n.body, savedAt: n.updatedAt }]);
  }
  const live = () => [...notes.values()].filter((n) => n.trashedAt === null);
  const trashed = () => [...notes.values()].filter((n) => n.trashedAt !== null);
  const folderView = (f: Folder): Folder => ({
    ...f,
    notes: live().filter((n) => n.folderId === f.id).length,
    folders: [...folders.values()].filter((c) => c.parentId === f.id).length,
  });
  const summary = (n: Note) => ({
    id: n.id,
    folderId: n.folderId,
    title: n.title,
    revision: n.revision,
    createdAt: n.createdAt,
    updatedAt: n.updatedAt,
    trashedAt: n.trashedAt,
  });
  /** Writes a save the way the core does; every save here is its own version. */
  const writeNote = (id: string, base: number, title: string, body: string): Note => {
    const current = notes.get(id) ?? fail("not_found", "This note no longer exists.");
    if (current.revision !== base) {
      fail("conflict", `This note was changed somewhere else since you opened it (it is now at revision ${String(current.revision)}).`);
    }
    const next = { ...current, title: title.trim() || "Untitled", body, revision: current.revision + 1, updatedAt: now() };
    notes.set(id, next);
    versions.get(id)?.unshift({ id: nextId(), noteId: id, revision: next.revision, title: next.title, body, savedAt: next.updatedAt });
    return { ...next };
  };

  const prefs = () => ({ theme, ollamaUrl, defaultModel, welcomeDone, replyLength });
  /** The notes attached to a message, and what the model reads for it, as crates/chat writes it. */
  const attach = (ids: string[], text: string) => {
    const found = [...new Set(ids)].map((id) => {
      const n = notes.get(id) ?? fail("not_found", "This note no longer exists.");
      if (n.trashedAt !== null) fail("invalid_input", "This note is in the trash.");
      return n;
    });
    const composed = found.map((n) => `<note title="${n.title}">\n${n.body.trimEnd()}\n</note>\n\n`).join("") + text;
    return {
      attachments: found.map((n) => ({ noteId: n.id, title: n.title, revision: n.revision, chars: n.body.length })),
      composed,
    };
  };
  const fail = (code: ApiError["code"], msg: string): never => {
    throw { code, message: msg } satisfies ApiError;
  };

  async function reply(
    conversation: Conversation,
    user: Message | null,
    onEvent: Channel<ChatEvent>,
    model: string,
    route: { provider: "ollama" | "anthropic"; reason: string; body?: string | undefined } = {
      provider: "ollama",
      reason: `Local: ${model}, chosen for this conversation`,
    },
    /** A cut-off reply to continue: new text is added to it. */
    extend: Message | null = null,
  ) {
    const emit = (event: ChatEvent) => {
      onEvent.onmessage(event);
    };
    const list = messages.get(conversation.id) ?? [];
    const earlier = extend?.content ?? "";
    const draft = extend
      ? { ...extend, status: "streaming" as const, cutOff: false, routeReason: route.reason }
      : message({
          conversationId: conversation.id,
          role: "assistant",
          content: "",
          model,
          provider: route.provider,
          routeReason: route.reason,
          status: "streaming",
        });
    if (extend) list[list.length - 1] = draft;
    else list.push(draft);
    messages.set(conversation.id, list);
    conversation.updatedAt = now();
    emit({ kind: "started", conversation: { ...conversation }, user, reply: { ...draft } });

    const script = scripts.shift() ?? { kind: "reply", content: ["Hello ", "from the fake core."] };
    let final: Message;
    if (script.kind === "fail") {
      if (script.content) emit({ kind: "content", text: script.content });
      final = {
        ...draft,
        content: script.content ?? "",
        status: "failed",
        errorCode: script.code,
        errorMessage: script.message,
      };
    } else {
      for (const t of script.kind === "reply" ? (script.thinking ?? []) : []) emit({ kind: "thinking", text: t });
      for (const c of script.content) emit({ kind: "content", text: c });
      const thinking = script.kind === "reply" && script.thinking ? script.thinking.join("") : null;
      if (script.kind === "hold") {
        await new Promise<void>((resolve) => held.set(conversation.id, resolve));
        held.delete(conversation.id);
        final = { ...draft, content: earlier + script.content.join(""), status: "stopped" };
      } else {
        final = {
          ...draft,
          content: earlier + script.content.join(""),
          thinking,
          status: "complete",
          evalCount: 42,
          evalDurationMs: 1000,
          cutOff: script.kind === "cutoff",
        };
      }
    }
    if (route.provider === "anthropic" && route.body !== undefined && final.status !== "failed") {
      sentBodies.push(route.body);
      spentNano += CLOUD_COST_NANO;
      final.usage = { inputTokens: 1200, outputTokens: 300, costNanoUsd: CLOUD_COST_NANO, estimated: false };
      usage.unshift({
        id: nextId(),
        at: now(),
        model,
        conversationId: conversation.id,
        inputTokens: 1200,
        outputTokens: 300,
        costNanoUsd: CLOUD_COST_NANO,
        estimated: false,
      });
    }
    list[list.length - 1] = final;
    return final;
  }

  const diagnostics = (): Diagnostics => {
    const counts = {
      conversations: conversations.size,
      messages: [...messages.values()].flat().length,
      notes: live().length,
      trashedNotes: trashed().length,
      noteVersions: [...versions.values()].flat().length,
      folders: folders.size,
      auditRows: audit.length,
      grants: grants.length,
      cloudRequests: usage.length,
    };
    return {
      appVersion: INFO.appVersion,
      apiVersion: INFO.apiVersion,
      schemaVersion: INFO.schemaVersion,
      platform: "windows x86_64",
      dataDir: INFO.dataDir,
      logsDir: INFO.logsDir,
      databaseBytes: 2_400_000,
      indexBytes: 180_000,
      logsBytes: 52_000,
      logFiles: 2,
      counts,
      databaseOk: true,
      databaseProblems: [],
      searchIndex: { notes: counts.notes, indexed: counts.notes, inStep: true },
      auditChain: chain,
      ollama: status,
      cloudKeySaved: keySaved,
      cloudCapCents: capCents,
      checkedAt: now(),
      report: `OMNIA diagnostic report\nVersion:        ${INFO.appVersion}\nConversations:  ${String(counts.conversations)}\n`,
    };
  };

  mockIPC(async (cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    calls.push({ cmd, args });
    if (options.startupError) throw options.startupError;
    switch (cmd) {
      case "app_info":
        return { ...INFO, auditChain: chain };
      case "preferences":
        return prefs();
      case "set_theme":
        if (options.setThemeError) throw options.setThemeError;
        theme = args.theme as ThemePreference;
        record("settings.write", "ui.theme", "allow", "ordinary");
        return prefs();
      case "set_ollama_url": {
        const url = String(args.url);
        if (!/^(https?:\/\/)?(127\.|localhost|\[::1\])/.test(url)) {
          fail("not_local", `${url} is not on this PC.`);
        }
        ollamaUrl = url.includes("://") ? url : `http://${url}`;
        record("settings.write", "ollama.url", "allow", "ordinary");
        return prefs();
      }
      case "ollama_status":
        return status;
      case "finish_welcome":
        if (!welcomeDone) record("settings.write", "app.welcome_done", "allow", "ordinary");
        welcomeDone = true;
        return prefs();
      case "save_reply_as_note": {
        const found =
          [...messages.values()].flat().find((m) => m.id === args.messageId) ?? fail("not_found", "This conversation no longer exists.");
        if (found.role !== "assistant" || !found.content.trim()) fail("invalid_input", "Only a finished reply with text can be saved as a note.");
        const conversation = conversations.get(found.conversationId);
        const created = note({ title: conversation?.title ?? "Reply", body: found.content, folderId: (args.folderId as string | null) ?? null });
        notes.set(created.id, created);
        versions.set(created.id, [{ id: nextId(), noteId: created.id, revision: 1, title: created.title, body: created.body, savedAt: created.updatedAt }]);
        record("note.write", "notes", "allow", "ordinary");
        return { ...created };
      }
      case "export_all_data":
        authorize(
          "data.export",
          "all",
          "Save a copy of everything in OMNIA as a ZIP file in OMNIA's data folder. Provider keys are not included.",
        );
        return { path: `${INFO.dataDir}\\exports\\omnia-export-2026-12-10.zip`, bytes: 48_213, files: 7 };
      case "diagnostics":
        return diagnostics();
      case "save_diagnostics":
        authorize("data.export", "diagnostics", "Save a diagnostic report and OMNIA's log files as a ZIP file.");
        return { path: `${INFO.dataDir}\\exports\\diagnostics-2026-12-10.zip`, bytes: 9_120, files: 2 };
      case "conversations": {
        const q = String(args.query).trim().toLowerCase();
        return [...conversations.values()]
          .filter((c) => !q || c.title.toLowerCase().includes(q))
          .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
      }
      case "messages": {
        const list = messages.get(String(args.conversationId));
        return list ? list.map((m) => ({ ...m })) : fail("not_found", "This conversation no longer exists.");
      }
      case "send_message": {
        if (options.sendError) throw options.sendError;
        const text = String(args.text);
        const model = String(args.model);
        const provider = args.provider === "anthropic" ? "anthropic" : "ollama";
        const exclude = (args.exclude as string[] | undefined) ?? [];
        if (!text.trim()) fail("invalid_input", "Write a message first.");
        const existing = args.conversationId === null ? null : (conversations.get(args.conversationId as string) ?? fail("not_found", "Gone."));
        if (existing && held.has(existing.id)) fail("busy", "A reply is still being written in this conversation.");
        const reason =
          provider === "anthropic"
            ? `Cloud: ${model}, chosen for this conversation, approved by you`
            : existing
              ? `Local: ${model}, chosen for this conversation`
              : `Local: ${model}, picked for this new conversation`;
        const attached = attach((args.notes as string[] | undefined) ?? [], text);
        const body =
          provider === "anthropic"
            ? consentGate(existing, model, { text: attached.composed, titles: attached.attachments.map((a) => a.title) }, exclude, reason)
            : undefined;
        let conversation: Conversation;
        if (existing === null) {
          conversation = {
            id: nextId(),
            title: (text.split("\n")[0] ?? text).trim(),
            provider,
            model,
            createdAt: now(),
            updatedAt: now(),
          };
          conversations.set(conversation.id, conversation);
          firstTitles.set(conversation.id, conversation.title);
          messages.set(conversation.id, []);
        } else {
          conversation = existing;
          conversation.model = model;
          conversation.provider = provider;
        }
        if (provider === "ollama") {
          record("provider.send", "ollama", "allow", "ordinary");
          defaultModel = model;
        }
        const user = message({ conversationId: conversation.id, role: "user", content: text, attachments: attached.attachments });
        if (attached.attachments.length > 0) {
          modelText.set(user.id, attached.composed);
          for (const a of attached.attachments) record("note.share", a.noteId, "allow", "ordinary");
        }
        messages.get(conversation.id)?.push(user);
        return reply(conversation, user, args.onEvent as Channel<ChatEvent>, model, { provider, reason, body });
      }
      case "retry_reply": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        const last = messages.get(conversation.id)?.at(-1);
        if (last?.role !== "assistant" || last.status === "streaming") {
          fail("invalid_input", "There is no finished reply at the end of this conversation to write again.");
        }
        const provider = (args.provider as string | null) ?? conversation.provider;
        const model = (args.model as string | null) ?? conversation.model ?? "qwen3:8b";
        if (provider === "anthropic") {
          const escalation = provider !== conversation.provider;
          const reason = `Cloud: ${model}, ${escalation ? "proposed after the local reply failed" : "chosen for this conversation"}, approved by you`;
          const list = messages.get(conversation.id) ?? [];
          const failed = list.pop();
          let body: string;
          try {
            body = consentGate(conversation, model, null, (args.exclude as string[] | undefined) ?? [], reason);
          } finally {
            if (failed) list.push(failed);
          }
          list.pop();
          return reply(conversation, null, args.onEvent as Channel<ChatEvent>, model, { provider: "anthropic", reason, body });
        }
        messages.get(conversation.id)?.pop();
        return reply(conversation, null, args.onEvent as Channel<ChatEvent>, model);
      }
      case "edit_message": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        if (held.has(conversation.id)) fail("busy", "A reply is still being written in this conversation.");
        const text = String(args.text);
        if (!text.trim()) fail("invalid_input", "Write a message first.");
        const list = messages.get(conversation.id) ?? [];
        const index = list.findIndex((m) => m.id === args.messageId && m.role === "user");
        if (index < 0) fail("invalid_input", "Only your own messages in this conversation can be edited and sent again.");
        const original = list[index] as Message;
        const model = conversation.model ?? "qwen3:8b";
        let body: string | undefined;
        if (conversation.provider === "anthropic") {
          const kept = list.slice(0, index);
          const removed = list.splice(index);
          try {
            body = consentGate(conversation, model, { text, titles: original.attachments.map((a) => a.title) }, (args.exclude as string[] | undefined) ?? [], `Cloud: ${model}, chosen for this conversation, approved by you`);
          } finally {
            list.splice(0, list.length, ...kept, ...removed);
          }
        } else {
          record("provider.send", "ollama", "allow", "ordinary");
        }
        list.splice(index);
        const user = message({ conversationId: conversation.id, role: "user", content: text, attachments: original.attachments });
        list.push(user);
        return conversation.provider === "anthropic"
          ? reply(conversation, user, args.onEvent as Channel<ChatEvent>, model, {
              provider: "anthropic",
              reason: `Cloud: ${model}, chosen for this conversation, approved by you`,
              body,
            })
          : reply(conversation, user, args.onEvent as Channel<ChatEvent>, model);
      }
      case "continue_reply": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        const last = messages.get(conversation.id)?.at(-1);
        if (last?.role !== "assistant" || last.status !== "complete" || !last.cutOff) {
          fail("invalid_input", "Only a reply that was cut off at the length limit can be continued.");
        }
        const model = conversation.model ?? "qwen3:8b";
        if (conversation.provider === "anthropic") {
          const reason = `Cloud: ${model}, chosen for this conversation, approved by you`;
          const body = consentGate(conversation, model, { text: CONTINUE_PROMPT, titles: [] }, (args.exclude as string[] | undefined) ?? [], reason);
          return reply(conversation, null, args.onEvent as Channel<ChatEvent>, model, { provider: "anthropic", reason, body }, last);
        }
        record("provider.send", "ollama", "allow", "ordinary");
        return reply(conversation, null, args.onEvent as Channel<ChatEvent>, model, undefined, last);
      }
      case "set_reply_length":
        replyLength = args.length as ReplyLength;
        record("settings.write", "chat.reply_length", "allow", "ordinary");
        return prefs();
      case "stop_reply": {
        const release = held.get(String(args.conversationId));
        release?.();
        return release !== undefined;
      }
      case "name_conversation": {
        // Like the core: only a conversation still titled after its first message.
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        const title = titles.shift();
        if (!title || conversation.title !== firstTitles.get(conversation.id)) return null;
        conversation.title = title;
        return { ...conversation };
      }
      case "rename_conversation": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        const title = String(args.title).trim();
        if (!title) fail("invalid_input", "A title needs at least one character and at most 200.");
        conversation.title = title;
        return { ...conversation };
      }
      case "set_conversation_model": {
        await options.modelChange;
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        conversation.model = String(args.model);
        conversation.provider = String(args.provider);
        if (conversation.provider === "ollama") defaultModel = conversation.model;
        return { ...conversation };
      }
      case "delete_conversation": {
        const id = String(args.conversationId);
        const conversation = conversations.get(id) ?? fail("not_found", "Gone.");
        authorize(
          "conversation.delete",
          id,
          `Delete the conversation “${conversation.title}” and all its messages. This cannot be undone.`,
        );
        conversations.delete(id);
        messages.delete(id);
        return null;
      }
      case "answer_approval": {
        const request =
          pending.get(String(args.requestId)) ?? fail("not_found", "This approval request is no longer open.");
        pending.delete(request.id);
        const answer = args.answer as ApprovalAnswer;
        if (answer.decision === "deny") {
          record(request.action, request.resource, "deny", "denied by user");
          return null;
        }
        if (answer.decision === "edit") {
          record(request.action, request.resource, "deny", "changed before sending");
          return null;
        }
        if (request.consent) {
          approvedBodies.add(request.consent.body);
          return null;
        }
        if (!request.choices.some((c) => c.scope === answer.scope)) {
          record(request.action, request.resource, "deny", `refused scope ${answer.scope}`);
          fail("invalid_input", "That choice is not available for this request.");
        }
        if (answer.scope === "once") {
          once.add(`${request.action}|${request.resource}`);
          return null;
        }
        const grant: Grant = {
          id: nextId(),
          subject: "user",
          action: request.action,
          label: STANDING_LABEL[request.action] ?? request.action,
          resource:
            request.action === "conversation.delete" || request.action === "note.delete" ? "*" : request.resource,
          scope: answer.scope,
          conversation: null,
          createdAt: now(),
          expiresAt: null,
        };
        grants.unshift(grant);
        record("permission.grant", `${grant.action} ${grant.resource}`, "allow", `always grant ${grant.id}`);
        return grant;
      }
      case "grants":
        return grants.map((g) => ({ ...g }));
      case "revoke_grant": {
        const index = grants.findIndex((g) => g.id === args.grantId);
        if (index < 0) fail("not_found", "There is no active permission with that id.");
        const [grant] = grants.splice(index, 1);
        record("permission.revoke", String(args.grantId), "allow", "ordinary");
        return grant;
      }
      case "audit_log": {
        const filter = args.filter as AuditFilter;
        const matching = audit
          .filter(
            (e) =>
              (!filter.action || e.action === filter.action) && (!filter.decision || e.decision === filter.decision),
          )
          .filter((e) => filter.beforeSeq === null || e.seq < filter.beforeSeq)
          .reverse();
        return {
          entries: matching.slice(0, 200),
          more: matching.length > 200,
          actions: [...new Set(audit.map((e) => e.action))].sort(),
        };
      }
      case "verify_audit_log":
        chain = { ...chain, rows: audit.length, checkedAt: now() };
        return chain;
      case "export_audit_log":
        authorize("data.export", "audit_log", "Save the whole audit log as a CSV file in OMNIA's data folder.");
        return { path: `${INFO.dataDir}\\exports\\audit-log.csv`, rows: audit.length };
      case "cloud_status":
        return cloudStatus();
      case "save_anthropic_key": {
        const key = String(args.key).trim();
        if (!key.startsWith("sk-ant-") || key.length < 20) {
          fail("invalid_input", "That does not look like an Anthropic API key. Keys start with sk-ant- and contain no spaces.");
        }
        keySaved = true;
        record("credential.write", "anthropic", "allow", "ordinary");
        return cloudStatus();
      }
      case "check_anthropic_key":
        record("provider.check", "anthropic", "allow", "ordinary");
        return keySaved
          ? { ok: true, errorCode: null, message: "Anthropic accepted the key." }
          : { ok: false, errorCode: "no_key", message: "No key saved." };
      case "remove_anthropic_key":
        keySaved = false;
        record("credential.write", "anthropic", "allow", "ordinary");
        return cloudStatus();
      case "set_spend_cap": {
        const cents = Number(args.cents);
        if (cents > capCents) {
          const key = `spend_cap.raise|cloud.monthly_cap|${String(cents)}`;
          if (!once.delete(key)) {
            const request: ApprovalRequest = {
              id: nextId(),
              subject: "user",
              action: "spend_cap.raise",
              resource: `cloud.monthly_cap|${String(cents)}`,
              conversation: null,
              tier: "critical",
              summary: `Raise the monthly spending cap for cloud models from $${(capCents / 100).toFixed(2)} to $${(cents / 100).toFixed(2)}.`,
              choices: [{ scope: "once", label: "Allow once" }],
            };
            pending.set(request.id, request);
            record("spend_cap.raise", "cloud.monthly_cap", "ask", "approval requested");
            throw { code: "approval_required", message: "This needs your approval first.", approval: request } satisfies ApiError;
          }
          record("spend_cap.raise", "cloud.monthly_cap", "allow", "approved once");
        } else {
          record("settings.write", "cloud.monthly_cap_cents", "allow", "ordinary");
        }
        capCents = cents;
        return cloudStatus();
      }
      case "cloud_usage":
        return { budget: budget(), requestsThisMonth: usage.length, recent: usage.map((u) => ({ ...u })) };

      case "folders":
        return [...folders.values()].map(folderView).sort((a, b) => a.name.localeCompare(b.name));
      case "create_folder": {
        const name = String(args.name).trim();
        const parentId = (args.parentId as string | null | undefined) ?? null;
        if ([...folders.values()].some((f) => f.parentId === parentId && f.name.toLowerCase() === name.toLowerCase())) {
          fail("invalid_input", "There is already a folder with that name here.");
        }
        const folder: Folder = { id: nextId(), parentId, name, createdAt: now(), notes: 0, folders: 0 };
        folders.set(folder.id, folder);
        return folderView(folder);
      }
      case "rename_folder": {
        const folder = folders.get(String(args.folderId)) ?? fail("not_found", "This folder no longer exists.");
        folder.name = String(args.name).trim();
        return folderView(folder);
      }
      case "delete_folder": {
        const folder = folders.get(String(args.folderId)) ?? fail("not_found", "This folder no longer exists.");
        const view = folderView(folder);
        if (view.notes > 0 || view.folders > 0) fail("invalid_input", "The folder is not empty. Move or delete what it holds first.");
        for (const n of trashed()) if (n.folderId === folder.id) n.folderId = null;
        record("folder.delete", folder.id, "allow", "ordinary");
        folders.delete(folder.id);
        return null;
      }
      case "notes":
        return live().map(summary).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
      case "note":
        return { ...(notes.get(String(args.noteId)) ?? fail("not_found", "This note no longer exists.")) };
      case "create_note": {
        const created = note({ title: String(args.title).trim() || "Untitled", folderId: (args.folderId as string | null) ?? null });
        notes.set(created.id, created);
        versions.set(created.id, [{ id: nextId(), noteId: created.id, revision: 1, title: created.title, body: "", savedAt: created.updatedAt }]);
        return { ...created };
      }
      case "save_note":
        return writeNote(String(args.noteId), Number(args.baseRevision), String(args.title), String(args.body));
      case "move_note": {
        const found = notes.get(String(args.noteId)) ?? fail("not_found", "This note no longer exists.");
        found.folderId = (args.folderId as string | null) ?? null;
        return { ...found };
      }
      case "delete_note": {
        const id = String(args.noteId);
        const found = notes.get(id) ?? fail("not_found", "This note no longer exists.");
        if (found.trashedAt === null) fail("invalid_input", "Move the note to the trash before deleting it.");
        authorize("note.delete", id, `Delete the note “${found.title}” and its whole history. This cannot be undone.`);
        notes.delete(id);
        versions.delete(id);
        return null;
      }
      case "note_history":
        return (versions.get(String(args.noteId)) ?? []).map((v) => ({
          id: v.id,
          revision: v.revision,
          title: v.title,
          startedAt: v.savedAt,
          savedAt: v.savedAt,
          chars: v.body.length,
        }));
      case "note_version": {
        const version =
          [...versions.values()].flat().find((v) => v.id === args.versionId) ??
          fail("not_found", "This version of the note no longer exists.");
        return { ...version };
      }
      case "restore_note_version": {
        const version =
          (versions.get(String(args.noteId)) ?? []).find((v) => v.id === args.versionId) ??
          fail("not_found", "This version of the note no longer exists.");
        return writeNote(String(args.noteId), Number(args.baseRevision), version.title, version.body);
      }
      case "search_notes": {
        const words = String(args.query).toLowerCase().split(/\s+/).filter(Boolean);
        if (words.length === 0) return [];
        return live()
          .filter((n) => words.every((w) => `${n.title} ${n.body}`.toLowerCase().includes(w)))
          .map((n) => ({ note: summary(n), snippet: n.body.replace(/[#*`>]/g, "").trim().slice(0, 180) }));
      }
      case "search_index_status":
      case "rebuild_search_index":
        return { notes: live().length, indexed: live().length, inStep: true };
      case "export_note": {
        const found = notes.get(String(args.noteId)) ?? fail("not_found", "This note no longer exists.");
        authorize("data.export", "notes", `Save the note “${found.title}” as a Markdown file in OMNIA's data folder.`);
        return { path: `${INFO.dataDir}\\exports\\${found.title}.md`, notes: 1 };
      }
      case "export_notes": {
        const folderId = (args.folderId as string | null | undefined) ?? null;
        const inside = (id: string | null): boolean => {
          if (folderId === null) return true;
          for (let at = id; at !== null; at = folders.get(at)?.parentId ?? null) if (at === folderId) return true;
          return false;
        };
        const count = live().filter((n) => inside(n.folderId)).length;
        authorize("data.export", "notes", "Save notes as Markdown files in a new folder in OMNIA's data folder.");
        return { path: `${INFO.dataDir}\\exports\\notes-2026-12-09`, notes: count };
      }
      case "trashed_notes":
        return trashed()
          .map(summary)
          .sort((a, b) => (b.trashedAt ?? "").localeCompare(a.trashedAt ?? ""));
      case "trash_note": {
        const found = notes.get(String(args.noteId)) ?? fail("not_found", "This note no longer exists.");
        found.trashedAt = now();
        return { ...found };
      }
      case "restore_note": {
        const found = notes.get(String(args.noteId)) ?? fail("not_found", "This note no longer exists.");
        if (found.folderId !== null && !folders.has(found.folderId)) found.folderId = null;
        found.trashedAt = null;
        return { ...found };
      }
      case "empty_trash": {
        const gone = trashed();
        if (gone.length === 0) return 0;
        authorize("note.delete", "trash", `Delete the ${String(gone.length)} notes in the trash and their history. This cannot be undone.`);
        for (const n of gone) {
          notes.delete(n.id);
          versions.delete(n.id);
        }
        return gone.length;
      }
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  });

  return {
    calls,
    script: (s: ReplyScript) => scripts.push(s),
    /** The title the model gives the next conversation it names. */
    nameNext: (title: string) => titles.push(title),
    setStatus: (s: OllamaStatus) => {
      status = s;
    },
    messagesOf: (id: string) => messages.get(id) ?? [],
    conversationIds: () => [...conversations.keys()],
    audit: () => audit.map((e) => ({ ...e })),
    grants: () => grants.map((g) => ({ ...g })),
    /** Cloud request bodies that were actually "sent", in order. */
    sentBodies: () => [...sentBodies],
    /** Notes as the core holds them now. */
    notes: () => [...notes.values()].map((n) => ({ ...n })),
    /** Saves a note as if from another window. */
    saveElsewhere: (id: string, body: string) => {
      const current = notes.get(id);
      if (current) writeNote(id, current.revision, current.title, body);
    },
    spentNano: () => spentNano,
  };
}
/* eslint-enable @typescript-eslint/only-throw-error */
