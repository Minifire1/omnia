import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { App } from "../App";
import { CONTINUE_PROMPT, fakeCore } from "../test/fakeCore";

async function openApp() {
  const user = userEvent.setup();
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "New conversation" });
  await waitFor(() => {
    expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
  });
  return user;
}

function transcript() {
  return within(screen.getByRole("list", { name: "Messages" }));
}

/** The action row under your message or under a reply, by its position. */
function actions(kind: "Your message" | "Reply", index = 0) {
  return within(transcript().getAllByRole("group", { name: kind })[index] as HTMLElement);
}

async function send(user: ReturnType<typeof userEvent.setup>, text: string) {
  await user.type(screen.getByRole("textbox", { name: "Message" }), `${text}{Enter}`);
}

describe("message actions", () => {
  it("copy a message or a reply as written", async () => {
    fakeCore();
    const user = await openApp();
    const writeText = vi.spyOn(navigator.clipboard, "writeText");
    await send(user, "Hello there");
    await transcript().findByText("Hello from the fake core.");

    await user.click(actions("Reply").getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenLastCalledWith("Hello from the fake core.");
    expect(await actions("Reply").findByRole("button", { name: "Copied" })).toBeInTheDocument();
    await user.click(actions("Your message").getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenLastCalledWith("Hello there");
  });

  it("regenerate the last reply in place", async () => {
    const core = fakeCore();
    const user = await openApp();
    await send(user, "Tell me a joke");
    await transcript().findByText("Hello from the fake core.");

    core.script({ kind: "reply", content: ["A better joke."] });
    await user.click(actions("Reply").getByRole("button", { name: "Regenerate" }));
    expect(await transcript().findByText("A better joke.")).toBeInTheDocument();
    expect(transcript().queryByText("Hello from the fake core.")).not.toBeInTheDocument();
    expect(transcript().getAllByRole("listitem")).toHaveLength(2);
    expect(core.calls.filter((c) => c.cmd === "retry_reply")).toHaveLength(1);
  });

  it("offer Regenerate only on the last reply and not while one is being written", async () => {
    const core = fakeCore();
    const user = await openApp();
    await send(user, "One");
    await transcript().findByText("Hello from the fake core.");
    await send(user, "Two");
    await waitFor(() => {
      expect(transcript().getAllByRole("group", { name: "Reply" })).toHaveLength(2);
    });
    expect(actions("Reply", 0).queryByRole("button", { name: "Regenerate" })).not.toBeInTheDocument();
    expect(actions("Reply", 1).getByRole("button", { name: "Regenerate" })).toBeInTheDocument();

    core.script({ kind: "hold", content: ["Thinking about it"] });
    await send(user, "Three");
    await transcript().findByText("Thinking about it");
    expect(transcript().queryByRole("button", { name: "Regenerate" })).not.toBeInTheDocument();
    expect(transcript().queryByRole("button", { name: "Edit" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Stop generating" }));
    expect(await actions("Reply", 2).findByRole("button", { name: "Regenerate" })).toBeInTheDocument();
  });

  it("edit an earlier message, warn about the later ones, and resend it", async () => {
    const core = fakeCore();
    const user = await openApp();
    await send(user, "First question");
    await transcript().findByText("Hello from the fake core.");
    await send(user, "Second question");
    await waitFor(() => {
      expect(transcript().getAllByRole("listitem")).toHaveLength(4);
    });

    await user.click(actions("Your message", 0).getByRole("button", { name: "Edit" }));
    const box = transcript().getByRole("textbox", { name: "Edit message" });
    expect(box).toHaveValue("First question");
    expect(box).toHaveFocus();
    expect(transcript().getByText("Sending writes a new reply and removes the 2 later messages.")).toBeInTheDocument();

    // Escape leaves the message as it was.
    await user.keyboard("{Escape}");
    expect(transcript().queryByRole("textbox", { name: "Edit message" })).not.toBeInTheDocument();
    expect(transcript().getByText("First question")).toBeInTheDocument();

    await user.click(actions("Your message", 0).getByRole("button", { name: "Edit" }));
    core.script({ kind: "reply", content: ["A reworded answer."] });
    const again = transcript().getByRole("textbox", { name: "Edit message" });
    await user.clear(again);
    await user.type(again, "First question, reworded{Enter}");

    expect(await transcript().findByText("A reworded answer.")).toBeInTheDocument();
    expect(transcript().getAllByRole("listitem")).toHaveLength(2);
    expect(transcript().queryByText("Second question")).not.toBeInTheDocument();
    expect(transcript().getByText("First question, reworded")).toBeInTheDocument();
    expect(core.calls.find((c) => c.cmd === "edit_message")?.args).toMatchObject({ text: "First question, reworded" });
  });

  it("continue a reply cut off at the length limit", async () => {
    const core = fakeCore();
    core.script({ kind: "cutoff", content: ["The three laws are"] });
    const user = await openApp();
    await send(user, "Explain the laws of motion");
    expect(await transcript().findByText("Cut off at the reply length limit.")).toBeInTheDocument();

    core.script({ kind: "reply", content: [" inertia, force and reaction."] });
    await user.click(transcript().getByRole("button", { name: "Continue" }));
    expect(await transcript().findByText("The three laws are inertia, force and reaction.")).toBeInTheDocument();
    expect(transcript().queryByText("Cut off at the reply length limit.")).not.toBeInTheDocument();
    expect(transcript().getAllByRole("listitem")).toHaveLength(2);
  });

  it("set the reply length in Settings, and show its instruction before a cloud send", async () => {
    const core = fakeCore({ cloud: { keySaved: true, capCents: 500 } });
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: /Settings/ }));
    const group = screen.getByRole("group", { name: "Reply length" });
    expect(within(group).getByRole("radio", { name: "Normal" })).toBeChecked();
    await user.click(within(group).getByRole("radio", { name: "Short" }));
    await waitFor(() => {
      expect(within(group).getByRole("radio", { name: "Short" })).toBeChecked();
    });
    expect(screen.getByText(/answer in a few sentences/)).toBeInTheDocument();
    expect(core.calls.find((c) => c.cmd === "set_reply_length")?.args).toEqual({ length: "short" });

    await user.click(screen.getByRole("button", { name: /Chat/ }));
    await screen.findByRole("heading", { level: 1, name: "New conversation" });
    await waitFor(() => {
      expect(screen.getByRole("option", { name: "Claude Sonnet 5.5" })).toBeEnabled();
    });
    await user.selectOptions(screen.getByRole("combobox"), "cloud claude-sonnet-5-5");
    await send(user, "Hi");
    const dialog = await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" });
    expect(within(dialog).getByText("up to 8,000 tokens")).toBeInTheDocument();
    expect(within(dialog).getAllByText(/Keep your replies short/).length).toBeGreaterThan(0);
    expect(CONTINUE_PROMPT).toContain("cut off");
  });
});
