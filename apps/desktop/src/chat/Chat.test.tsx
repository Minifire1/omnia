import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { App } from "../App";
import { fakeCore, message, readyStatus, UNREACHABLE } from "../test/fakeCore";

async function openApp() {
  const user = userEvent.setup();
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "New conversation" });
  return user;
}

function transcript() {
  return within(screen.getByRole("list", { name: "Messages" }));
}

describe("chat", () => {
  it("sends a first message, streams the reply and lists the new conversation", async () => {
    const core = fakeCore();
    core.script({ kind: "reply", thinking: ["Simple ", "question."], content: ["**Four**", ", of course."] });
    const user = await openApp();

    const box = screen.getByRole("textbox", { name: "Message" });
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(box, "What is 2+2?{Enter}");

    await screen.findByRole("heading", { level: 1, name: "What is 2+2?" });
    expect(transcript().getByText("What is 2+2?")).toBeInTheDocument();
    expect(await transcript().findByText("Four")).toBeInTheDocument();
    expect(await transcript().findByText("42 tokens · 42.0 tok/s")).toBeInTheDocument();
    // Reasoning is kept apart and collapsed.
    expect(transcript().getByText(/Reasoning/)).toHaveTextContent("Reasoning · 2 words");
    expect(screen.getByText("Simple question.")).not.toBeVisible();

    const list = within(screen.getByRole("list", { name: "Conversations" }));
    expect(list.getByRole("button", { name: /What is 2\+2\?/ })).toHaveAttribute("aria-current", "true");
    expect(box).toHaveValue("");
    expect(core.calls.find((c) => c.cmd === "send_message")?.args).toMatchObject({
      conversationId: null,
      model: "qwen3:8b",
      text: "What is 2+2?",
    });
  });

  it("times the wait for the first word and explains a long one", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const core = fakeCore();
      core.script({ kind: "hold", content: [] });
      const user = await openApp();
      await waitFor(() => {
        expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
      });
      await user.type(screen.getByRole("textbox", { name: "Message" }), "Hello?{Enter}");

      const waiting = await transcript().findByRole("status");
      expect(waiting).toHaveTextContent("Waiting for the model… 0:00");
      expect(waiting).not.toHaveTextContent(/loading into memory/);
      await vi.advanceTimersByTimeAsync(12_000);
      expect(waiting).toHaveTextContent("0:12");
      expect(waiting).toHaveTextContent(/probably still loading into memory/);
      await user.click(screen.getByRole("button", { name: "Stop generating" }));
    } finally {
      vi.useRealTimers();
    }
  });

  it("lets the model title a new conversation after its first reply", async () => {
    const core = fakeCore();
    core.nameNext("Planning a Paris trip");
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "how do i plan a trip to paris?{Enter}");

    expect(await screen.findByRole("heading", { level: 1, name: "Planning a Paris trip" })).toBeInTheDocument();
    const list = within(screen.getByRole("list", { name: "Conversations" }));
    expect(list.getByRole("button", { name: /Planning a Paris trip/ })).toBeInTheDocument();
    expect(core.calls.filter((c) => c.cmd === "name_conversation")).toHaveLength(1);

    // Follow-ups never rename it.
    core.nameNext("Something else");
    await user.type(screen.getByRole("textbox", { name: "Message" }), "and in winter?{Enter}");
    await waitFor(() => {
      expect(transcript().getAllByText("Hello from the fake core.")).toHaveLength(2);
    });
    expect(core.calls.filter((c) => c.cmd === "name_conversation")).toHaveLength(1);
  });

  it("finds text inside the open chat with Ctrl+F", async () => {
    const core = fakeCore();
    core.script({ kind: "reply", content: ["Paris is lovely in spring. ", "In winter, Paris is quieter."] });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Tell me about Paris{Enter}");
    await transcript().findByText(/quieter/);

    await user.keyboard("{Control>}f{/Control}");
    const find = screen.getByRole("searchbox", { name: "Find in this chat" });
    expect(find).toHaveFocus();
    await user.type(find, "paris");
    const bar = within(screen.getByRole("search", { name: "Find in this chat" }));
    // Once in the message, twice in the reply; the conversation list is not searched.
    expect(bar.getByText("1 of 3")).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(bar.getByText("2 of 3")).toBeInTheDocument();
    await user.keyboard("{Shift>}{Enter}{/Shift}{Shift>}{Enter}{/Shift}");
    expect(bar.getByText("3 of 3")).toBeInTheDocument();
    await user.click(bar.getByRole("button", { name: "Next" }));
    expect(bar.getByText("1 of 3")).toBeInTheDocument();

    await user.clear(find);
    await user.type(find, "london");
    expect(bar.getByText("No matches")).toBeInTheDocument();
    expect(bar.getByRole("button", { name: "Next" })).toBeDisabled();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("search", { name: "Find in this chat" })).not.toBeInTheDocument();

    // A new chat has nothing to search, so Ctrl+F does nothing there.
    await user.keyboard("{Control>}n{/Control}");
    await user.keyboard("{Control>}f{/Control}");
    expect(screen.queryByRole("search", { name: "Find in this chat" })).not.toBeInTheDocument();
  });

  it("follows up in the same conversation with the chosen model", async () => {
    const core = fakeCore({ defaultModel: "llama3.2:3b" });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("llama3.2:3b");
    });

    await user.type(screen.getByRole("textbox", { name: "Message" }), "First{Enter}");
    await screen.findByRole("heading", { level: 1, name: "First" });
    await user.selectOptions(screen.getByRole("combobox"), "qwen3:8b");
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Second{Enter}");
    await waitFor(() => {
      expect(transcript().getAllByText("Hello from the fake core.")).toHaveLength(2);
    });

    const sends = core.calls.filter((c) => c.cmd === "send_message").map((c) => c.args);
    expect(sends[0]).toMatchObject({ conversationId: null, model: "llama3.2:3b" });
    expect(sends[1]).toMatchObject({ conversationId: core.conversationIds()[0], model: "qwen3:8b" });
    expect(core.calls.some((c) => c.cmd === "set_conversation_model")).toBe(true);
  });

  it("explains when Ollama is not running and recovers after Check again", async () => {
    const core = fakeCore({ status: UNREACHABLE });
    const user = await openApp();

    expect(await screen.findByText("Ollama is not running")).toBeInTheDocument();
    expect(screen.getByText(/Start Ollama/)).toBeInTheDocument();
    expect(screen.getByText("Ollama is not available")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(screen.getByText("ollama: not running")).toBeInTheDocument();

    core.setStatus(readyStatus());
    await user.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => {
      expect(screen.queryByText("Ollama is not running")).not.toBeInTheDocument();
    });
    expect(screen.getByText("ollama 0.13.0 · 2 models")).toBeInTheDocument();
  });

  it("tells the user how to install a model when none is installed", async () => {
    fakeCore({ status: readyStatus([]) });
    await openApp();
    expect(await screen.findByText("Ollama is running, but no models are installed")).toBeInTheDocument();
    expect(screen.getByText("ollama pull qwen3:8b")).toBeInTheDocument();
    expect(screen.getByText("No models installed in Ollama")).toBeInTheDocument();
  });

  it("stops a reply, keeping the text so far", async () => {
    const core = fakeCore();
    core.script({ kind: "hold", content: ["Counting: one, two"] });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Count to ten{Enter}");

    expect(await transcript().findByText("Counting: one, two")).toBeInTheDocument();
    expect(screen.getByRole("combobox")).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Stop generating" }));

    expect(await transcript().findByText("stopped")).toBeInTheDocument();
    expect(transcript().getByText("Counting: one, two")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send" })).toBeInTheDocument();
  });

  it("clears the message box as soon as the message is sent, not when the reply ends", async () => {
    const core = fakeCore();
    core.script({ kind: "hold", content: ["Counting: one"] });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    const box = screen.getByRole("textbox", { name: "Message" });
    await user.type(box, "Count to ten{Enter}");

    // The reply is still being written, and the box is already empty.
    expect(await transcript().findByText("Counting: one")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop generating" })).toBeInTheDocument();
    expect(transcript().getByText("Count to ten")).toBeInTheDocument();
    expect(box).toHaveValue("");
    expect(box).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Stop generating" }));
    expect(await transcript().findByText("stopped")).toBeInTheDocument();
    expect(box).toHaveValue("");
  });

  it("puts the text back in the box when the message is refused", async () => {
    fakeCore({ sendError: { code: "busy", message: "A reply is still being written in this conversation." } });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    const box = screen.getByRole("textbox", { name: "Message" });
    await user.type(box, "Keep me{Enter}");

    expect(await screen.findByRole("alert")).toHaveTextContent("A reply is still being written");
    expect(box).toHaveValue("Keep me");
  });

  it("Escape in the message box stops the reply", async () => {
    const core = fakeCore();
    core.script({ kind: "hold", content: ["Long answer"] });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Go{Enter}");
    await transcript().findByText("Long answer");
    await user.keyboard("{Escape}");
    expect(await transcript().findByText("stopped")).toBeInTheDocument();
  });

  it("shows why a reply failed and replaces it on retry", async () => {
    const core = fakeCore();
    core.script({
      kind: "fail",
      code: "model_not_found",
      message: 'The model "qwen3:8b" is not installed in Ollama.',
    });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Hello{Enter}");

    expect(await transcript().findByText(/is not installed in Ollama/)).toBeInTheDocument();
    expect(transcript().getByText("ollama pull qwen3:8b")).toBeInTheDocument();
    await user.click(transcript().getByRole("button", { name: "Retry" }));

    expect(await transcript().findByText("Hello from the fake core.")).toBeInTheDocument();
    expect(transcript().queryByText(/is not installed/)).not.toBeInTheDocument();
    expect(transcript().getAllByRole("listitem")).toHaveLength(2);
  });

  it("opens saved conversations, searches titles, renames and deletes", async () => {
    const at = (min: number) => new Date(Date.UTC(2026, 11, 8, 10, min)).toISOString();
    fakeCore({
      conversations: [
        {
          conversation: { id: "c1", title: "Trip to Lisbon", provider: "ollama", model: "qwen3:8b", createdAt: at(0), updatedAt: at(5) },
          messages: [
            message({ conversationId: "c1", role: "user", content: "Plan three days" }),
            message({ conversationId: "c1", role: "assistant", content: "Day one: Alfama." }),
          ],
        },
        {
          conversation: { id: "c2", title: "Rust lifetimes", provider: "ollama", model: "qwen3:8b", createdAt: at(1), updatedAt: at(9) },
          messages: [],
        },
      ],
    });
    const user = await openApp();
    await screen.findByRole("list", { name: "Conversations" });
    const list = () => within(screen.getByRole("list", { name: "Conversations" }));
    expect(list().getAllByRole("button").map((b) => b.textContent)).toEqual([
      expect.stringContaining("Rust lifetimes"),
      expect.stringContaining("Trip to Lisbon"),
    ]);

    await user.type(screen.getByRole("searchbox", { name: "Search conversation titles" }), "lisb");
    await waitFor(() => {
      expect(list().getAllByRole("button")).toHaveLength(1);
    });
    await user.click(list().getByRole("button", { name: /Trip to Lisbon/ }));
    expect(await transcript().findByText("Day one: Alfama.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Rename" }));
    const title = screen.getByRole("textbox", { name: "Conversation title" });
    await user.clear(title);
    await user.type(title, "Lisbon in May{Enter}");
    expect(await screen.findByRole("heading", { level: 1, name: "Lisbon in May" })).toBeInTheDocument();
    expect(list().getByRole("button", { name: /Lisbon in May/ })).toBeInTheDocument();

    // The core asks before deleting. Denying keeps the conversation.
    await user.click(screen.getByRole("button", { name: "Delete" }));
    let prompt = within(await screen.findByRole("dialog", { name: "Delete a conversation" }));
    expect(prompt.getByText(/Delete the conversation “Lisbon in May” and all its messages/)).toBeInTheDocument();
    expect(prompt.getByRole("button", { name: "Deny" })).toHaveFocus();
    await user.click(prompt.getByRole("button", { name: "Deny" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    expect(screen.getByRole("heading", { level: 1, name: "Lisbon in May" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Delete" }));
    prompt = within(await screen.findByRole("dialog", { name: "Delete a conversation" }));
    await user.click(prompt.getByRole("button", { name: "Allow once" }));
    expect(await screen.findByRole("heading", { level: 1, name: "New conversation" })).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Conversations" })).not.toBeInTheDocument();
    expect(screen.getByText("No titles contain “lisb”.")).toBeInTheDocument();
  });

  it("Escape denies an approval, and “always” stops the question until revoked", async () => {
    const at = new Date(Date.UTC(2026, 11, 8, 10, 0)).toISOString();
    const conversation = (id: string, title: string) => ({
      conversation: { id, title, provider: "ollama", model: "qwen3:8b", createdAt: at, updatedAt: at },
      messages: [],
    });
    const core = fakeCore({ conversations: [conversation("a", "First"), conversation("b", "Second")] });
    const user = await openApp();
    const list = async () => within(await screen.findByRole("list", { name: "Conversations" }));

    await user.click((await list()).getByRole("button", { name: /First/ }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    const dialog = await screen.findByRole("dialog", { name: "Delete a conversation" });
    fireEvent(dialog, new Event("cancel", { cancelable: true })); // what Escape sends
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    expect(core.conversationIds()).toEqual(["a", "b"]);
    expect(core.audit().at(-1)).toMatchObject({ action: "conversation.delete", decision: "deny" });

    await user.click(screen.getByRole("button", { name: "Delete" }));
    const prompt = within(await screen.findByRole("dialog"));
    await user.click(prompt.getByRole("button", { name: "Always allow deleting conversations" }));
    await screen.findByRole("heading", { level: 1, name: "New conversation" });
    expect(core.grants()).toHaveLength(1);

    // With the standing permission, the next delete does not ask.
    await user.click((await list()).getByRole("button", { name: /Second/ }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await screen.findByRole("heading", { level: 1, name: "New conversation" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(core.conversationIds()).toEqual([]);
  });

  it("renders Markdown without live links or remote images", async () => {
    const core = fakeCore();
    core.script({
      kind: "reply",
      content: ["See [the docs](https://example.com/docs) ![chart](https://example.com/x.png) <b>raw</b>"],
    });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Links?{Enter}");

    expect(await transcript().findByText("the docs")).toBeInTheDocument();
    expect(transcript().getByText("(https://example.com/docs)")).toBeInTheDocument();
    expect(transcript().getByText("[image: chart]")).toBeInTheDocument();
    const replyNode = transcript().getAllByRole("listitem")[1];
    expect(replyNode?.querySelector("a, img, b")).toBeNull();
    expect(replyNode).toBeDefined();
  });

  it("Ctrl+N starts a new conversation", async () => {
    fakeCore();
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
    });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Hi{Enter}");
    await screen.findByRole("heading", { level: 1, name: "Hi" });
    await user.keyboard("{Control>}n{/Control}");
    expect(await screen.findByRole("heading", { level: 1, name: "New conversation" })).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Messages" })).not.toBeInTheDocument();
  });
});

describe("settings: local models", () => {
  it("lists installed models and refuses an address off this PC", async () => {
    fakeCore();
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: /Settings/ }));

    const table = await screen.findByRole("table", { name: "Installed models" });
    expect(within(table).getByText("llama3.2:3b")).toBeInTheDocument();
    expect(within(table).getAllByText("5.2 GB")).toHaveLength(2);

    const field = screen.getByRole("textbox", { name: "Ollama address" });
    await user.clear(field);
    await user.type(field, "http://192.168.1.20:11434");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The address was not saved");

    await user.clear(field);
    await user.type(field, "localhost:11500{Enter}");
    await waitFor(() => {
      expect(field).toHaveValue("http://localhost:11500");
    });
  });
});
