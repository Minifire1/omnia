// Launches OMNIA and attaches Playwright to its WebView2 window over the
// Chrome DevTools Protocol. Windows only. The executable must be a test build
// (cargo feature `e2e-devtools`), which opens the DevTools port named in
// OMNIA_E2E_DEVTOOLS_PORT; the shipped app never does.

import { spawn, spawnSync } from "node:child_process";
import { createServer } from "node:net";

import { chromium } from "playwright-core";

export const EXE = process.env.OMNIA_E2E_EXE ?? "";

async function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() => {
        resolve(typeof address === "object" && address ? address.port : 0);
      });
    });
  });
}

async function waitFor(check, timeoutMs, what) {
  const deadline = Date.now() + timeoutMs;
  let lastError;
  while (Date.now() < deadline) {
    try {
      const value = await check();
      if (value) return value;
    } catch (e) {
      lastError = e;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`timed out waiting for ${what}${lastError ? `: ${String(lastError)}` : ""}`);
}

/**
 * Starts OMNIA. `dataDir` sets OMNIA_DATA_DIR; pass null to use the real
 * default location. Returns the page plus the time until the sidebar showed.
 */
export async function launch(dataDir) {
  if (!EXE) throw new Error("set OMNIA_E2E_EXE to the omnia.exe to test");
  const port = await freePort();
  const env = { ...process.env, OMNIA_E2E_DEVTOOLS_PORT: String(port) };
  if (dataDir === null) delete env.OMNIA_DATA_DIR;
  else env.OMNIA_DATA_DIR = dataDir;

  const startedAt = performance.now();
  const child = spawn(EXE, [], { env, stdio: "ignore" });
  let exitCode;
  const exited = new Promise((resolve) =>
    child.once("exit", (code) => {
      exitCode = code;
      resolve();
    }),
  );
  let browser;

  async function close() {
    await browser?.close().catch(() => undefined);
    // Ends omnia.exe and its WebView2 child processes.
    if (exitCode === undefined) spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
    await exited;
  }

  try {
    const endpoint = `http://127.0.0.1:${port}`;
    await waitFor(
      async () => {
        if (exitCode !== undefined) throw new Error(`omnia.exe exited early with code ${exitCode}`);
        return (await fetch(`${endpoint}/json/version`)).ok;
      },
      30_000,
      "the WebView2 DevTools port (is this an e2e-devtools build?)",
    );
    browser = await chromium.connectOverCDP(endpoint);
    const page = await waitFor(
      () => browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().includes("tauri.localhost")),
      15_000,
      "the OMNIA page",
    );
    await page.waitForSelector("nav[aria-label='Sections'], main.fatal", { timeout: 15_000 });
    const startupMs = performance.now() - startedAt;
    return { page, startupMs, close };
  } catch (error) {
    // Never leave the app running: it would hold files open and keep node alive.
    await close();
    throw error;
  }
}
