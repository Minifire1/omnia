// End-to-end checks of the M0 acceptance criteria against the built app.
// Run with: OMNIA_E2E_EXE=<path to omnia.exe> pnpm e2e

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, describe, it } from "node:test";

import { launch } from "./harness.js";

const STARTUP_BUDGET_MS = Number(process.env.OMNIA_E2E_STARTUP_BUDGET_MS ?? 3000);
const created = [];

function freshDataDir() {
  const dir = mkdtempSync(join(tmpdir(), "omnia-e2e-"));
  created.push(dir);
  return join(dir, "data");
}

after(() => {
  for (const dir of created) rmSync(dir, { recursive: true, force: true });
});

async function activeText(page) {
  return page.evaluate(() => document.activeElement?.textContent ?? "");
}

describe("M0 shell", () => {
  it("first run: starts within budget, creates its data, and every section opens", async () => {
    const dataDir = freshDataDir();
    const app = await launch(dataDir);
    try {
      console.log(`startup to visible shell: ${Math.round(app.startupMs)} ms (budget ${STARTUP_BUDGET_MS} ms)`);
      assert.ok(app.startupMs < STARTUP_BUDGET_MS, `startup took ${Math.round(app.startupMs)} ms`);

      const { page } = app;
      await page.getByRole("heading", { level: 1, name: "No conversations yet" }).waitFor();

      for (const [button, heading] of [
        ["Notes", "No notes yet"],
        ["Settings", "Settings"],
        ["Chat", "No conversations yet"],
      ]) {
        await page.getByRole("button", { name: new RegExp(button) }).click();
        await page.getByRole("heading", { level: 1, name: heading }).waitFor();
      }

      // Keyboard: from a fresh page, Tab walks the sections in order;
      // Ctrl+digit jumps and focuses the heading.
      await page.reload();
      await page.getByRole("heading", { level: 1, name: "No conversations yet" }).waitFor();
      const order = [];
      for (let i = 0; i < 3; i++) {
        await page.keyboard.press("Tab");
        order.push(await activeText(page));
      }
      assert.deepEqual(order, ["ChatCtrl 1", "NotesCtrl 2", "SettingsCtrl 3"]);
      await page.keyboard.press("Control+3");
      assert.equal(await activeText(page), "Settings");

      assert.ok(existsSync(join(dataDir, "omnia.db")), "database created");
      const logs = readdirSync(join(dataDir, "logs")).filter((f) => f.endsWith(".log"));
      assert.equal(logs.length, 1, `log files: ${logs.join(", ")}`);
    } finally {
      await app.close();
    }
  });

  it("the webview cannot reach the network or the filesystem directly", async () => {
    const app = await launch(freshDataDir());
    try {
      const result = await app.page.evaluate(async () => {
        const internals = window.__TAURI_INTERNALS__;
        // Record what the Content Security Policy blocked, so a request that
        // merely failed to connect is not mistaken for a blocked one.
        const blocked = [];
        document.addEventListener("securitypolicyviolation", (e) => blocked.push(e.blockedURI));
        const outcome = async (fn) => {
          try {
            await fn();
            return "allowed";
          } catch {
            return "denied";
          }
        };
        return {
          apiSanityCheck: await outcome(() => internals.invoke("app_info")),
          fetchInternet: await outcome(() => fetch("https://example.com/")),
          fetchLocalhost: await outcome(() => fetch("http://127.0.0.1:11434/api/tags")),
          webSocket: await outcome(
            () =>
              new Promise((resolve, reject) => {
                const ws = new WebSocket("wss://example.com/");
                ws.onopen = resolve;
                ws.onerror = reject;
              }),
          ),
          readFile: await outcome(() => internals.invoke("plugin:fs|read_text_file", { path: "C:\\Windows\\win.ini" })),
          httpPlugin: await outcome(() =>
            internals.invoke("plugin:http|fetch", { clientConfig: { url: "https://example.com", method: "GET" } }),
          ),
          shell: await outcome(() => internals.invoke("plugin:shell|execute", { program: "cmd", args: ["/c", "echo"] })),
          blockedByCsp: await new Promise((resolve) => setTimeout(() => resolve(blocked), 250)),
        };
      });
      const { blockedByCsp, ...outcomes } = result;
      for (const origin of ["https://example.com", "http://127.0.0.1:11434", "wss://example.com"]) {
        assert.ok(
          blockedByCsp.some((uri) => uri.startsWith(origin)),
          `${origin} was not blocked by the CSP (blocked: ${blockedByCsp.join(", ")})`,
        );
      }
      assert.deepEqual(outcomes, {
        apiSanityCheck: "allowed",
        fetchInternet: "denied",
        fetchLocalhost: "denied",
        webSocket: "denied",
        readFile: "denied",
        httpPlugin: "denied",
        shell: "denied",
      });
    } finally {
      await app.close();
    }
  });

  it("a second run reuses the data folder and keeps settings", async () => {
    const dataDir = freshDataDir();
    let app = await launch(dataDir);
    try {
      await app.page.getByRole("button", { name: /Settings/ }).click();
      await app.page.getByRole("radio", { name: "Dark" }).check();
      await app.page.waitForFunction(() => document.documentElement.dataset.theme === "dark");
    } finally {
      await app.close();
    }

    app = await launch(dataDir);
    try {
      await app.page.waitForFunction(() => document.documentElement.dataset.theme === "dark");
      await app.page.getByRole("button", { name: /Settings/ }).click();
      assert.ok(await app.page.getByRole("radio", { name: "Dark" }).isChecked());
      assert.ok(await app.page.getByText(dataDir, { exact: true }).isVisible());
    } finally {
      await app.close();
    }
  });

  it("a database from a newer version is reported and left untouched", async () => {
    const dataDir = freshDataDir();
    mkdirSync(dataDir, { recursive: true });
    const dbPath = join(dataDir, "omnia.db");
    const db = new DatabaseSync(dbPath);
    db.exec("CREATE TABLE from_the_future (x INTEGER); INSERT INTO from_the_future VALUES (1); PRAGMA user_version = 999;");
    db.close();
    const hash = () => createHash("sha256").update(readFileSync(dbPath)).digest("hex");
    const before = hash();

    const app = await launch(dataDir);
    try {
      await app.page.getByRole("heading", { name: "This data was saved by a newer OMNIA" }).waitFor();
      const alert = await app.page.getByRole("alert").textContent();
      assert.match(alert ?? "", /schema version 999/);
    } finally {
      await app.close();
    }
    assert.equal(hash(), before, "database file changed");
    assert.ok(!existsSync(`${dbPath}-wal`), "a WAL file was created");
  });

  it("uses %LOCALAPPDATA%\\OMNIA when no override is set", { skip: !process.env.OMNIA_E2E_DEFAULT_LOCATION }, async () => {
    const expected = join(process.env.LOCALAPPDATA ?? "", "OMNIA");
    const app = await launch(null);
    try {
      await app.page.getByRole("button", { name: /Settings/ }).click();
      assert.ok(await app.page.getByText(expected, { exact: true }).isVisible(), `expected ${expected}`);
    } finally {
      await app.close();
    }
    assert.ok(existsSync(join(expected, "omnia.db")));
  });
});
