// M5 in the UI: the welcome screen, notes attached to chat messages,
// saving a reply as a note, the full export and diagnostics.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import { fakeCore, note, UNREACHABLE } from "./test/fakeCore";

async function openApp() {
  const user = userEvent.setup();
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "New conversation" });
  return user;
}

function transcript() {
  return within(screen.getByRole("list", { name: "Messages" }));
}

describe("welcome", () => {
  it("is shown on the first start, explains Ollama and closes for good", async () => {
    const core = fakeCore({ welcomeDone: false, status: UNREACHABLE });
    const user = userEvent.setup();
    render(<App />);

    const heading = await screen.findByRole("heading", { level: 1, name: "Welcome to OMNIA" });
    expect(heading).toHaveFocus();
    expect(screen.queryByRole("navigation", { name: "Sections" })).not.toBeInTheDocument();
    expect(await screen.findByText(/Ollama is not running/)).toBeInTheDocument();
    expect(screen.getByText("ollama pull qwen3:8b")).toBeInTheDocument();

    await user.click(screen.getByRole("radio", { name: "Dark" }));
    await waitFor(() => {
      expect(document.documentElement.dataset.theme).toBe("dark");
    });

    await user.click(screen.getByRole("button", { name: "Start using OMNIA" }));
    expect(await screen.findByRole("heading", { level: 1, name: "New conversation" })).toHaveFocus();
    expect(core.calls.filter((c) => c.cmd === "finish_welcome")).toHaveLength(1);
    expect(core.audit().some((e) => e.resource === "app.welcome_done")).toBe(true);
  });

  it("can lead straight to Settings", async () => {
    fakeCore({ welcomeDone: false });
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText(/Ollama 0.13.0 is running with 2 models/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open Settings" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Settings" })).toBeInTheDocument();
  });
});

