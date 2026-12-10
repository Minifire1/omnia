// An axe scan of the main screens on every test run. jsdom has no layout, so
// colour contrast is left to the end-to-end scan in the real WebView2
// (e2e/m5.test.js), which runs every rule in both themes.
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import { fakeCore, note } from "./test/fakeCore";

async function violations() {
  const result = await axe.run(document.body, {
    resultTypes: ["violations"],
    rules: { "color-contrast": { enabled: false } },
  });
  return result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

describe("accessibility", () => {
  it("finds no axe problems on the welcome page", async () => {
    fakeCore({ welcomeDone: false });
    render(<App />);
    await screen.findByText(/Ollama 0.13.0 is running/);
    expect(await violations()).toEqual([]);
  });

  it("finds no axe problems in chat, notes and settings", async () => {
    const core = fakeCore({ notes: [note({ title: "Plan", body: "## Steps\n\n- **one**" })] });
    core.script({ kind: "reply", content: ["Done."] });
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { level: 1, name: "New conversation" });
    await user.type(screen.getByRole("textbox", { name: "Message" }), "Hi{Enter}");
    await screen.findByText("Done.");
    expect(await violations()).toEqual([]);

    await user.click(screen.getByRole("button", { name: /^Notes/ }));
    await user.click(await screen.findByRole("button", { name: /Plan/ }));
    await screen.findByRole("textbox", { name: "Note title" });
    expect(await violations()).toEqual([]);

    await user.click(screen.getByRole("button", { name: /^Settings/ }));
    await user.click(await screen.findByRole("button", { name: "Run checks" }));
    await screen.findByText(/No problems found/);
    expect(await violations()).toEqual([]);
  });
});
