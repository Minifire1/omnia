// End-to-end checks of the M2 acceptance criteria against the built app:
// approvals, standing permissions and revoking them, the audit log viewer
// and export, and tamper detection on the next start.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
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

async function openSettings(page) {
  await page.getByRole("button", { name: /Settings/ }).click();
  await page.getByRole("heading", { level: 1, name: "Settings" }).waitFor();
}

async function openChat(page) {
  await page.getByRole("button", { name: /^Chat/ }).click();
}

async function useMockOllama(page) {
  await openSettings(page);
  await page.getByRole("textbox", { name: "Ollama address" }).fill(ollama.url);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByRole("table", { name: "Installed models" }).getByText("qwen3:8b").waitFor();
  await openChat(page);
  await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();
}

/** Starts a new conversation with one message and waits for the reply. */
async function chatAbout(page, text) {
  await page.keyboard.press("Control+n");
  await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
  await page.getByRole("combobox").selectOption("qwen3:8b");
  await page.getByRole("textbox", { name: "Message" }).fill(text);
  await page.keyboard.press("Enter");
  await page.getByRole("list", { name: "Messages" }).getByText("Hello from the mock.").waitFor();
}

const prompt = (page) => page.getByRole("dialog", { name: "Delete a conversation" });

describe("M2 permissions and audit", () => {
  it("asks before deleting, remembers “always” until revoked, and records every decision", async () => {
    const dataDir = freshDataDir();
    const planted = "PLANTED-AUDIT-TEXT-91b2";
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await useMockOllama(page);
      await chatAbout(page, `First ${planted}`);

      // Escape denies, and nothing is deleted.
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await prompt(page).getByText(`Delete the conversation “First ${planted}”`, { exact: false }).waitFor();
      assert.equal(await page.evaluate(() => document.activeElement?.textContent), "Deny");
      await page.keyboard.press("Escape");
      await prompt(page).waitFor({ state: "detached" });
      await page.getByRole("heading", { level: 1, name: `First ${planted}` }).waitFor();

      // "Always" deletes now and stops asking.
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await prompt(page).getByRole("button", { name: "Always allow deleting conversations" }).click();
      await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
      await chatAbout(page, "Second");
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
      assert.equal(await prompt(page).count(), 0, "a standing permission does not ask");

      // Revoke it in Settings; the revoke shows in the open viewer within a second.
      await openSettings(page);
      const grants = page.getByRole("table", { name: "Standing permissions" });
      await grants.getByText("Delete conversations").waitFor();
      const audit = page.getByRole("table", { name: "Audit entries" });
      const clicked = performance.now();
      await grants.getByRole("button", { name: "Revoke: Delete conversations" }).click();
      await audit.getByText("permission.revoke").waitFor({ timeout: 1000 });
      console.log(`revoke visible in the audit viewer after ${Math.round(performance.now() - clicked)} ms`);
      await page.getByText("No standing permissions", { exact: false }).waitFor();

      // The very next delete asks again, without a restart.
      await openChat(page);
      await chatAbout(page, "Third");
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await prompt(page).getByRole("button", { name: "Deny" }).click();
      await page.getByRole("heading", { level: 1, name: "Third" }).waitFor();

      // The viewer filters by decision.
      await openSettings(page);
      await page.getByRole("combobox", { name: "Decision" }).selectOption("deny");
      const rows = page.getByRole("table", { name: "Audit entries" }).locator("tbody tr");
      await rows.nth(1).waitFor();
      await rows.nth(2).waitFor({ state: "detached" });
      assert.deepEqual(await rows.evaluateAll((trs) => trs.map((tr) => tr.getAttribute("data-decision"))), [
        "deny",
        "deny",
      ]);

      // Export asks, then writes a CSV in the data folder.
      await page.getByRole("button", { name: "Export CSV…" }).click();
      await page.getByRole("dialog", { name: "Export data" }).getByRole("button", { name: "Allow once" }).click();
      await page.getByRole("status").getByText("exports", { exact: false }).waitFor();
    } finally {
      await app.close();
    }

    const exports = readdirSync(join(dataDir, "exports"));
    assert.equal(exports.length, 1);
    const csv = readFileSync(join(dataDir, "exports", exports[0]), "utf8");
    assert.match(csv, /^seq,time_utc,subject,action,resource/);
    assert.match(csv, /conversation\.delete,.*,deny,denied by user/);
    assert.match(csv, /permission\.grant/);
    assert.ok(!csv.includes(planted), "the export contains conversation text");

    const db = new DatabaseSync(join(dataDir, "omnia.db"), { readOnly: true });
    try {
      const rows = db.prepare("SELECT action, decision, reason FROM audit_log ORDER BY seq").all();
      const deletes = rows.filter((r) => r.action === "conversation.delete").map((r) => `${r.decision}: ${r.reason}`);
      assert.deepEqual(deletes.slice(0, 1), ["deny: denied by user"]);
      assert.equal(deletes.filter((d) => d.startsWith("allow: grant ")).length, 2);
      assert.ok(!JSON.stringify(db.prepare("SELECT * FROM audit_log").all()).includes(planted));
    } finally {
      db.close();
    }
    for (const file of readdirSync(join(dataDir, "logs"))) {
      assert.ok(!readFileSync(join(dataDir, "logs", file), "utf8").includes(planted), `${file} contains message text`);
    }
  });

  it("refuses forged approvals from the webview", async () => {
    const app = await launch(freshDataDir());
    try {
      const result = await app.page.evaluate(async () => {
        const invoke = window.__TAURI_INTERNALS__.invoke;
        const code = async (fn) => {
          try {
            await fn();
            return "allowed";
          } catch (e) {
            return typeof e === "object" && e ? (e.code ?? "denied") : "denied";
          }
        };
        return {
          madeUpRequest: await code(() =>
            invoke("answer_approval", {
              requestId: "made-up",
              answer: { decision: "allow", scope: "always" },
              subject: "assistant",
            }),
          ),
          directGrant: await code(() => invoke("grant", { action: "conversation.delete", scope: "always" })),
        };
      });
      assert.deepEqual(result, { madeUpRequest: "not_found", directGrant: "denied" });
    } finally {
      await app.close();
    }
  });

  it("reports an audit row edited by hand on the next start", async () => {
    const dataDir = freshDataDir();
    let app = await launch(dataDir);
    try {
      const { page } = app;
      await page.getByText("audit ok", { exact: true }).waitFor();
      await openSettings(page);
      await page.getByRole("radio", { name: "Dark" }).check();
      await page.getByRole("radio", { name: "Light" }).check();
      await page.getByRole("table", { name: "Audit entries" }).getByRole("row").nth(2).waitFor();
    } finally {
      await app.close();
    }

    // Someone edits the database with another tool while OMNIA is closed.
    const db = new DatabaseSync(join(dataDir, "omnia.db"));
    db.exec("DROP TRIGGER audit_log_no_update; UPDATE audit_log SET decision = 'deny' WHERE seq = 1;");
    db.close();

    app = await launch(dataDir);
    try {
      const { page } = app;
      await page.getByText("audit chain broken", { exact: true }).waitFor();
      await openSettings(page);
      const alert = page.getByRole("alert").filter({ hasText: "Chain broken" });
      assert.match((await alert.textContent()) ?? "", /Entry 1 no longer matches/);
    } finally {
      await app.close();
    }
  });
});
