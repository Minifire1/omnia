# V1 plan

Approved on 8 December 2026. This is the repository copy of the plan. When the plan changes,
update this file in the same pull request.

V1 is a Windows desktop app that does three things well: chat with a local Ollama model or one
cloud provider, keep local Markdown notes with full-text search, and enforce a basic permission
model so nothing leaves the PC without a per-request approval that shows exactly what will be sent.

It proves the three ideas the rest of OMNIA depends on: **local-first AI**, **explicit consent
before data leaves the PC**, and **permissions enforced in the Rust core rather than the UI**.

## In V1

| Area | Included |
| --- | --- |
| Platform | Windows 10/11 x64, Tauri 2 + React/TypeScript + Rust core, SQLite, one monorepo, English UI. |
| App shell | Sidebar with Chat, Notes and Settings, resizable panes, keyboard navigation, light and dark themes. |
| Chat | Multiple conversations, streamed replies, stop, rename, delete, title search. Chat history stays local and never becomes memory. |
| Local models | Ollama on localhost: detect it, list installed models, pick one per conversation. Works fully offline. Ollama is installed and managed by the user. |
| Cloud models | Anthropic Claude, one API key, stored in Windows Credential Manager. |
| Model router | Rules only: local by default, per-conversation override, cloud only as a proposal the user approves. Explains each choice in one line. |
| Consent | Per-request approval showing the exact payload, target model and estimated cost. Never remembered as a blanket "allow". |
| Spending | A monthly cap. A request whose estimate would exceed it is blocked; raising the cap is a critical action. |
| Notes | Markdown text stored in SQLite with version history and `.md` export, folders, Tiptap editor, full-text search, attach a note to a chat. |
| Permissions | Capability checks in the core for every file, network and provider action. Locked-down Tauri capabilities. Append-only, hash-chained audit log with a viewer. |
| Data safety | No silent overwrites, a rebuildable search index, export of all data as a ZIP (API keys excluded). |
| Release | Unsigned `.msi` built by CI, short user guide. |

## Not in V1

- Agents, orchestrator, skills, automations.
- Agent, Code and Research modes; web search and browser.
- More than one cloud provider; full Model Hub and Provider Hub; benchmarks.
- Semantic search, knowledge graph, canvas, backlinks, AI-written notes or memory.
- Linked external folders, file manager, non-Markdown formats.
- Sync, home server/NAS, LAN, collaboration, organizations.
- Password manager, vault, master password, encryption at rest.
- Autostart, tray, background tasks, in-app updates, portable build.
- Linux, mobile, voice, multimedia, 3D, science, finance, calendar, study tools.

## Milestones

Every milestone ends with an installable build. M2 comes before M3 on purpose, so cloud consent is
built on the permission model rather than added afterwards. M4 depends only on M0 and M2 and can run
alongside M3.

| Milestone | Objective |
| --- | --- |
| **M0 Foundations** | An empty shell that installs, starts, stores data and passes CI on Windows. Design tokens written down in `docs/design.md`. Webview locked down to typed core commands. |
| **M1 Local chat** | Chat with any installed Ollama model, fully offline, conversations saved locally, every failure explained. No request leaves localhost. |
| **M2 Permissions and audit** | One `authorize()` path in the core for every sensitive action; ordinary, sensitive and critical tiers; revocable grants; hash-chained audit log. |
| **M3 Cloud, router and consent** | Anthropic adapter, rule-based router, consent screen showing the full payload, payload hash checked before sending, usage records and the monthly cap. |
| **M4 Notes and search** | Notes in SQLite with history, Tiptap editor, conflict-safe saving, FTS5 search with Ctrl+K, rebuildable index, `.md` export. |
| **M5 Integration and release** | Attach notes to chats under consent, save a reply as a note, full export, first-run flow, diagnostics, accessibility pass, release. |

No dates are set. They will be proposed once M0 shows real velocity.

## Quality gates

A milestone is done only when all of these hold on its merge commit:

- CI is green on Windows: format, lint with warnings as errors, unit, integration and end-to-end tests.
- Each acceptance criterion has a passing test or a recorded manual check.
- The CI-built `.msi` installs and opens on a clean machine, and data from the previous milestone migrates without loss.
- No new dependency without a one-line reason; `cargo audit` and `pnpm audit` show no high or critical issues.
- Logs and audit contain none of the secrets or message text planted by the tests.
- `docs/` is updated where behaviour or architecture changed.
- A short verification report lists what was tested, what was checked by hand and known limitations.

## Decisions taken with the plan

| Question | Decision |
| --- | --- |
| First cloud provider | Anthropic Claude |
| Where the API key lives | Windows Credential Manager |
| Code signing | Unsigned for V1; SmartScreen will warn |
| Encryption at rest | None in V1; arrives with the vault |
| Linking an existing notes folder | Not in V1; OMNIA's data folder only |
| Spending cap | Yes, one monthly cap |
| Target date | None yet |
