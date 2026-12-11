import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import {
  api,
  toUiError,
  type ChatEvent,
  type Conversation,
  type Message,
  type ModelChoice,
  type Note,
  type OllamaStatus,
  type UiError,
} from "../api/client";
import { useApproval } from "../permissions/ApprovalProvider";
import type { CloudCheck } from "../shell/cloud";
import type { OllamaCheck } from "../shell/ollama";
import { Composer, type NoteRef } from "./Composer";
import { ConversationHeader } from "./ConversationHeader";
import { ConversationList } from "./ConversationList";
import { FindBar } from "./FindBar";
import { OllamaNotice } from "./OllamaNotice";
import { Transcript } from "./Transcript";

interface Props {
  ollama: OllamaCheck;
  cloud: CloudCheck;
  /** The local model new conversations start with. */
  defaultModel: string | null;
  onModelUsed: (model: string) => void;
  onOpenSettings: () => void;
  /** Opens a note in the Notes section. */
  onOpenNote: (noteId: string) => void;
  /** A note the Notes section asked to attach to the next message. */
  incomingNote?: { note: NoteRef; seq: number } | null;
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

export function ChatSection({
  ollama,
  cloud,
  defaultModel,
  onModelUsed,
  onOpenSettings,
  onOpenNote,
  incomingNote = null,
  focusOnMount,
}: Props) {
  const withApproval = useApproval();
  const [conversations, setConversations] = useState<Conversation[]>([]);
  const [query, setQuery] = useState("");
  /** null = a new, unsaved conversation. */
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [messages, setMessages] = useState<Message[]>([]);
  /** The model picked for the new conversation, if the user picked one. */
  const [draftChoice, setDraftChoice] = useState<ModelChoice | null>(null);
  const [error, setError] = useState<UiError | null>(null);
  const [busyIds, setBusyIds] = useState<ReadonlySet<string>>(new Set());
  const [draftSending, setDraftSending] = useState(false);
  /** Replies saved as notes in this session, by message id. */
  const [savedNotes, setSavedNotes] = useState<ReadonlyMap<string, Note>>(new Map());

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
  const cloudModels = cloud.status?.models ?? [];
  // A new conversation starts with the user's pick, else the last local
  // model used if it is still installed, else the first installed one.
  // Cloud is never the default: it is always the user's explicit choice.
  const draftLocal = defaultModel && models.includes(defaultModel) ? defaultModel : (models[0] ?? null);
  const draft: ModelChoice | null =
    draftChoice && (draftChoice.provider === "anthropic" || models.includes(draftChoice.model))
      ? draftChoice
      : draftLocal
        ? { provider: "ollama", model: draftLocal }
        : null;
  const choice: ModelChoice | null = selected
    ? selected.model
      ? { provider: selected.provider === "anthropic" ? "anthropic" : "ollama", model: selected.model }
      : null
    : draft;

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

  /**
   * Handles the events of one reply. `fromDraft` is true for a new
   * conversation; `editedId` is the message an edit replaces, which goes
   * from the view with everything after it.
   */
  const eventHandler = useCallback(
    (fromDraft: boolean, editedId: string | null = null) => {
      let reply: LiveReply | null = null;
      return (event: ChatEvent) => {
        if (event.kind === "started") {
          const { conversation, user, reply: started } = event;
          // A continued reply starts with the text it already has.
          reply = {
            conversationId: conversation.id,
            replyId: started.id,
            content: started.content,
            thinking: started.thinking ?? "",
          };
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
              // Continuing: the reply is already there and grows in place.
              if (prev.some((m) => m.id === started.id)) return prev.map((m) => (m.id === started.id ? started : m));
              const cut = editedId === null ? -1 : prev.findIndex((m) => m.id === editedId);
              // An edit replaces its message and everything after it; a
              // retry or regenerate replaces the reply at the end.
              const kept =
                cut >= 0
                  ? prev.slice(0, cut)
                  : user
                    ? prev
                    : prev.filter((m, i) => !(i === prev.length - 1 && m.role === "assistant"));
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

  /**
   * The model titles a new conversation after its first reply. Quietly:
   * when it cannot, the title from the first message stays.
   */
  function nameConversation(conversationId: string) {
    api
      .nameConversation(conversationId)
      .then((named) => {
        if (named) setConversations((prev) => prev.map((c) => (c.id === named.id ? named : c)));
      })
      .catch(() => undefined);
  }

  async function send(text: string, notes: NoteRef[]): Promise<boolean> {
    if (!choice) return false;
    setError(null);
    const conversationId = selectedId;
    if (conversationId === null) setDraftSending(true);
    const noteIds = notes.map((n) => n.id);
    try {
      const run = (exclude: string[]) =>
        api.sendMessage(conversationId, choice, text, noteIds, exclude, eventHandler(conversationId === null));
      // A cloud message shows the consent screen first; local ones never ask.
      const pending = choice.provider === "anthropic" ? withApproval(run) : run([]);
      if (choice.provider === "ollama") onModelUsed(choice.model);
      const final = await pending;
      if (final === null) return false; // denied: nothing was sent or saved
      settle(final);
      if (conversationId === null && choice.provider === "ollama" && final.status === "complete") {
        nameConversation(final.conversationId);
      }
      return true;
    } catch (e) {
      setError(toUiError(e));
      return false;
    } finally {
      if (conversationId === null) setDraftSending(false);
      if (choice.provider === "anthropic") cloud.refresh();
      reloadList(query);
    }
  }

  /** Retries the failed last reply, with the conversation's model or `other` once. */
  async function retry(other: ModelChoice | null) {
    if (!selectedId) return;
    setError(null);
    const toCloud = (other ?? choice)?.provider === "anthropic";
    try {
      const run = (exclude: string[]) => api.retryReply(selectedId, other, exclude, eventHandler(false));
      const final = toCloud ? await withApproval(run) : await run([]);
      if (final) settle(final);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      if (toCloud) cloud.refresh();
    }
  }

  /** Continues the last reply, cut off at its length limit. */
  async function continueReply() {
    if (!selectedId) return;
    setError(null);
    const toCloud = choice?.provider === "anthropic";
    try {
      const run = (exclude: string[]) => api.continueReply(selectedId, exclude, eventHandler(false));
      const final = toCloud ? await withApproval(run) : await run([]);
      if (final) settle(final);
    } catch (e) {
      setError(toUiError(e));
    } finally {
      if (toCloud) cloud.refresh();
    }
  }

  /** Sends one of the user's messages again with new text. Resolves false if nothing was sent. */
  async function editMessage(message: Message, text: string): Promise<boolean> {
    if (!selectedId) return false;
    setError(null);
    const toCloud = choice?.provider === "anthropic";
    try {
      const run = (exclude: string[]) =>
        api.editMessage(selectedId, message.id, text, exclude, eventHandler(false, message.id));
      const final = toCloud ? await withApproval(run) : await run([]);
      if (final === null) return false; // denied: nothing changed
      settle(final);
      return true;
    } catch (e) {
      setError(toUiError(e));
      return false;
    } finally {
      if (toCloud) cloud.refresh();
      reloadList(query);
    }
  }

  // The transcript's turns are memoized, so they get stable callbacks that
  // call the latest version of each action.
  const actions = useRef({ editMessage, retry, continueReply });
  useLayoutEffect(() => {
    actions.current = { editMessage, retry, continueReply };
  });
  const onEdit = useCallback((message: Message, text: string) => actions.current.editMessage(message, text), []);
  const onRegenerate = useCallback(() => void actions.current.retry(null), []);
  const onContinue = useCallback(() => void actions.current.continueReply(), []);

  // Stable, so streaming text does not re-render every turn.
  const saveAsNote = useCallback((message: Message) => {
    setError(null);
    api.saveReplyAsNote(message.id, null).then(
      (note) => {
        setSavedNotes((prev) => new Map(prev).set(message.id, note));
      },
      (e: unknown) => {
        setError(toUiError(e));
      },
    );
  }, []);

  function stop() {
    if (!selectedId) return;
    api.stopReply(selectedId).catch((e: unknown) => {
      setError(toUiError(e));
    });
  }

  // ---- Conversation actions ----------------------------------------------

  /**
   * Ctrl+F: the conversation the find bar was opened in (it closes when
   * another one opens), and a count that makes each press open it afresh.
   */
  const [finding, setFinding] = useState<{ conversationId: string; press: number } | null>(null);
  const main = useRef<HTMLElement>(null);
  const closeFind = useCallback(() => {
    setFinding(null);
  }, []);

  const startNew = useCallback(() => {
    openConversation(null);
  }, [openConversation]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
      const key = event.key.toLowerCase();
      if (key === "n") {
        event.preventDefault();
        startNew();
      } else if (key === "f") {
        // Ours, not the web view's own find: it would also search the sidebar.
        event.preventDefault();
        const conversationId = selectedRef.current;
        if (conversationId) setFinding((f) => ({ conversationId, press: (f?.press ?? 0) + 1 }));
      }
    }
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
    };
  }, [startNew]);

  async function chooseModel(next: ModelChoice) {
    setError(null);
    if (!selected) {
      setDraftChoice(next);
      return;
    }
    // Show the new model at once, so a message sent before the core answers
    // goes to the model the picker shows; put the old one back on failure.
    const before = selected;
    const apply = (c: Conversation) => {
      setConversations((prev) => prev.map((p) => (p.id === c.id ? c : p)));
    };
    apply({ ...before, provider: next.provider, model: next.model });
    try {
      apply(await api.setConversationModel(before.id, next));
      if (next.provider === "ollama") onModelUsed(next.model);
    } catch (e) {
      apply(before);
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
  const blockedReason =
    choice?.provider === "anthropic"
      ? cloudBlockedReason(cloud.status)
      : sendBlockedReason(ollama.status, choice?.model ?? null);
  const lastReply = messages.at(-1);
  const canRetry =
    !busy && lastReply?.role === "assistant" && (lastReply.status === "failed" || lastReply.status === "interrupted");
  // "Try with Claude": only a proposal, after a local reply failed, and only
  // when cloud models can be used. The conversation itself stays local.
  const escalationModel = cloud.status?.available ? cloud.status.escalationModel : null;
  const escalation: ModelChoice | null =
    canRetry && lastReply.provider !== "anthropic" && choice?.provider !== "anthropic" && escalationModel
      ? { provider: "anthropic", model: escalationModel }
      : null;
  const escalationLabel = cloudModels.find((m) => m.id === escalation?.model)?.label ?? "Claude";
  const cloudCost = messages.reduce((sum, m) => sum + (m.usage?.costNanoUsd ?? 0), 0);
  const cloudLabel = cloudModels.find((m) => m.id === choice?.model)?.label ?? choice?.model;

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
      <section className="chat-main" aria-labelledby="section-heading" ref={main}>
        <ConversationHeader
          key={selectedId ?? "new"}
          conversation={selected}
          choice={choice}
          models={models}
          cloud={cloud.status}
          cloudCost={cloudCost}
          busy={busy}
          onModel={(m) => void chooseModel(m)}
          onRename={rename}
          onDelete={() => void remove()}
          headingRef={heading}
        />
        {finding?.conversationId === selectedId && messages.length > 0 && (
          <FindBar key={finding.press} root={main} content={messages} onClose={closeFind} />
        )}
        {error && (
          <p className="notice-error chat-error" role="alert">
            {error.message}
          </p>
        )}
        {choice?.provider !== "anthropic" &&
          ollama.status &&
          (ollama.status.state !== "ready" || ollama.status.models.length === 0) && <OllamaNotice check={ollama} />}
        {choice?.provider === "anthropic" && blockedReason !== null && (
          <div className="notice-error chat-error" role="note">
            <p>{blockedReason}</p>
            <button type="button" className="button" onClick={onOpenSettings}>
              Open Settings
            </button>
          </div>
        )}
        {messages.length > 0 ? (
          <Transcript
            messages={messages}
            onRetry={() => void retry(null)}
            canRetry={canRetry}
            escalation={
              escalation
                ? {
                    label: escalationLabel,
                    run: () => void retry(escalation),
                  }
                : null
            }
            onOpenSettings={onOpenSettings}
            onOpenNote={onOpenNote}
            savedNotes={savedNotes}
            onSaveAsNote={saveAsNote}
            onRegenerate={onRegenerate}
            onContinue={onContinue}
            onEdit={onEdit}
            idle={!busy}
            blockedReason={blockedReason}
          />
        ) : (
          <div className="transcript transcript-empty">
            {blockedReason === null && choice?.provider === "ollama" && (
              <p className="hint">
                Replies come from {choice.model}, running on this PC through Ollama. Nothing you write here leaves
                this computer.
              </p>
            )}
            {blockedReason === null && choice?.provider === "anthropic" && (
              <p className="hint">
                Replies come from {cloudLabel}, at Anthropic, outside this PC. Before each message OMNIA shows exactly
                what would be sent and what it may cost, and sends nothing until you allow it.
              </p>
            )}
          </div>
        )}
        <Composer busy={busy} blockedReason={blockedReason} onSend={send} onStop={stop} incoming={incomingNote} />
      </section>
    </div>
  );
}

function cloudBlockedReason(status: CloudCheck["status"]): string | null {
  if (status === null) return "Checking cloud models…";
  return status.available ? null : (status.unavailableReason ?? "Cloud models are not available.");
}

function sendBlockedReason(status: OllamaStatus | null, model: string | null): string | null {
  if (status === null) return "Looking for Ollama…";
  if (status.state !== "ready") return "Ollama is not available";
  if (status.models.length === 0) return "No models installed in Ollama";
  if (!model) return "Pick a model first";
  return null;
}