describe("notes in chat", () => {
  it("attaches notes from the picker, sends them, and opens one from the transcript", async () => {
    const trip = note({ title: "Trip plan", body: "Fly to Rome on Friday." });
    const other = note({ title: "Groceries", body: "Milk" });
    const core = fakeCore({ notes: [trip, other] });
    core.script({ kind: "reply", content: ["Friday."] });
    const user = await openApp();

    await user.click(screen.getByRole("button", { name: "Attach note" }));
    const picker = within(await screen.findByRole("dialog", { name: "Attach a note" }));
    // Recent notes are listed before anything is typed.
    expect(await picker.findByRole("option", { name: /Groceries/ })).toBeInTheDocument();
    await user.type(picker.getByRole("combobox", { name: "Attach a note" }), "rome");
    await user.click(await picker.findByRole("option", { name: /Trip plan/ }));

    const attached = within(screen.getByRole("list", { name: "Attached notes" }));
    expect(attached.getByText("Trip plan")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveFocus();
    expect(screen.getByText(/1 note goes with this message/)).toBeInTheDocument();

    // The same note is not offered twice.
    await user.click(screen.getByRole("button", { name: "Attach note" }));
    const again = within(await screen.findByRole("dialog", { name: "Attach a note" }));
    await again.findByRole("option", { name: /Groceries/ });
    expect(again.queryByRole("option", { name: /Trip plan/ })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");

    await user.type(screen.getByRole("textbox", { name: "Message" }), "When do I leave?{Enter}");
    await transcript().findByText("Friday.");
    expect(core.calls.find((c) => c.cmd === "send_message")?.args).toMatchObject({ notes: [trip.id] });
    expect(screen.queryByRole("list", { name: "Attached notes" })).not.toBeInTheDocument();
    expect(core.audit().filter((e) => e.action === "note.share").map((e) => e.resource)).toEqual([trip.id]);

    const sent = within(screen.getByRole("list", { name: "Notes sent with this message" }));
    expect(sent.getByText("rev 1")).toBeInTheDocument();
    await user.click(sent.getByRole("button", { name: "Trip plan" }));
    expect(await screen.findByRole("textbox", { name: "Note title" })).toHaveValue("Trip plan");
  });

  it("removes an attached note before sending", async () => {
    const core = fakeCore({ notes: [note({ title: "Draft", body: "x" })] });
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: "Attach note" }));
    await user.click(await screen.findByRole("option", { name: /Draft/ }));
    await user.click(screen.getByRole("button", { name: "Remove the note “Draft”" }));
    expect(screen.queryByRole("list", { name: "Attached notes" })).not.toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Hi{Enter}");
    await waitFor(() => {
      expect(core.calls.find((c) => c.cmd === "send_message")?.args).toMatchObject({ notes: [] });
    });
  });

  it("asks about a note from the Notes section", async () => {
    fakeCore({ notes: [note({ title: "Budget", body: "Rent 900" })] });
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: /^Notes/ }));
    await user.click(await screen.findByRole("button", { name: /Budget/ }));
    await user.click(await screen.findByRole("button", { name: "Ask in chat" }));

    await screen.findByRole("heading", { level: 1, name: "New conversation" });
    const attached = within(await screen.findByRole("list", { name: "Attached notes" }));
    expect(attached.getByText("Budget")).toBeInTheDocument();
  });

  it("shows attached notes on the cloud consent screen", async () => {
    const core = fakeCore({ cloud: { keySaved: true, capCents: 500 }, notes: [note({ title: "Budget", body: "Rent 900" })] });
    const user = await openApp();
    await user.selectOptions(await screen.findByRole("combobox"), "cloud claude-sonnet-5-5");
    await user.click(screen.getByRole("button", { name: "Attach note" }));
    await user.click(await screen.findByRole("option", { name: /Budget/ }));
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Check{Enter}");

    const consent = within(await screen.findByRole("dialog", { name: "Send to Claude Sonnet 5.5?" }));
    expect(consent.getByText(/With the note “Budget”/)).toBeInTheDocument();
    expect(consent.getAllByText(/Rent 900/).length).toBeGreaterThan(0);
    await user.click(consent.getByRole("button", { name: "Allow once" }));
    await waitFor(() => {
      expect(core.sentBodies()).toHaveLength(1);
    });
    expect(core.sentBodies()[0]).toContain("Rent 900");
  });

  it("saves a reply as a note and opens it", async () => {
    const core = fakeCore();
    core.script({ kind: "reply", content: ["Pack light."] });
    const user = await openApp();
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Packing tips{Enter}");
    await transcript().findByText("Pack light.");

    await user.click(transcript().getByRole("button", { name: "Save as note" }));
    expect(await transcript().findByRole("status")).toHaveTextContent("Saved as the note “Packing tips”");
    expect(core.notes().map((n) => [n.title, n.body])).toEqual([["Packing tips", "Pack light."]]);
    expect(transcript().queryByRole("button", { name: "Save as note" })).not.toBeInTheDocument();

    await user.click(transcript().getByRole("button", { name: "Open note" }));
    expect(await screen.findByRole("textbox", { name: "Note title" })).toHaveValue("Packing tips");
  });
});

describe("settings: data and diagnostics", () => {
  it("exports everything after asking", async () => {
    const core = fakeCore();
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: /^Settings/ }));
    await user.click(await screen.findByRole("button", { name: "Export everything" }));
    const prompt = within(await screen.findByRole("dialog", { name: "Export data" }));
    expect(prompt.getByText(/Provider keys are not included/)).toBeInTheDocument();
    await user.click(prompt.getByRole("button", { name: "Allow once" }));
    expect(await screen.findByText(/Export saved: 7 files/)).toBeInTheDocument();
    expect(core.audit().at(-1)).toMatchObject({ action: "data.export", resource: "all", decision: "allow" });
  });

  it("runs the checks and shows what is stored", async () => {
    fakeCore({ notes: [note({ title: "A" })] });
    const user = await openApp();
    await user.click(screen.getByRole("button", { name: /^Settings/ }));
    await user.click(await screen.findByRole("button", { name: "Run checks" }));
    expect(await screen.findByText(/No problems found/)).toBeInTheDocument();
    expect(screen.getByText(/Intact · 0 entries/)).toBeInTheDocument();
    expect(screen.getByText(/1 notes, 0 in the trash/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Run checks again" })).toBeInTheDocument();
  });
});
