import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import type { ApiError, AppInfo, ThemePreference } from "./api/client";

const INFO: AppInfo = {
  apiVersion: 1,
  appVersion: "0.1.0",
  schemaVersion: 1,
  dataDir: "C:\\Users\\test\\AppData\\Local\\OMNIA",
  logsDir: "C:\\Users\\test\\AppData\\Local\\OMNIA\\logs",
};

/**
 * A fake core that records calls and keeps the theme like the real one.
 * Errors are thrown as plain objects because that is how Tauri rejects a
 * command that returned `Err(ApiError)`.
 */
/* eslint-disable @typescript-eslint/only-throw-error */
function fakeCore(options: { startupError?: ApiError; setThemeError?: ApiError } = {}) {
  let theme: ThemePreference = "system";
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (options.startupError) throw options.startupError;
    switch (cmd) {
      case "app_info":
        return INFO;
      case "preferences":
        return { theme };
      case "set_theme":
        if (options.setThemeError) throw options.setThemeError;
        theme = (args as { theme: ThemePreference }).theme;
        return { theme };
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  });
  return { calls };
}
/* eslint-enable @typescript-eslint/only-throw-error */

describe("app shell", () => {
  it("opens on Chat with the three sections in the sidebar", async () => {
    fakeCore();
    render(<App />);

    const nav = screen.getByRole("navigation", { name: "Sections" });
    const items = within(nav).getAllByRole("button");
    expect(items.map((b) => b.textContent)).toEqual(["ChatCtrl 1", "NotesCtrl 2", "SettingsCtrl 3"]);
    expect(await screen.findByRole("heading", { level: 1, name: "No conversations yet" })).toBeInTheDocument();
    expect(within(nav).getByRole("button", { name: /Chat/ })).toHaveAttribute("aria-current", "page");
    expect(screen.getByText("OMNIA 0.1.0")).toBeInTheDocument();
  });

  it("switches sections by click and by Ctrl+digit, focusing the heading from the keyboard", async () => {
    fakeCore();
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "No conversations yet" });

    await user.click(screen.getByRole("button", { name: /Notes/ }));
    expect(screen.getByRole("heading", { level: 1, name: "No notes yet" })).toBeInTheDocument();

    await user.keyboard("{Control>}3{/Control}");
    const heading = screen.getByRole("heading", { level: 1, name: "Settings" });
    expect(heading).toHaveFocus();
    expect(screen.getByText(INFO.dataDir)).toBeInTheDocument();
  });

  it("keeps a logical tab order: sections in order, then the page", async () => {
    fakeCore();
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "No conversations yet" });

    await user.tab();
    expect(screen.getByRole("button", { name: /Chat/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: /Notes/ })).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("button", { name: /Settings/ })).toHaveFocus();
  });

  it("saves the theme through the core and applies it", async () => {
    const { calls } = fakeCore();
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "No conversations yet" });
    expect(document.documentElement.dataset.theme).toBe("light"); // system, and the mock reports light

    await user.click(screen.getByRole("button", { name: /Settings/ }));
    await user.click(screen.getByRole("radio", { name: "Dark" }));

    expect(calls).toContainEqual({ cmd: "set_theme", args: { theme: "dark" } });
    expect(screen.getByRole("radio", { name: "Dark" })).toBeChecked();
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("explains a failed theme save and keeps the previous choice", async () => {
    fakeCore({ setThemeError: { code: "storage", message: "disk is full" } });
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "No conversations yet" });
    await user.click(screen.getByRole("button", { name: /Settings/ }));
    await user.click(screen.getByRole("radio", { name: "Dark" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("The theme could not be saved: disk is full");
    expect(screen.getByRole("radio", { name: "System" })).toBeChecked();
  });

  it("shows a clear startup error when the database is from a newer version", async () => {
    fakeCore({
      startupError: { code: "schema_too_new", message: "the database uses schema version 9" },
    });
    render(<App />);

    expect(
      await screen.findByRole("heading", { name: "This data was saved by a newer OMNIA" }),
    ).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("the database uses schema version 9");
    expect(screen.queryByRole("navigation")).not.toBeInTheDocument();
  });
});
