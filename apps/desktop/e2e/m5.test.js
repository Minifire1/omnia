// End-to-end checks of the M5 acceptance criteria against the built app:
// the welcome page on a new data folder, a note attached to a chat message
// (against the fake Ollama), a reply saved as a note, the full export ZIP,
// diagnostics, and an axe accessibility scan of every main screen in both
// themes inside the real WebView2.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, describe, it } from "node:test";

import { launch } from "./harness.js";
import { startMockOllama } from "./mock-ollama.js";

const require = createRequire(import.meta.url);
const AXE_SOURCE = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");

const created = [];
let ollama;

function tempDir() {
  const dir = mkdtempSync(join(tmpdir(), "omnia-e2e-"));
  created.push(dir);
  return dir;
}

function freshDataDir() {
  return join(tempDir(), "data");
}

before(async () => {
  ollama = await startMockOllama();
});

after(async () => {
  await ollama?.close();
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

async function setOllamaAddress(page, url) {
  await page.getByRole("button", { name: /^Settings/ }).click();
  await page.getByRole("textbox", { name: "Ollama address" }).fill(url);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.waitForFunction(() => {
    const button = [...document.querySelectorAll("button")].find((b) => b.textContent === "Save");
    return button?.disabled === true;
  });
}

async function allowOnce(page, title) {
  const dialog = page.getByRole("dialog", { name: title });
  await dialog.getByRole("button", { name: "Allow once" }).click();
  await dialog.waitFor({ state: "detached" });
}

async function newNote(page, title, text) {
  await page.getByRole("button", { name: /^Notes/ }).click();
  await page.getByRole("button", { name: "New note", exact: true }).first().click();
  await page.getByRole("textbox", { name: "Note title" }).fill(title);
  await page.keyboard.press("Enter");
  await page.keyboard.type(text);
  await page.getByText(/^Saved .* · rev \d+$/).waitFor();
}

/** The path at the end of "Export saved: 7 files, 12 KB, in C:\…\x.zip". */
async function savedPath(page, what) {
  const text = await page.getByText(new RegExp(`^${what} saved: `)).textContent();
  return text.replace(/^.* in /, "");
}

function unzip(zip) {
  const dir = tempDir();
  // Windows' own bsdtar reads ZIP files. Expand-Archive is avoided: on the
  // hosted runner Windows PowerShell loads PowerShell 7's Archive module,
  // which then fails.
  const tar = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  const result = spawnSync(tar, ["-xf", zip, "-C", dir], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.ok(readdirSync(dir).length > 0, `nothing was extracted: ${result.stdout} ${result.stderr}`);
  return dir;
}

/**
 * Runs axe-core in the page. It is injected over the DevTools protocol, which
 * the app's content security policy (script-src 'self') does not apply to.
 */
async function axe(page, label) {
  const cdp = await page.context().newCDPSession(page);
  try {
    await cdp.send("Runtime.evaluate", { expression: AXE_SOURCE });
  } finally {
    await cdp.detach();
  }
  const violations = await page.evaluate(async () => {
    const result = await window.axe.run(document, { resultTypes: ["violations"] });
    return result.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target.join(" ")).join(", ")})`);
  });
  assert.deepEqual(violations, [], `${label}: accessibility problems`);
}

describe("M5 integration", () => {
  it("welcomes a new data folder once", async () => {
    const dataDir = freshDataDir();
    let app = await launch(dataDir, {}, { keepWelcome: true });
    try {
      const { page } = app;
      await page.getByRole("heading", { level: 1, name: "Welcome to OMNIA" }).waitFor();
      await axe(page, "welcome");
      await page.getByRole("button", { name: "Start using OMNIA" }).click();
      await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
    } finally {
      await app.close();
    }
    app = await launch(dataDir, {}, { keepWelcome: true });
    try {
      assert.equal(await app.page.locator("main.welcome").count(), 0, "the welcome page came back");
    } finally {
      await app.close();
    }
  });

  it("sends an attached note with a message, saves the reply as a note and records the share", async () => {
    const dataDir = freshDataDir();
    const planted = "PLANTED-ATTACHED-NOTE-71b2";
    ollama.script({ content: ["Leave ", "on Friday."] });
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await setOllamaAddress(page, ollama.url);
      await newNote(page, "Trip plan", `Fly to Rome on Friday ${planted}`);
      await page.getByRole("button", { name: "Ask in chat" }).click();
      await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
      await page.getByRole("list", { name: "Attached notes" }).getByText("Trip plan").waitFor();
      await page.getByText("ollama 0.0.0-mock · 2 models").waitFor();

      await page.getByRole("textbox", { name: "Message" }).fill("When do I leave?");
      await page.keyboard.press("Enter");
      const messages = page.getByRole("list", { name: "Messages" });
      await messages.getByText("Leave on Friday.").waitFor();
      await messages.getByRole("list", { name: "Notes sent with this message" }).getByText("Trip plan").waitFor();

      const sent = ollama.chatRequests.at(-1).messages;
      assert.equal(sent.length, 1);
      assert.equal(sent[0].role, "user");
      assert.equal(sent[0].content, `<note title="Trip plan">\nFly to Rome on Friday ${planted}\n</note>\n\nWhen do I leave?`);

      await messages.getByRole("button", { name: "Save as note" }).click();
      await messages.getByText("Saved as the note “When do I leave?”").waitFor();
      await messages.getByRole("button", { name: "Open note" }).click();
      assert.equal(await page.getByRole("textbox", { name: "Note title" }).inputValue(), "When do I leave?");
    } finally {
      await app.close();
    }

    const db = new DatabaseSync(join(dataDir, "omnia.db"), { readOnly: true });
    try {
      const notes = db.prepare("SELECT title, body FROM notes ORDER BY num").all();
      assert.deepEqual(
        notes.map((n) => n.title),
        ["Trip plan", "When do I leave?"],
      );
      assert.equal(notes[1].body, "Leave on Friday.");
      const attachment = db.prepare("SELECT title, revision FROM message_attachments").get();
      assert.equal(attachment.title, "Trip plan");
      const audit = db.prepare("SELECT action, resource, decision FROM audit_log").all();
      assert.ok(audit.some((r) => r.action === "note.share" && r.decision === "allow"), "the share was not recorded");
      assert.ok(!JSON.stringify(audit).includes(planted), "the audit log holds note text");
    } finally {
      db.close();
    }
    for (const name of readdirSync(join(dataDir, "logs"))) {
      assert.ok(!readFileSync(join(dataDir, "logs", name), "utf8").includes(planted), `${name} contains note text`);
    }
  });

  it("exports everything to a ZIP that opens, and saves a diagnostics report without content", async () => {
    const dataDir = freshDataDir();
    const planted = "PLANTED-EXPORT-NOTE-0c44";
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await newNote(page, "Export me", planted);
      await page.getByRole("button", { name: /^Settings/ }).click();

      await page.getByRole("button", { name: "Export everything" }).click();
      await allowOnce(page, "Export data");
      const zip = await savedPath(page, "Export");
      assert.ok(zip.startsWith(join(dataDir, "exports")), zip);
      const out = unzip(zip);
      for (const name of ["README.txt", "manifest.json", "omnia.db", "audit-log.csv"]) {
        assert.ok(existsSync(join(out, name)), `${name} missing from the export: ${readdirSync(out).join(", ")}`);
      }
      assert.match(readFileSync(join(out, "notes", "Export me.md"), "utf8"), new RegExp(planted));
      const manifest = JSON.parse(readFileSync(join(out, "manifest.json"), "utf8"));
      assert.equal(manifest.format, "omnia-export-v1");
      const copy = new DatabaseSync(join(out, "omnia.db"), { readOnly: true });
      try {
        assert.equal(copy.prepare("SELECT count(*) AS n FROM notes").get().n, 1);
      } finally {
        copy.close();
      }

      await page.getByRole("button", { name: "Run checks" }).click();
      await page.getByText(/^No problems found/).waitFor();
      await page.getByRole("button", { name: "Save report with logs" }).click();
      await allowOnce(page, "Export data");
      const reportZip = await savedPath(page, "Report");
      const report = unzip(reportZip);
      const text = readFileSync(join(report, "report.txt"), "utf8");
      assert.match(text, /Version: +1\.1\.1 /);
      assert.ok(!text.includes(planted) && !text.includes("Export me"), "the report holds note content");
    } finally {
      await app.close();
    }
  });

  it("passes an axe scan of chat, notes and settings in both themes", async () => {
    const dataDir = freshDataDir();
    const app = await launch(dataDir);
    try {
      const { page } = app;
      await newNote(page, "Scan", "Some **bold** text");
      for (const theme of ["Light", "Dark"]) {
        await page.getByRole("button", { name: /^Settings/ }).click();
        await page.getByRole("radio", { name: theme }).click();
        await page.getByRole("button", { name: "Run checks" }).or(page.getByRole("button", { name: "Run checks again" })).click();
        await page.getByText(/^No problems found/).waitFor();
        await axe(page, `${theme} settings`);

        await page.getByRole("button", { name: /^Chat/ }).click();
        await page.getByRole("heading", { level: 1, name: "New conversation" }).waitFor();
        await axe(page, `${theme} chat`);
        await page.getByRole("button", { name: "Attach note" }).click();
        await page.getByRole("dialog", { name: "Attach a note" }).getByRole("option").first().waitFor();
        await axe(page, `${theme} attach picker`);
        await page.keyboard.press("Escape");

        await page.getByRole("button", { name: /^Notes/ }).click();
        await page.getByRole("button", { name: /Scan/ }).first().click();
        await page.getByLabel("Note text").locator("strong").waitFor();
        await axe(page, `${theme} notes`);
      }
    } finally {
      await app.close();
    }
  });
});
