import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "../App";
import { CLOUD_COST_NANO, fakeCore, TEST_KEY } from "../test/fakeCore";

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

const SONNET = "cloud claude-sonnet-5-5";

describe("cloud models", () => {
  it("are listed but not offered until a key and a cap are set", async () => {
    fakeCore();
    const user = await openApp();
    const sonnet = screen.getByRole("option", { name: "Claude Sonnet 5.5" });
    expect(sonnet).toBeDisabled();
    expect(within(screen.getByRole("contentinfo", { name: "Status" })).getByText("local only")).toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Hi{Enter}");
    expect(await transcript().findByText("Local: qwen3:8b, picked for this new conversation")).toBeInTheDocument();
  });

  it("show the exact request, send only after approval, and ask again for the next message", async () => {
    const core = fakeCore({ cloud: { keySaved: true, capCents: 500 } });
    const user = await openApp();
    await waitFor(() => {
      expect(screen.getByRole("option", { name: "Claude Sonnet 5.5" })).toBeEnabled();
    });
    await user.selectOptions(screen.getByRole("combobox"), SONNET);
    expect(screen.getByText(/sends nothing until you allow it/)).toBeInTheDocument();

    await user.type(screen.getByRole("textbox", { name: "Message" }), "What is ownership?{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" });
    const consent = within(dialog);
    expect(consent.getByText("https://api.anthropic.com/v1/messages")).toBeInTheDocument();
    expect(consent.getByText("$0.0010 to $0.20")).toBeInTheDocument();
    expect(consent.getByText("$5.00 left of $5.00")).toBeInTheDocument();
    const shownBody = dialog.querySelector("pre")?.textContent ?? "";
    expect(shownBody).toContain("What is ownership?");
    expect(core.sentBodies()).toEqual([]);
    // Deny is the safe default: it has focus.
    expect(consent.getByRole("button", { name: "Deny" })).toHaveFocus();

    await user.click(consent.getByRole("button", { name: "Allow once" }));
    expect(await transcript().findByText("Hello from the fake core.")).toBeInTheDocument();
    expect(core.sentBodies()).toEqual([shownBody]);
    expect(transcript().getByText("1,200 in · 300 out · $0.0084")).toBeInTheDocument();
    expect(
      transcript().getByText("Cloud: claude-sonnet-5-5, chosen for this conversation, approved by you"),
    ).toBeInTheDocument();
    expect(screen.getByText(`cloud cost $${(CLOUD_COST_NANO / 1e9).toFixed(4)}`)).toBeInTheDocument();

    // The next message is a new request: it asks again.
    await user.type(screen.getByRole("textbox", { name: "Message" }), "And borrowing?{Enter}");
    const second = await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" });
    expect(within(second).getByText(/Messages sent \(3 of 3\)/)).toBeInTheDocument();
    await user.click(within(second).getByRole("button", { name: "Deny" }));
    // Denied: nothing sent, the text is back in the box.
    await waitFor(() => {
      expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("And borrowing?");
    });
    expect(core.sentBodies()).toHaveLength(1);
    const decisions = core
      .audit()
      .filter((e) => e.action === "provider.send")
      .map((e) => e.decision);
    expect(decisions).toEqual(["ask", "allow", "ask", "deny"]);
  });

  it("sends to the model the picker shows, even before the core has saved the choice", async () => {
    let release: () => void = () => undefined;
    const core = fakeCore({
      cloud: { keySaved: true, capCents: 500 },
      modelChange: new Promise<void>((resolve) => {
        release = resolve;
      }),
    });
    const user = await openApp();
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Hi{Enter}");
    expect(await transcript().findByText("Hello from the fake core.")).toBeInTheDocument();

    await user.selectOptions(screen.getByRole("combobox"), SONNET);
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Next{Enter}");
    // The core has not answered the model change yet; the message still asks.
    const dialog = await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" });
    await user.click(within(dialog).getByRole("button", { name: "Deny" }));
    release();
    expect(core.sentBodies()).toEqual([]);
  });

  it("lets the user leave messages out, then shows the changed request before sending", async () => {
    const core = fakeCore({ cloud: { keySaved: true, capCents: 500 } });
    const user = await openApp();
    await user.type(screen.getByRole("textbox", { name: "Message" }), "My private notes{Enter}");
    expect(await transcript().findByText("Hello from the fake core.")).toBeInTheDocument();

    await user.selectOptions(screen.getByRole("combobox"), SONNET);
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Summarize{Enter}");
    let dialog = await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" });
    const [mine, reply, request] = within(dialog).getAllByRole("checkbox");
    if (!mine || !reply || !request) throw new Error("expected three messages");
    expect(request).toBeDisabled(); // the new message is the request itself
    await user.click(mine);
    await user.click(reply);
    // Only the request shown can be allowed.
    expect(within(dialog).getByRole("button", { name: "Allow once" })).toBeDisabled();
    await user.click(within(dialog).getByRole("button", { name: "Update request" }));

    dialog = await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" });
    await waitFor(() => {
      expect(within(dialog).getByText(/Messages sent \(1 of 3\)/)).toBeInTheDocument();
    });
    const body = dialog.querySelector("pre")?.textContent ?? "";
    expect(body).not.toContain("private notes");
    await user.click(within(dialog).getByRole("button", { name: "Allow once" }));
    expect(await transcript().findAllByText("Hello from the fake core.")).toHaveLength(2);
    expect(core.sentBodies()).toEqual([body]);
    expect(core.audit().find((e) => e.reason === "changed before sending")?.decision).toBe("deny");
  });

  it("offers Claude once after a local reply fails, and keeps the conversation local", async () => {
    const core = fakeCore({ cloud: { keySaved: true, capCents: 500 } });
    core.script({ kind: "fail", code: "ollama_unreachable", message: "Ollama is not running." });
    const user = await openApp();
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Explain monads{Enter}");
    await transcript().findByText("Ollama is not running.");

    await user.click(transcript().getByRole("button", { name: "Try with Claude Opus 5.5" }));
    const dialog = await screen.findByRole("dialog", { name: "Send to Claude Opus 5.5?" });
    expect(within(dialog).getByText(/proposed after the local reply failed/)).toBeInTheDocument();
    expect(within(dialog).getByText(/Messages sent \(1 of 1\)/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Allow once" }));

    expect(await transcript().findByText("Hello from the fake core.")).toBeInTheDocument();
    expect(transcript().queryByText("Ollama is not running.")).not.toBeInTheDocument();
    expect(screen.getByRole("combobox")).toHaveValue("qwen3:8b");
  });

  it("are set up in Settings: key in, never shown again, cap raises ask first", async () => {
    const core = fakeCore();
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: /Settings/ }));
    await screen.findByRole("heading", { name: "Cloud models" });

    await user.type(screen.getByLabelText("Anthropic API key"), TEST_KEY);
    await user.click(screen.getByRole("button", { name: "Save key" }));
    expect(await screen.findByText(/Key saved in Windows Credential Manager/)).toBeInTheDocument();
    expect(screen.getByLabelText("Replace key")).toHaveValue("");
    expect(document.body.textContent).not.toContain(TEST_KEY);

    await user.click(screen.getByRole("button", { name: "Test key" }));
    expect(await screen.findByText("Anthropic accepted the key.")).toBeInTheDocument();

    const cap = screen.getByLabelText("Monthly cap (US$)");
    await user.clear(cap);
    await user.type(cap, "5");
    await user.click(screen.getByRole("button", { name: "Save cap" }));
    const dialog = await screen.findByRole("dialog", { name: "Raise the spending cap" });
    expect(within(dialog).getByText(/from \$0\.00 to \$5\.00/)).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Allow once" }));
    expect(await screen.findByText(/\$0\.00 spent of \$5\.00 this month/)).toBeInTheDocument();
    expect(core.audit().map((e) => `${e.action}:${e.decision}`)).toEqual([
      "credential.write:allow",
      "provider.check:allow",
      "spend_cap.raise:ask",
      "spend_cap.raise:allow",
    ]);
  });
});
