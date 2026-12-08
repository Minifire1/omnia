import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { App } from "../App";
import { fakeCore, INFO } from "../test/fakeCore";

async function openSettings() {
  const user = userEvent.setup();
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "New conversation" });
  await user.click(screen.getByRole("button", { name: /Settings/ }));
  return user;
}

const auditTable = () => within(screen.getByRole("table", { name: "Audit entries" }));

describe("permissions and audit log", () => {
  it("lists standing permissions and revokes them", async () => {
    const core = fakeCore({
      grants: [
        {
          id: "g1",
          subject: "user",
          action: "conversation.delete",
          label: "Delete conversations",
          resource: "*",
          scope: "always",
          conversation: null,
          createdAt: "2026-12-08T10:00:00.000Z",
          expiresAt: null,
        },
      ],
    });
    const user = await openSettings();
    const table = within(await screen.findByRole("table", { name: "Standing permissions" }));
    expect(table.getByText("Delete conversations")).toBeInTheDocument();
    expect(table.getByText("Any conversation")).toBeInTheDocument();

    await user.click(table.getByRole("button", { name: "Revoke: Delete conversations" }));
    expect(await screen.findByText(/No standing permissions/)).toBeInTheDocument();
    expect(core.grants()).toEqual([]);
    // The revoke itself is recorded, and the open viewer shows it.
    expect(await auditTable().findByText("permission.revoke")).toBeInTheDocument();
  });

  it("shows decisions newest first, filters them and updates as settings change", async () => {
    fakeCore();
    const user = await openSettings();
    expect(await screen.findByText("Nothing recorded yet.")).toBeInTheDocument();

    await user.click(screen.getByRole("radio", { name: "Dark" }));
    await user.click(screen.getByRole("radio", { name: "Light" }));
    await waitFor(() => {
      expect(auditTable().getAllByRole("row")).toHaveLength(3); // header + 2
    });
    const [, first] = auditTable().getAllByRole("row");
    if (!first) throw new Error("no rows");
    expect(within(first).getByText("2")).toBeInTheDocument();
    expect(within(first).getByText("settings.write")).toBeInTheDocument();

    await user.selectOptions(screen.getByRole("combobox", { name: "Decision" }), "deny");
    expect(await screen.findByText("No entries match these filters.")).toBeInTheDocument();
    await user.selectOptions(screen.getByRole("combobox", { name: "Decision" }), "allow");
    await waitFor(() => {
      expect(auditTable().getAllByRole("row")).toHaveLength(3);
    });
  });

  it("asks before exporting and shows where the file went", async () => {
    fakeCore();
    const user = await openSettings();
    await user.click(await screen.findByRole("button", { name: "Export CSV…" }));
    const prompt = within(await screen.findByRole("dialog", { name: "Export data" }));
    expect(prompt.getByText("data.export")).toBeInTheDocument();
    await user.click(prompt.getByRole("button", { name: "Allow once" }));
    expect(await screen.findByRole("status")).toHaveTextContent(`${INFO.dataDir}\\exports\\audit-log.csv`);
    expect(await auditTable().findByText("approved once")).toBeInTheDocument();
  });

  it("reports a broken chain in Settings and the status bar", async () => {
    fakeCore({
      auditChain: {
        intact: false,
        rows: 12,
        problem: "Entry 7 no longer matches what was written: it was edited, or entries were moved.",
        problemSeq: 7,
        checkedAt: "2026-12-08T10:00:00.000Z",
      },
    });
    await openSettings();
    expect(screen.getByText("audit chain broken")).toBeInTheDocument();
    expect(await screen.findByRole("alert")).toHaveTextContent("Chain broken: Entry 7 no longer matches");
  });
});
