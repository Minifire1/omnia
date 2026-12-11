// End-to-end checks of the M1 acceptance criteria against the built app,
// talking to the fake Ollama server in mock-ollama.js (CI has no Ollama).
// A real Ollama chat is checked by hand: see docs/verification/m1.md.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, describe, it } from "node:test";

import { launch } from "./harness.js";
import { startMockOllama } from "./mock-ollama.js";

const created = [];
let ollama;

function freshDataDir() {
  const dir = mkdtempSync(join(tmpdir(), "omnia-e2e-"));
  created.push(dir);
  return join(dir, "data");
}

before(async () => {
  ollama = await startMockOllama();
});

after(async () => {
  await ollama?.close();
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

/** A localhost port with nothing listening on it. */
async function closedPort() {
  return new Promise((resolve) => {
    const server = createServer();
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

async function setOllamaAddress(page, url) {
  await page.getByRole("button", { name: /Settings/ }).click();
  const field = page.getByRole("textbox", { name: "Ollama address" });
  await field.fill(url);
  const save = page.getByRole("button", { name: "Save", exact: true });
  await save.click();
  // Save is disabled again once the stored address matches the field.
  await page.waitForFunction(() => {
    const button = [...document.querySelectorAll("button")].find((b) => b.textContent === "Save");
    return button?.disabled === true;
  });
}

async function openChat(page) {
  await page.getByRole("button", { name: /^Chat/ }).click();
}

async function send(page, text) {
  await page.getByRole("textbox", { name: "Message" }).fill(text);
  await page.keyboard.press("Enter");
}

function messages(page) {
  return page.getByRole("list", { name: "Messages" });
}

describe("M1 local chat", () => {
  it("chats through localhost, saves the conversation and keeps message text out of the logs", async () => {
    const dataDir = freshDataDir();
    const planted = "PLANTED-MESSAGE-TEXT-5c1e";
    ollama.script({ thinking: ["Thinking it over."], content: ["Streamed ", "reply ", "text."], delayMs: 40 });

    let app = await launch(dataDir);
    try {
      const { page } = app;
      await setOllamaAddress(page, ollama.url);
      await page.getByRole("table", { name: "Installed models" }).getByText("qwen3:8b").waitFor();
      await openChat(page);
      await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();
      // With no model used before, a new conversation starts with the first
      // installed model by name; pick the one this test expects.
      assert.equal(await page.getByRole("combobox").inputValue(), "llama3.2:3b");
      await page.getByRole("combobox").selectOption("qwen3:8b");

      await send(page, `Hello ${planted}`);
      await page.getByRole("heading", { level: 1, name: `Hello ${planted}` }).waitFor();
      await messages(page).getByText("Streamed reply text.").waitFor();
      await messages(page).getByText("30 tokens · 30.0 tok/s").waitFor();
      assert.ok(await messages(page).getByText(/Reasoning · 3 words/).isVisible());

      const request = ollama.chatRequests.at(-1);
      assert.equal(request.model, "qwen3:8b");
      assert.equal(request.stream, true);
      assert.deepEqual(request.messages, [{ role: "user", content: `Hello ${planted}` }]);
    } finally {
      await app.close();
    }

    // A restart shows the same conversation, and the follow-up carries the history.
    app = await launch(dataDir);
    try {
      const { page } = app;
      await page.getByRole("list", { name: "Conversations" }).getByRole("button", { name: /Hello PLANTED/ }).click();
      await messages(page).getByText("Streamed reply text.").waitFor();
      await send(page, "And again");
      await messages(page).getByText("Hello from the mock.").waitFor();
      const roles = ollama.chatRequests.at(-1).messages.map((m) => m.role);
      assert.deepEqual(roles, ["user", "assistant", "user"]);
    } finally {
      await app.close();
    }

    const logsDir = join(dataDir, "logs");
    for (const file of readdirSync(logsDir)) {
      const text = readFileSync(join(logsDir, file), "utf8");
      assert.ok(!text.includes(planted), `${file} contains message text`);
      assert.ok(!text.includes("Streamed reply"), `${file} contains reply text`);
      assert.match(text, /reply finished/);
    }
    // Nor does the audit log, though every send is recorded there.
    const db = new DatabaseSync(join(dataDir, "omnia.db"), { readOnly: true });
    try {
      const rows = db.prepare("SELECT * FROM audit_log").all();
      assert.ok(rows.some((r) => r.action === "provider.send"), "sends were recorded");
      assert.ok(!JSON.stringify(rows).includes(planted), "the audit log contains message text");
    } finally {
      db.close();
    }
  });

  it("stops a reply, keeps the text so far and hangs up on Ollama", async () => {
    const dataDir = freshDataDir();
    const before = ollama.abandonedReplies();
    ollama.script({ content: Array.from({ length: 400 }, (_, i) => `w${i} `), delayMs: 25 });
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await setOllamaAddress(page, ollama.url);
      await openChat(page);
      // Sending before the model list has loaded does nothing (there is no
      // model to send to yet), and would leave this test's script queued
      // for the next test.
      await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();
      await send(page, "Count slowly");
      await messages(page).getByText(/w3 /).waitFor();
      // The box empties on send, not when the reply ends.
      assert.equal(await page.getByRole("textbox", { name: "Message" }).inputValue(), "");
      await page.getByRole("button", { name: "Stop generating" }).click();
      await messages(page).getByText("stopped", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Send" }).waitFor();
      const kept = await messages(page).getByRole("listitem").last().textContent();
      assert.match(kept ?? "", /w0 w1 w2 w3/);
      // The fake server notices the closed connection on its next write.
      const deadline = Date.now() + 5000;
      while (ollama.abandonedReplies() === before && Date.now() < deadline) await new Promise((r) => setTimeout(r, 50));
      assert.equal(ollama.abandonedReplies(), before + 1, "Ollama was not told to stop");
    } finally {
      await app.close();
    }
  });

  it("explains a missing Ollama and a missing model, and recovers", async () => {
    const dataDir = freshDataDir();
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await setOllamaAddress(page, `http://127.0.0.1:${await closedPort()}`);
      await openChat(page);
      await page.getByText("Ollama is not running").first().waitFor();
      assert.ok(await page.getByRole("button", { name: "Send" }).isDisabled());
      assert.ok(await page.getByText("ollama: not running").isVisible());

      await setOllamaAddress(page, ollama.url);
      await openChat(page);
      await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();
      assert.equal(await page.getByText("Ollama is not running").count(), 0);

      ollama.script({ missing: true });
      await page.getByRole("combobox").selectOption("qwen3:8b");
      await send(page, "Hello?");
      await messages(page).getByText(/is not installed in Ollama/).waitFor();
      await messages(page).getByText("ollama pull qwen3:8b", { exact: true }).waitFor();
      await messages(page).getByRole("button", { name: "Retry" }).click();
      await messages(page).getByText("Hello from the mock.").waitFor();
      assert.equal(await messages(page).getByText(/is not installed/).count(), 0);
    } finally {
      await app.close();
    }
  });

  it("upgrades an M0 database without losing its settings", async () => {
    const dataDir = freshDataDir();
    mkdirSync(dataDir, { recursive: true });
    // Exactly what M0 (schema 1) wrote.
    const db = new DatabaseSync(join(dataDir, "omnia.db"));
    db.exec(`CREATE TABLE settings (
               key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL,
               updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ) STRICT;
             INSERT INTO settings (key, value) VALUES ('ui.theme', 'dark');
             PRAGMA user_version = 1;`);
    db.close();

    const app = await launch(dataDir);
    try {
      const { page } = app;
      await page.waitForFunction(() => document.documentElement.dataset.theme === "dark");
      await page.getByText("schema 6", { exact: true }).waitFor();
      await setOllamaAddress(page, ollama.url);
      await openChat(page);
      await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();
      await send(page, "After the upgrade");
      await messages(page).getByText("Hello from the mock.").waitFor();
    } finally {
      await app.close();
    }
  });

  it("refuses an Ollama address that is not on this PC", async () => {
    const app = await launch(freshDataDir());
    try {
      const { page } = app;
      await page.getByRole("button", { name: /Settings/ }).click();
      await page.getByRole("textbox", { name: "Ollama address" }).fill("http://192.168.1.20:11434");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      const alert = await page.getByRole("alert").textContent();
      assert.match(alert ?? "", /not on this PC/);
    } finally {
      await app.close();
    }
  });

  it("renames, searches and deletes conversations", async () => {
    const app = await launch(freshDataDir());
    try {
      const { page } = app;
      await setOllamaAddress(page, ollama.url);
      await openChat(page);
      await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();
      await send(page, "Plan a trip to Lisbon");
      await messages(page).getByText("Hello from the mock.").waitFor();
      await page.keyboard.press("Control+n");
      await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
      await page.getByRole("combobox").selectOption("llama3.2:3b");
      await send(page, "Rust question");
      await messages(page).getByText("Hello from the mock.").waitFor();
      assert.equal(ollama.chatRequests.at(-1).model, "llama3.2:3b");

      await page.getByRole("button", { name: "Rename" }).click();
      await page.getByRole("textbox", { name: "Conversation title" }).fill("Borrowing in Rust");
      await page.keyboard.press("Enter");
      await page.getByRole("heading", { level: 1, name: "Borrowing in Rust" }).waitFor();

      const list = page.getByRole("list", { name: "Conversations" });
      await page.getByRole("searchbox", { name: "Search conversation titles" }).fill("lisbon");
      await page.waitForFunction(
        () => document.querySelectorAll("[aria-label='Conversations'] li").length === 1,
      );
      await list.getByRole("button", { name: /Lisbon/ }).click();
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await page.getByRole("dialog", { name: "Delete a conversation" }).getByRole("button", { name: "Allow once" }).click();
      await page.getByText("No titles contain “lisbon”.").waitFor();
      await page.getByRole("searchbox", { name: "Search conversation titles" }).fill("");
      await list.getByRole("button", { name: /Borrowing in Rust/ }).waitFor();
      assert.equal(await list.getByRole("button").count(), 1);
    } finally {
      await app.close();
    }
  });
});
