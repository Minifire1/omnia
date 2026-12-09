// End-to-end checks of the M3 acceptance criteria against the built app,
// with the fake Ollama server and the fake Anthropic API in
// mock-anthropic.js, which records every byte it receives. A real request to
// Anthropic is checked by hand: see docs/verification/m3.md.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, describe, it } from "node:test";

import { launch } from "./harness.js";
import { startMockAnthropic, TEST_KEY } from "./mock-anthropic.js";
import { startMockOllama } from "./mock-ollama.js";

const created = [];
let ollama;
let anthropic;

before(async () => {
  ollama = await startMockOllama();
  anthropic = await startMockAnthropic();
});

after(async () => {
  await ollama?.close();
  await anthropic?.close();
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

function freshDataDir() {
  const dir = mkdtempSync(join(tmpdir(), "omnia-e2e-"));
  created.push(dir);
  return join(dir, "data");
}

const messages = (page) => page.getByRole("list", { name: "Messages" });
const consent = (page) => page.getByRole("dialog", { name: /^Send to Claude/ });

async function send(page, text) {
  await page.getByRole("textbox", { name: "Message" }).fill(text);
  await page.keyboard.press("Enter");
}

/** Points OMNIA at the fake Ollama, saves the test key and sets a $5 cap. */
async function setUp(page) {
  await page.getByRole("button", { name: /Settings/ }).click();
  await page.getByRole("textbox", { name: "Ollama address" }).fill(ollama.url);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByRole("table", { name: "Installed models" }).getByText("qwen3:8b").waitFor();

  await page.getByLabel("Anthropic API key").fill(TEST_KEY);
  await page.getByRole("button", { name: "Save key" }).click();
  await page.getByText(/Key saved in Windows Credential Manager/).waitFor();
  assert.equal(await page.getByLabel("Replace key").inputValue(), "", "the key is not shown again");

  const cap = page.getByLabel("Monthly cap (US$)");
  await cap.fill("5");
  await page.getByRole("button", { name: "Save cap" }).click();
  const raise = page.getByRole("dialog", { name: "Raise the spending cap" });
  await raise.getByText(/from \$0\.00 to \$5\.00/).waitFor();
  await raise.getByRole("button", { name: "Allow once" }).click();
  await page.getByText(/\$0\.00 spent of \$5\.00 this month/).waitFor();

  await page.getByRole("button", { name: /^Chat/ }).click();
  await page.getByRole("combobox").selectOption("qwen3:8b");
}

describe("M3 cloud models", () => {
  it("escalates a failed local reply to Claude only as approved, byte for byte, and records it", async () => {
    const dataDir = freshDataDir();
    const planted = "PLANTED-PRIVATE-NOTE-41c7";
    const app = await launch(dataDir, { OMNIA_E2E_ANTHROPIC_URL: anthropic.url });
    try {
      const { page } = app;
      await setUp(page);

      // A local exchange, then a local failure.
      await send(page, `Remember ${planted}`);
      await messages(page).getByText("Hello from the mock.").waitFor();
      await messages(page).getByText("Local: qwen3:8b, picked for this new conversation").waitFor();
      ollama.script({ missing: true });
      await send(page, "What is a monad?");
      await messages(page).getByText(/is not installed/).waitFor();
      assert.equal(anthropic.messageRequests().length, 0, "nothing went to the cloud by itself");

      // "Try with Claude" proposes; the consent screen shows everything.
      await messages(page).getByRole("button", { name: "Try with Claude Opus 5.5" }).click();
      let dialog = consent(page);
      await dialog.getByText(/proposed after the local reply failed/).waitFor();
      await dialog.getByText(/Messages sent \(3 of 3\)/).waitFor();
      assert.equal(anthropic.messageRequests().length, 0, "showing the request sends nothing");

      // Leave out the planted exchange, then review the changed request.
      const boxes = dialog.getByRole("checkbox");
      await boxes.nth(0).uncheck();
      await boxes.nth(1).uncheck();
      assert.ok(await dialog.getByRole("button", { name: "Allow once" }).isDisabled());
      await dialog.getByRole("button", { name: "Update request" }).click();
      dialog = consent(page);
      await dialog.getByText(/Messages sent \(1 of 3\)/).waitFor();
      await dialog.getByText(/Exact request body/).click();
      const shown = await dialog.locator("pre").textContent();
      assert.ok(!shown.includes(planted));
      await dialog.getByRole("button", { name: "Allow once" }).click();

      await messages(page).getByText("Hello from the mock Claude.").waitFor();
      await messages(page).getByText("Cloud: claude-opus-5-5, proposed after the local reply failed, approved by you").waitFor();
      await messages(page).getByText(/1,200 in · 300 out · \$0\.0108/).waitFor();
      const sent = anthropic.messageRequests();
      assert.equal(sent.length, 1);
      assert.equal(sent[0].body.toString("utf8"), shown, "the bytes sent are the bytes shown");
      assert.equal(sent[0].headers["x-api-key"], TEST_KEY);
      // The conversation itself stays local.
      assert.equal(await page.getByRole("combobox").inputValue(), "qwen3:8b");

      // Choosing Claude for the conversation still asks before every message.
      await page.getByRole("combobox").selectOption("cloud claude-sonnet-5-5");
      await send(page, "One more question");
      dialog = consent(page);
      await dialog.getByText(/Messages sent/).waitFor();
      await dialog.getByRole("button", { name: "Deny" }).click();
      await page.waitForFunction(
        () => document.querySelector("textarea")?.value === "One more question",
        undefined,
        { timeout: 5_000 },
      );
      assert.equal(anthropic.messageRequests().length, 1, "a denied request is never sent");
    } finally {
      await app.close();
    }

    // The trail: every proposal, edit, approval and denial; one usage row;
    // the key nowhere in the logs or the database.
    const db = new DatabaseSync(join(dataDir, "omnia.db"), { readOnly: true });
    try {
      const trail = db
        .prepare("SELECT decision, reason FROM audit_log WHERE action = 'provider.send' AND resource = 'anthropic' ORDER BY seq")
        .all()
        .map((r) => `${r.decision}:${r.reason}`);
      assert.deepEqual(
        trail.map((t) => t.split(":")[0]),
        ["ask", "deny", "ask", "allow", "ask", "deny"],
        trail.join("\n"),
      );
      assert.ok(trail[1].endsWith("changed before sending"));
      const usage = db.prepare("SELECT model, input_tokens, output_tokens, cost_nano_usd, estimated FROM cloud_usage").all();
      assert.equal(usage.length, 1);
      assert.deepEqual({ ...usage[0] }, {
        model: "claude-opus-5-5",
        input_tokens: 1200,
        output_tokens: 300,
        cost_nano_usd: 10_800_000,
        estimated: 0,
      });
    } finally {
      db.close();
    }
    const database = readFileSync(join(dataDir, "omnia.db"));
    assert.ok(!database.includes(TEST_KEY), "the key is not in the database");
    for (const file of readdirSync(join(dataDir, "logs"))) {
      const text = readFileSync(join(dataDir, "logs", file), "utf8");
      assert.ok(!text.includes(TEST_KEY), `${file} contains the API key`);
      assert.ok(!text.includes(planted), `${file} contains message text`);
    }
  });

  it("blocks cloud requests over the cap while local chat keeps working", async () => {
    const dataDir = freshDataDir();
    const app = await launch(dataDir, { OMNIA_E2E_ANTHROPIC_URL: anthropic.url });
    try {
      const { page } = app;
      await setUp(page);
      // Lower the cap to one cent: lowering never asks.
      await page.getByRole("button", { name: /Settings/ }).click();
      await page.getByLabel("Monthly cap (US$)").fill("0.01");
      await page.getByRole("button", { name: "Save cap" }).click();
      await page.getByText(/\$0\.00 spent of \$0\.01 this month/).waitFor();
      await page.getByRole("button", { name: /^Chat/ }).click();

      const before = anthropic.messageRequests().length;
      await page.getByRole("combobox").selectOption("cloud claude-sonnet-5-5");
      await send(page, "Too expensive?");
      await page.getByRole("alert").getByText(/only \$0\.01 is left/).waitFor();
      assert.equal(await consent(page).count(), 0, "nothing on the consent screen can bypass the cap");
      assert.equal(anthropic.messageRequests().length, before);

      await page.getByRole("combobox").selectOption("qwen3:8b");
      await send(page, "Local still works");
      await messages(page).getByText("Hello from the mock.").waitFor();
    } finally {
      await app.close();
    }
  });
});
