import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "./App";
import { fakeCore, INFO } from "./test/fakeCore";

describe("app shell", () => {
  it("opens on Chat with the three sections in the sidebar", async () => {
    fakeCore();
    render(<App />);

    const nav = screen.getByRole("navigation", { name: "Sections" });
    const items = within(nav).getAllByRole("button");
    expect(items.map((b) => b.textContent)).toEqual(["ChatCtrl 1", "NotesCtrl 2", "SettingsCtrl 3"]);
    expect(await screen.findByRole("heading", { level: 1, name: "New conversation" })).toBeInTheDocument();
    expect(within(nav).getByRole("button", { name: /Chat/ })).toHaveAttribute("aria-current", "page");
    expect(screen.getByText("OMNIA 1.1.1")).toBeInTheDocument();
  });

  it("switches sections by click and by Ctrl+digit, focusing the heading from the keyboard", async () => {
    fakeCore();
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "New conversation" });

    await user.click(screen.getByRole("button", { name: /Notes/ }));
    expect(await screen.findByText(/No notes yet/)).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1, name: "Notes" })).toBeInTheDocument();

    await user.keyboard("{Control>}3{/Control}");
    const heading = screen.getByRole("heading", { level: 1, name: "Settings" });
    expect(heading).toHaveFocus();
    expect(screen.getByText(INFO.dataDir)).toBeInTheDocument();
  });

  it("keeps a logical tab order: sections in order, then the page", async () => {
    fakeCore();
    const user = userEvent.setup();
    render(<App />);
    await screen.findByRole("heading", { name: "New conversation" });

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
    await screen.findByRole("heading", { name: "New conversation" });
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
    await screen.findByRole("heading", { name: "New conversation" });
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
