// End-to-end checks of v1.1.1 (chat essentials) against the built app and
// the fake Ollama: copy, regenerate, edit and resend, the reply length
// setting and continuing a reply cut off at its limit. Cloud consent for
// these actions is covered by the Rust API tests (crates/api/tests/actions.rs).
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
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

function messages(page) {
  return page.getByRole("list", { name: "Messages" });
}

/** The actions under the last of your messages or the last reply. */
function actions(page, kind) {
  return messages(page).getByRole("group", { name: kind }).last();
}

describe("v1.1.1 chat essentials", () => {
  it("copies, regenerates, edits and resends, and continues a cut-off reply", async () => {
    const dataDir = freshDataDir();
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await page.getByRole("button", { name: /Settings/ }).click();
      await page.getByRole("textbox", { name: "Ollama address" }).fill(ollama.url);
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await page.getByRole("table", { name: "Installed models" }).getByText("qwen3:8b").waitFor();
      await page.getByRole("button", { name: /^Chat/ }).click();
      await page.getByRole("combobox").selectOption("qwen3:8b");

      await send(page, "Tell me a joke");
      await messages(page).getByText("Hello from the mock.").waitFor();

      // Copy shows that it worked.
      await actions(page, "Reply").getByRole("button", { name: "Copy" }).click();
      await actions(page, "Reply").getByRole("button", { name: "Copied" }).waitFor();

      // Regenerate replaces the reply, and the old one is not sent back.
      ollama.script({ content: ["A ", "better joke."] });
      await actions(page, "Reply").getByRole("button", { name: "Regenerate" }).click();
      await messages(page).getByText("A better joke.").waitFor();
      assert.equal(await messages(page).getByText("Hello from the mock.").count(), 0);
      assert.deepEqual(ollama.chatRequests.at(-1).messages, [{ role: "user", content: "Tell me a joke" }]);

      // Edit and resend replaces the message and its reply.
      await actions(page, "Your message").getByRole("button", { name: "Edit" }).click();
      await messages(page).getByRole("textbox", { name: "Edit message" }).fill("Tell me a pun");
      ollama.script({ content: ["A pun."] });
      await page.keyboard.press("Enter");
      await messages(page).getByText("A pun.").waitFor();
      assert.equal(await messages(page).getByRole("listitem").count(), 2);
      assert.deepEqual(ollama.chatRequests.at(-1).messages, [{ role: "user", content: "Tell me a pun" }]);

      // Short replies: an instruction and a limit go with every request.
      await page.getByRole("button", { name: /Settings/ }).click();
      await page.getByRole("group", { name: "Reply length" }).getByRole("radio", { name: "Short" }).check();
      await page.getByText(/answer in a few sentences/).waitFor();
      await page.getByRole("button", { name: /^Chat/ }).click();
      await page.getByRole("list", { name: "Conversations" }).getByRole("button", { name: /Tell me a joke/ }).click();
      await messages(page).getByText("A pun.").waitFor();

      ollama.script({ content: ["The story ", "begins"], doneReason: "length" });
      await send(page, "Tell me a long story");
      await messages(page).getByText("Cut off at the reply length limit.").waitFor();
      const short = ollama.chatRequests.at(-1);
      assert.equal(short.options.num_predict, 4096);
      assert.equal(short.messages[0].role, "system");
      assert.match(short.messages[0].content, /Keep your replies short/);

      // Continue adds to the same reply.
      ollama.script({ content: [" at dawn."] });
      await messages(page).getByRole("button", { name: "Continue" }).click();
      await messages(page).getByText("The story begins at dawn.").waitFor();
      assert.equal(await messages(page).getByText("Cut off at the reply length limit.").count(), 0);
      const continued = ollama.chatRequests.at(-1).messages;
      assert.deepEqual(continued.at(-2), { role: "assistant", content: "The story begins" });
      assert.match(continued.at(-1).content, /cut off/);
      assert.equal(await messages(page).getByRole("listitem").count(), 4);
    } finally {
      await app.close();
    }

    // The database holds the edited conversation and the continued reply,
    // and the reply length is a recorded settings change.
    const db = new DatabaseSync(join(dataDir, "omnia.db"), { readOnly: true });
    try {
      const rows = db.prepare("SELECT role, content, cut_off FROM messages ORDER BY rowid").all();
      assert.deepEqual(
        rows.map((r) => [r.role, r.content, r.cut_off]),
        [
          ["user", "Tell me a pun", 0],
          ["assistant", "A pun.", 0],
          ["user", "Tell me a long story", 0],
          ["assistant", "The story begins at dawn.", 0],
        ],
      );
      const audit = db.prepare("SELECT action, resource FROM audit_log WHERE resource = 'chat.reply_length'").all();
      assert.equal(audit.length, 1);
    } finally {
      db.close();
    }
  });
});
