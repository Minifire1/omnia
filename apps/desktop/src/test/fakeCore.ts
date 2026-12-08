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
  ChatEvent,
  Conversation,
  Message,
  OllamaStatus,
  ThemePreference,
} from "../api/client";

export const INFO: AppInfo = {
  apiVersion: 2,
  appVersion: "0.2.0",
  schemaVersion: 2,
  dataDir: "C:\\Users\\test\\AppData\\Local\\OMNIA",
  logsDir: "C:\\Users\\test\\AppData\\Local\\OMNIA\\logs",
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
  status?: OllamaStatus;
  defaultModel?: string | null;
  conversations?: { conversation: Conversation; messages: Message[] }[];
}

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
        return INFO;
      case "preferences":
        return prefs();
      case "set_theme":
        if (options.setThemeError) throw options.setThemeError;
        theme = args.theme as ThemePreference;
        return prefs();
      case "set_ollama_url": {
        const url = String(args.url);
        if (!/^(https?:\/\/)?(127\.|localhost|\[::1\])/.test(url)) {
          fail("not_local", `${url} is not on this PC.`);
        }
        ollamaUrl = url.includes("://") ? url : `http://${url}`;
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
      case "delete_conversation":
        if (!conversations.delete(String(args.conversationId))) fail("not_found", "Gone.");
        messages.delete(String(args.conversationId));
        return null;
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
  };
}
/* eslint-enable @typescript-eslint/only-throw-error */
