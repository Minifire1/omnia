import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import {
  api,
  toUiError,
  type ChatEvent,
  type Conversation,
  type Message,
  type OllamaStatus,
  type UiError,
} from "../api/client";
import { useApproval } from "../permissions/ApprovalProvider";
import type { OllamaCheck } from "../shell/ollama";
import { Composer } from "./Composer";
import { ConversationHeader } from "./ConversationHeader";
import { ConversationList } from "./ConversationList";
import { OllamaNotice } from "./OllamaNotice";
import { Transcript } from "./Transcript";

interface Props {
  ollama: OllamaCheck;
  defaultModel: string | null;
  onModelUsed: (model: string) => void;
  focusOnMount: boolean;
}

/** Text received so far for a reply that is still being written. */
interface LiveReply {
  conversationId: string;
  replyId: string;
  content: string;
  thinking: string;
}

const SEARCH_DELAY_MS = 150;

export function ChatSection({ ollama, defaultModel, onModelUsed, focusOnMount }: Props) {
  const withApproval = useApproval();
  const [conversations, setConversations] = useState<Conversation[]>([]);
  const [query, setQuery] = useState("");
  /** null = a new, unsaved conversation. */
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [messages, setMessages] = useState<Message[]>([]);
  /** The model picked for the new conversation, if the user picked one. */
  const [draftChoice, setDraftChoice] = useState<string | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [busyIds, setBusyIds] = useState<ReadonlySet<string>>(new Set());
  const [draftSending, setDraftSending] = useState(false);

  // Refs let stream callbacks, which outlive renders, see the current view.
  const selectedRef = useRef<string | null>(null);
  useLayoutEffect(() => {
    selectedRef.current = selectedId;
  }, [selectedId]);
  const loadRequest = useRef(0);
  const live = useRef(new Map<string, LiveReply>()); // by reply id
  const flushScheduled = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);

  // Opened by keyboard shortcut: move focus to the heading so it is announced.
  // Only on mount; the header re-mounts when the conversation changes.
  const focusRequested = useRef(focusOnMount);
  useEffect(() => {
    if (focusRequested.current) heading.current?.focus();
    focusRequested.current = false;
  }, []);

  const selected = conversations.find((c) => c.id === selectedId) ?? null;
  const models = useMemo(() => ollama.status?.models.map((m) => m.name) ?? [], [ollama.status]);
  // A new conversation starts with the user's pick, else the last model
  // used if it is still installed, else the first installed one.
  const draftModel =
    draftChoice && models.includes(draftChoice)
      ? draftChoice
      : defaultModel && models.includes(defaultModel)
        ? defaultModel
        : (models[0] ?? null);
  const model = selected ? selected.model : draftModel;

  // ---- Loading -----------------------------------------------------------

  const reloadList = useCallback((q: string) => {
    api
      .conversations(q)
      .then(setConversations)
      .catch((e: unknown) => {
        setError(toUiError(e));
      });
  }, []);

  useEffect(() => {
    const timer = setTimeout(() => {
      reloadList(query);
    }, query ? SEARCH_DELAY_MS : 0);
    return () => {
      clearTimeout(timer);
    };
  }, [query, reloadList]);

  /** Shows live text on replies that are still streaming. */
  const withLiveText = useCallback(
    (list: Message[]) =>
      list.map((m) => {
        const reply = live.current.get(m.id);
        return reply ? { ...m, content: reply.content, thinking: reply.thinking || null } : m;
      }),
    [],
  );

  const openConversation = useCallback(
    (id: string | null) => {
      setError(null);
      setSelectedId(id);
      const request = ++loadRequest.current;
      if (id === null) {
        setMessages([]);
        return;
      }
      api
        .messages(id)
        .then((list) => {
          if (request === loadRequest.current) setMessages(withLiveText(list));
        })
        .catch((e: unknown) => {
          if (request === loadRequest.current) setError(toUiError(e));
        });
    },
    [withLiveText],
  );

  // ---- Streaming ---------------------------------------------------------

  const flush = useCallback(() => {
    flushScheduled.current = false;
    setMessages(withLiveText);
  }, [withLiveText]);

  /** Coalesces token updates into at most one render per frame. */
  const scheduleFlush = useCallback(() => {
    if (flushScheduled.current) return;
    flushScheduled.current = true;
    requestAnimationFrame(flush);
  }, [flush]);

  const setBusy = useCallback((conversationId: string, busy: boolean) => {
    setBusyIds((prev) => {
      const next = new Set(prev);
      if (busy) next.add(conversationId);
      else next.delete(conversationId);
      return next;
    });
  }, []);

  /** Handles the events of one reply. `fromDraft` is true for a new conversation. */
  const eventHandler = useCallback(
    (fromDraft: boolean) => {
      let reply: LiveReply | null = null;
      return (event: ChatEvent) => {
        if (event.kind === "started") {
          const { conversation, user, reply: started } = event;
          reply = { conversationId: conversation.id, replyId: started.id, content: "", thinking: "" };
          live.current.set(started.id, reply);
          setBusy(conversation.id, true);
          setConversations((prev) => [conversation, ...prev.filter((c) => c.id !== conversation.id)]);
          const viewing = selectedRef.current === conversation.id || (fromDraft && selectedRef.current === null);
          if (viewing) {
            if (fromDraft) {
              selectedRef.current = conversation.id;
              // Any load still in flight was for the draft view.
              loadRequest.current++;
              setSelectedId(conversation.id);
            }
            setMessages((prev) => {
              // A retry replaces the failed reply at the end.
              const kept = user ? prev : prev.filter((m, i) => !(i === prev.length - 1 && m.role === "assistant"));
              return [...kept, ...(user ? [user] : []), started];
            });
          }
          return;
        }
        if (!reply) return;
        if (event.kind === "thinking") reply.thinking += event.text;
        else reply.content += event.text;
        scheduleFlush();
      };
    },
    [scheduleFlush, setBusy],
  );

  /** Shows the reply's final state, and forgets its live text. */
  const settle = useCallback(
    (final: Message) => {
      live.current.delete(final.id);
      setBusy(final.conversationId, false);
      setMessages((prev) => prev.map((m) => (m.id === final.id ? final : m)));
    },
    [setBusy],
  );

  async function send(text: string): Promise<boolean> {
    if (!model) return false;
    setError(null);
    const conversationId = selectedId;
    if (conversationId === null) setDraftSending(true);
    try {
      const pending = api.sendMessage(conversationId, model, text, eventHandler(conversationId === null));
      onModelUsed(model);
      settle(await pending);
      return true;
    } catch (e) {
      setError(toUiError(e));
      return false;
    } finally {
      if (conversationId === null) setDraftSending(false);
      reloadList(query);
    }
  }

  async function retry() {
    if (!selectedId) return;
    setError(null);
    try {
      settle(await api.retryReply(selectedId, eventHandler(false)));
    } catch (e) {
      setError(toUiError(e));
    }
  }

  function stop() {
    if (!selectedId) return;
    api.stopReply(selectedId).catch((e: unknown) => {
      setError(toUiError(e));
    });
  }

  // ---- Conversation actions ----------------------------------------------

  const startNew = useCallback(() => {
    openConversation(null);
  }, [openConversation]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        startNew();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
    };
  }, [startNew]);

  async function chooseModel(next: string) {
    setError(null);
    if (!selected) {
      setDraftChoice(next);
      return;
    }
    try {
      const updated = await api.setConversationModel(selected.id, next);
      setConversations((prev) => prev.map((c) => (c.id === updated.id ? updated : c)));
      onModelUsed(next);
    } catch (e) {
      setError(toUiError(e));
    }
  }

  async function rename(title: string): Promise<boolean> {
    if (!selected) return false;
    try {
      const updated = await api.renameConversation(selected.id, title);
      setConversations((prev) => prev.map((c) => (c.id === updated.id ? updated : c)));
      setError(null);
      return true;
    } catch (e) {
      setError(toUiError(e));
      return false;
    }
  }

  async function remove() {
    if (!selected) return;
    try {
      // The core asks first unless a standing permission covers it.
      const deleted = await withApproval(async () => {
        await api.deleteConversation(selected.id);
        return true;
      });
      if (deleted === null) return; // denied: nothing changed
      setConversations((prev) => prev.filter((c) => c.id !== selected.id));
      openConversation(null);
    } catch (e) {
      setError(toUiError(e));
    }
  }

  // ---- Render ------------------------------------------------------------

  const busy = selectedId === null ? draftSending : busyIds.has(selectedId);
  const blockedReason = sendBlockedReason(ollama.status, model);
  const lastReply = messages.at(-1);
  const canRetry =
    !busy && lastReply?.role === "assistant" && (lastReply.status === "failed" || lastReply.status === "interrupted");

  return (
    <div className="chat">
      <ConversationList
        conversations={conversations}
        query={query}
        onQuery={setQuery}
        selectedId={selectedId}
        onSelect={openConversation}
        onNew={startNew}
        busyIds={busyIds}
      />
      <section className="chat-main" aria-labelledby="section-heading">
        <ConversationHeader
          key={selectedId ?? "new"}
          conversation={selected}
          model={model}
          models={models}
          busy={busy}
          onModel={(m) => void chooseModel(m)}
          onRename={rename}
          onDelete={() => void remove()}
          headingRef={heading}
        />
        {error && (
          <p className="notice-error chat-error" role="alert">
            {error.message}
          </p>
        )}
        {ollama.status && (ollama.status.state !== "ready" || ollama.status.models.length === 0) && (
          <OllamaNotice check={ollama} />
        )}
        {messages.length > 0 ? (
          <Transcript messages={messages} onRetry={() => void retry()} canRetry={canRetry} />
        ) : (
          <div className="transcript transcript-empty">
            {blockedReason === null && model && (
              <p className="hint">
                Replies come from {model}, running on this PC through Ollama. Nothing you write here leaves this
                computer.
              </p>
            )}
          </div>
        )}
        <Composer
          busy={busy}
          blockedReason={blockedReason}
          onSend={send}
          onStop={stop}
        />
      </section>
    </div>
  );
}

function sendBlockedReason(status: OllamaStatus | null, model: string | null): string | null {
  if (status === null) return "Looking for Ollama…";
  if (status.state !== "ready") return "Ollama is not available";
  if (status.models.length === 0) return "No models installed in Ollama";
  if (!model) return "Pick a model first";
  return null;
}
