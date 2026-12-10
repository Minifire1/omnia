// End-to-end checks of the M4 acceptance criteria against the built app:
// writing a note in the real editor, Markdown kept in the database, Ctrl+K
// search across a restart, export and delete through the permission prompt,
// the search index rebuilt when it is lost, and note text kept out of the
// logs and the audit log.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, describe, it } from "node:test";

import { launch } from "./harness.js";

const created = [];

function freshDataDir() {
  const dir = mkdtempSync(join(tmpdir(), "omnia-e2e-"));
  created.push(dir);
  return join(dir, "data");
}

after(() => {
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

async function openNotes(page) {
  await page.getByRole("button", { name: /^Notes/ }).click();
  await page.getByRole("heading", { level: 1, name: "Notes" }).waitFor();
}

/** Ctrl+K, type, Enter: opens the best match. */
async function search(page, words) {
  await page.keyboard.press("Control+k");
  const box = page.getByRole("combobox", { name: "Search notes" });
  await box.fill(words);
  await page.getByRole("listbox", { name: "Matching notes" }).getByRole("option").first().waitFor();
  await page.keyboard.press("Enter");
  await box.waitFor({ state: "detached" });
}

async function allowOnce(page, title) {
  const dialog = page.getByRole("dialog", { name: title });
  await dialog.getByRole("button", { name: "Allow once" }).click();
  await dialog.waitFor({ state: "detached" });
}

describe("M4 notes and search", () => {
  it("saves Markdown from the editor, finds it after a restart, exports and deletes it, and logs none of it", async () => {
    const dataDir = freshDataDir();
    const planted = "PLANTED-NOTE-TEXT-3d9a";
    let app = await launch(dataDir);
    try {
      const { page } = app;
      await openNotes(page);
      await page.getByRole("button", { name: "New note", exact: true }).first().click();
      const title = page.getByRole("textbox", { name: "Note title" });
      await title.fill(`Launch ${planted}`);
      await page.keyboard.press("Enter"); // moves to the text
      // Markdown shortcuts typed into the editor become formatting.
      await page.keyboard.type("## Plan\nShip **M4** today ");
      await page.keyboard.type(planted);
      const body = page.getByLabel("Note text");
      await body.getByRole("heading", { level: 2, name: "Plan" }).waitFor();
      await body.locator("strong", { hasText: "M4" }).waitFor();
      await page.getByText(/^Saved .* · rev \d+$/).waitFor();
    } finally {
      await app.close();
    }

    const db = new DatabaseSync(join(dataDir, "omnia.db"));
    const row = db.prepare("SELECT title, body FROM notes").get();
    db.close();
    assert.equal(row.title, `Launch ${planted}`);
    assert.equal(row.body, `## Plan\n\nShip **M4** today ${planted}`);

    app = await launch(dataDir);
    try {
      const { page } = app;
      await search(page, planted.toLowerCase().slice(0, 12));
      assert.equal(await page.getByRole("textbox", { name: "Note title" }).inputValue(), `Launch ${planted}`);
      await page.getByLabel("Note text").getByRole("heading", { level: 2, name: "Plan" }).waitFor();

      await page.getByRole("button", { name: "Export .md" }).click();
      await allowOnce(page, "Export data");
      const saved = await page.getByText(/^Saved to /).textContent();
      const file = saved.replace(/^Saved to /, "");
      assert.ok(file.startsWith(join(dataDir, "exports")), file);
      assert.equal(readFileSync(file, "utf8"), `# Launch ${planted}\n\n## Plan\n\nShip **M4** today ${planted}\n`);

      // The trash keeps the note but takes it out of search.
      await page.getByRole("button", { name: "Move to trash" }).click();
      await page.getByRole("textbox", { name: "Note title" }).waitFor({ state: "detached" });
      await page.keyboard.press("Control+k");
      await page.getByRole("combobox", { name: "Search notes" }).fill(planted.toLowerCase().slice(0, 12));
      await page.getByText(/^No note contains every word/).waitFor();
      await page.keyboard.press("Escape");

      await page.getByRole("button", { name: /^Trash/ }).click();
      await page.getByRole("button", { name: `Delete Launch ${planted} for good` }).click();
      await allowOnce(page, "Delete a note");
      await page.getByText(/^The trash is empty/).waitFor();
    } finally {
      await app.close();
    }

    const audit = new DatabaseSync(join(dataDir, "omnia.db"));
    const rows = audit.prepare("SELECT * FROM audit_log").all();
    audit.close();
    assert.ok(rows.some((r) => r.action === "note.write" && r.decision === "allow"));
    assert.ok(rows.some((r) => r.action === "note.delete" && r.decision === "allow"));
    assert.ok(rows.some((r) => r.action === "data.export" && r.resource === "notes"));
    assert.ok(!JSON.stringify(rows).includes(planted), "the audit log holds no note title or text");
    for (const name of readdirSync(join(dataDir, "logs"))) {
      const text = readFileSync(join(dataDir, "logs", name), "utf8");
      assert.ok(!text.includes(planted), `${name} contains note text`);
    }
  });

  it("rebuilds a lost search index when it starts", async () => {
    const dataDir = freshDataDir();
    let app = await launch(dataDir);
    try {
      const { page } = app;
      await openNotes(page);
      await page.getByRole("button", { name: "New note", exact: true }).first().click();
      await page.getByRole("textbox", { name: "Note title" }).fill("Garden");
      await page.keyboard.press("Enter");
      await page.keyboard.type("tomatoes and basil");
      await page.getByText(/^Saved .* · rev \d+$/).waitFor();
    } finally {
      await app.close();
    }

    for (const name of ["index.db", "index.db-wal", "index.db-shm"]) {
      rmSync(join(dataDir, name), { force: true });
    }
    assert.ok(!existsSync(join(dataDir, "index.db")));

    app = await launch(dataDir);
    try {
      const { page } = app;
      await search(page, "tomato");
      assert.equal(await page.getByRole("textbox", { name: "Note title" }).inputValue(), "Garden");
    } finally {
      await app.close();
    }
    assert.ok(existsSync(join(dataDir, "index.db")));
  });
});
