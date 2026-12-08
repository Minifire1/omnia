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
  Grant,
  Conversation,
  Message,
  OllamaStatus,
  ThemePreference,
} from "../api/client";

export const INFO: AppInfo = {
  apiVersion: 3,
  appVersion: "0.3.1",
  schemaVersion: 3,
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
  | { kind: "fail"; code: string; message: string; content?: string };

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
}

/** Choice labels as crates/api writes them. */
const ALWAYS_LABEL: Record<string, string> = {
  "conversation.delete": "Always allow deleting conversations",
  "data.export": "Always allow this export",
};
const STANDING_LABEL: Record<string, string> = {
  "conversation.delete": "Delete conversations",
  "data.export": "Export data",
};

let counter = 0;
const nextId = () => `id-${String(++counter).padStart(4, "0")}`;
const now = () => new Date().toISOString();

export function message(partial: Partial<Message> & Pick<Message, "conversationId" | "role" | "content">): Message {
  return {
    id: nextId(),
    thinking: null,
    model: partial.role === "assistant" ? "qwen3:8b" : null,
    status: "complete",
    errorCode: null,
    errorMessage: null,
    evalCount: null,
    evalDurationMs: null,
    createdAt: now(),
    ...partial,
  };
}

export function fakeCore(options: Options = {}) {
  let theme: ThemePreference = "system";
  let ollamaUrl = "http://127.0.0.1:11434";
  let defaultModel = options.defaultModel ?? null;
  let status = options.status ?? readyStatus();
  const conversations = new Map<string, Conversation>();
  const messages = new Map<string, Message[]>();
  for (const { conversation, messages: list } of options.conversations ?? []) {
    conversations.set(conversation.id, conversation);
    messages.set(conversation.id, list);
  }
  const scripts: ReplyScript[] = [];
  const calls: { cmd: string; args: Record<string, unknown> }[] = [];
  const held = new Map<string, () => void>();

  // ---- Permissions and audit, as crates/security decides them ----
  let chain: AuditChain = options.auditChain ?? INFO.auditChain;
  const grants: Grant[] = [...(options.grants ?? [])];
  const pending = new Map<string, ApprovalRequest>();
  const once = new Set<string>();
  const audit: AuditEntry[] = [];
  const record = (action: string, resource: string, decision: "allow" | "deny", reason: string) => {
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

  const prefs = () => ({ theme, ollamaUrl, defaultModel });
  const fail = (code: ApiError["code"], msg: string): never => {
    throw { code, message: msg } satisfies ApiError;
  };

  async function reply(conversation: Conversation, user: Message | null, onEvent: Channel<ChatEvent>, model: string) {
    const emit = (event: ChatEvent) => {
      onEvent.onmessage(event);
    };
    const list = messages.get(conversation.id) ?? [];
    const draft = message({ conversationId: conversation.id, role: "assistant", content: "", model, status: "streaming" });
    list.push(draft);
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
        final = { ...draft, content: script.content.join(""), status: "stopped" };
      } else {
        final = {
          ...draft,
          content: script.content.join(""),
          thinking,
          status: "complete",
          evalCount: 42,
          evalDurationMs: 1000,
        };
      }
    }
    list[list.length - 1] = final;
    return final;
  }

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
        if (!text.trim()) fail("invalid_input", "Write a message first.");
        let conversation: Conversation;
        if (args.conversationId === null) {
          conversation = {
            id: nextId(),
            title: (text.split("\n")[0] ?? text).trim(),
            model,
            createdAt: now(),
            updatedAt: now(),
          };
          conversations.set(conversation.id, conversation);
          messages.set(conversation.id, []);
        } else {
          conversation = conversations.get(args.conversationId as string) ?? fail("not_found", "Gone.");
          conversation.model = model;
        }
        if (held.has(conversation.id)) fail("busy", "A reply is still being written in this conversation.");
        record("provider.send", "ollama", "allow", "ordinary");
        const user = message({ conversationId: conversation.id, role: "user", content: text });
        messages.get(conversation.id)?.push(user);
        defaultModel = model;
        return reply(conversation, user, args.onEvent as Channel<ChatEvent>, model);
      }
      case "retry_reply": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        messages.get(conversation.id)?.pop();
        return reply(conversation, null, args.onEvent as Channel<ChatEvent>, conversation.model ?? "qwen3:8b");
      }
      case "stop_reply": {
        const release = held.get(String(args.conversationId));
        release?.();
        return release !== undefined;
      }
      case "rename_conversation": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        const title = String(args.title).trim();
        if (!title) fail("invalid_input", "A title needs at least one character and at most 200.");
        conversation.title = title;
        return { ...conversation };
      }
      case "set_conversation_model": {
        const conversation = conversations.get(String(args.conversationId)) ?? fail("not_found", "Gone.");
        conversation.model = String(args.model);
        defaultModel = conversation.model;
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
          resource: request.action === "conversation.delete" ? "*" : request.resource,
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
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  });

  return {
    calls,
    script: (s: ReplyScript) => scripts.push(s),
    setStatus: (s: OllamaStatus) => {
      status = s;
    },
    messagesOf: (id: string) => messages.get(id) ?? [],
    conversationIds: () => [...conversations.keys()],
    audit: () => audit.map((e) => ({ ...e })),
    grants: () => grants.map((g) => ({ ...g })),
  };
}
/* eslint-enable @typescript-eslint/only-throw-error */
