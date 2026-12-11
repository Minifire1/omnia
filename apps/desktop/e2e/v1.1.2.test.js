// End-to-end checks of v1.1.2 against the built app and the fake Ollama:
// the context OMNIA asks for, the timed wait for a loading model, titles
// written by the model, and Ctrl+F inside a chat.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, describe, it } from "node:test";

import { launch } from "./harness.js";
import { startMockOllama } from "./mock-ollama.js";

const created = [];
let ollama;

before(async () => {
  ollama = await startMockOllama();
});

after(async () => {
  await ollama?.close();
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

function freshDataDir() {
  const dir = mkdtempSync(join(tmpdir(), "omnia-e2e-"));
  created.push(dir);
  return join(dir, "data");
}

async function send(page, text) {
  await page.getByRole("textbox", { name: "Message" }).fill(text);
  await page.keyboard.press("Enter");
}

describe("v1.1.2", () => {
  it("asks for a sized context, times a slow load, lets the model title the chat and finds text in it", async () => {
    const app = await launch(freshDataDir());
    try {
      const { page } = app;
      await page.getByRole("button", { name: /Settings/ }).click();
      await page.getByRole("textbox", { name: "Ollama address" }).fill(ollama.url);
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await page.getByRole("table", { name: "Installed models" }).getByText("qwen3:8b").waitFor();
      await page.getByRole("button", { name: /^Chat/ }).click();
      await page.getByRole("combobox").selectOption("qwen3:8b");

      // A model that takes a while to load: the wait is timed, then explained.
      ollama.script({ loadMs: 12_000, content: ["Paris is lovely in spring. ", "In winter, Paris is quieter."] });
      ollama.nameNext("Planning a Paris trip");
      await send(page, "how do i plan a trip to paris?");
      const waiting = page.getByRole("status").filter({ hasText: "Waiting for the model" });
      await waiting.getByText(/0:0\d/).waitFor();
      await waiting.getByText(/probably still loading into memory/).waitFor({ timeout: 15_000 });
      await page.getByText(/quieter/).waitFor({ timeout: 15_000 });

      const reply = ollama.chatRequests.at(-1);
      assert.equal(reply.options.num_ctx, 16_384, "the context is set, whatever Ollama's own setting is");

      // The model's title replaces the first line of the message.
      await page.getByRole("heading", { level: 1, name: "Planning a Paris trip" }).waitFor();
      const naming = ollama.titleRequests.at(-1);
      assert.equal(naming.think, false);
      assert.equal(naming.options.num_ctx, reply.options.num_ctx, "no reload just for a title");

      // Ctrl+F finds text in the open chat only.
      await page.keyboard.press("Control+f");
      const find = page.getByRole("searchbox", { name: "Find in this chat" });
      await find.fill("paris");
      const bar = page.getByRole("search", { name: "Find in this chat" });
      await bar.getByText("1 of 3").waitFor();
      await page.keyboard.press("Enter");
      await bar.getByText("2 of 3").waitFor();
      await page.keyboard.press("Escape");
      await bar.waitFor({ state: "detached" });
    } finally {
      await app.close();
    }
  });
});
