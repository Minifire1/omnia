# OMNIA

**A local-first AI workspace for the Windows desktop.**

OMNIA brings an AI assistant, a personal knowledge base and everyday working tools into one desktop app. It runs on your PC, works offline with local models, and never sends your data to a cloud provider without asking you first and showing exactly what will be sent.

> **Status: planning. There is no code in this repository yet.**
> V1 scope and architecture are being decided before any implementation starts. Anything below marked *planned*, *draft* or *TBD* can still change.

---

## Why OMNIA

Most AI apps are a chat box in front of someone else's server. OMNIA starts from the opposite end:

- Your PC is the main place where the work runs and where the data lives.
- Local models (through [Ollama](https://ollama.com)) are a first-class option, not a fallback.
- Cloud models are available when you want them, but each use is an explicit, informed decision.
- Notes, chats and files stay readable and exportable in open formats.

The long-term goal is a general, modular workspace rather than another chat client. V1 is deliberately much smaller (see [V1 scope](#v1-scope)).

## Core principles

These are fixed and every feature has to respect them.

1. **Local-first.** Local features keep working with no internet connection and no server.
2. **No mandatory account or proprietary cloud.** OMNIA is free to use and needs no sign-up.
3. **Consent before cloud.** Personal data, files or content are never sent to a cloud provider without approval for that specific request, with a clear view of what will be transmitted.
4. **Granular permissions.** The assistant, agents, tools and devices can only reach the resources they have been granted. Nothing can grant itself more access.
5. **Approvals by risk level.** Ordinary actions can run on their own, sensitive actions ask first, critical actions always need explicit authorisation.
6. **Traceability.** Plans, tools used, sources, changes, costs and errors are visible and auditable.
7. **Data integrity.** No silent overwrites. When a conflict is ambiguous, both versions are kept and you decide.
8. **Quality before speed.** Tests and quality gates stop unstable builds from shipping.
9. **Pragmatic modularity.** Clear module boundaries and contracts, without separate services or processes unless there is a concrete reason.
10. **The user stays in control.** Automation can suggest and optimise, but it cannot bypass permissions, spending limits or security settings.

## Long-term vision

The full product (well beyond V1) is planned to cover:

| Area | What it means |
| --- | --- |
| **AI assistant** | Chat, Agent, Code and Research modes. Local and cloud models (Anthropic, OpenAI, Google, Ollama, OpenAI-compatible endpoints). |
| **Model routing** | A router that chooses between local and cloud models by quality, latency, cost, privacy and available hardware, and explains its choice. Cloud escalation is only ever a proposal. |
| **Model Hub & Provider Hub** | Manage local models, runtimes and benchmarks; manage cloud accounts, keys, prices, budgets and limits. |
| **Multi-agent system** | A hierarchical orchestrator with specialist agents, plan approval for complex tasks, independent verification and an Agent Center to watch, pause and stop them. |
| **Knowledge Base** | A built-in, Obsidian-inspired (but independent) system of notes, folders, links, graph, canvas and history, with full-text and semantic search. |
| **Memory** | Separate global, project and per-agent memory. Conversations never become permanent memory automatically. |
| **Files & editors** | Linked external folders (no copy by default), Markdown, code, spreadsheet and presentation editors, viewers for common document formats. |
| **Research** | Web search, built-in browser, multi-source deep research with citations, site and topic monitoring. |
| **Specialist tools** | Software development, multimedia (image, video, audio files), 3D model inspection, science and maths, study tools, calendar and tasks, personal finance. |
| **Automations** | Trigger-action workflows, a visual editor and natural-language workflows, all subject to permissions. |
| **Collaboration & sync** | Shared workspaces, organisations and roles, end-to-end encrypted LAN sync, with an optional personal server used as selective storage/NAS. |
| **Security & reliability** | Capability-based permissions, sandboxing, credential vault, backups, versioning, diagnostics and safe updates. |

**Explicitly out of scope for the product,** not just for V1: live voice conversation, audio/video calls, and replacing specialist software such as CAD tools or slicers.

## V1 scope

V1 proves the three ideas everything else depends on: **local-first AI, explicit consent before data leaves the PC, and permissions enforced in the Rust core rather than the UI.**

> The V1 plan is a **draft awaiting approval.** Items below may still move.

**Planned for V1**

- Windows 10/11 desktop app, English UI.
- Chat with multiple conversations and streamed replies.
- Local models through Ollama, working fully offline.
- One cloud provider (*which one is TBD*), with a per-request consent screen showing the exact payload, target model and estimated cost.
- A simple rule-based model router: local by default, cloud only as an approved proposal.
- Local Markdown notes with folders, editor, preview and full-text search.
- A core permission model with an append-only audit log.
- No silent overwrites, a rebuildable search index, and export of all data as a ZIP.
- A Windows `.msi` installer built by CI.

**Not in V1** (V2 or later)

Agents and automations, Agent/Code/Research modes, web search and browser, more than one cloud provider, semantic search and knowledge graph, AI-written notes or memory, linked external folders, sync/LAN/NAS/collaboration, password manager and vault, tray/background/auto-update, Linux, mobile, multimedia, 3D, science, finance, calendar and study tools.

### Roadmap (draft)

Every milestone must end in a working, installable build.

| Milestone | Goal |
| --- | --- |
| **M0 Foundations** | Empty app shell that installs, starts, stores data and passes CI. Design system written down before any real screen. |
| **M1 Local chat** | Chat with any installed Ollama model, fully offline, conversations saved locally. |
| **M2 Permissions & audit** | Every sensitive action goes through one capability check in the core and is recorded. Built *before* cloud access on purpose. |
| **M3 Cloud & consent** | One cloud provider, rule-based router, and a consent screen for every cloud request. |
| **M4 Notes & search** | Markdown notes on disk, conflict-safe saving, history and full-text search. |
| **M5 Integration & release** | Attach notes to chats under the consent rules, export, first-run flow, accessibility pass, V1 release. |

No dates are set yet.

## Technology

### Decided

| Layer | Choice |
| --- | --- |
| Desktop shell | [Tauri 2](https://tauri.app) |
| Frontend | React + TypeScript |
| Core | Rust |
| Structured data | SQLite (source of truth) |
| Documents & attachments | Filesystem |
| Python | Only for AI/scientific services where it is clearly justified |
| Repository | Single monorepo |
| Platforms | Windows first, Linux later, no mobile in V1 |

Derived indexes (full-text, vector) must always be rebuildable from the source data and never become the primary store.

### To be decided

The following are open and being settled in separate planning work. Until then they are **TBD**:

- First cloud provider for V1.
- Where API keys are stored in V1 (OS credential store vs. a dedicated vault).
- Full-text search engine, editor component, and database access library.
- Monorepo layout and module boundaries.
- Whether V1 notes need encryption at rest.
- Whether the V1 installer is code-signed.
- UI test tooling.
- Visual design direction and design system.
- Project licence.

## How the project will be built

- Plan first, then build one milestone at a time.
- Feature branches and pull requests; nothing unverified lands on `main`.
- CI and quality gates are mandatory: formatting, linting with warnings as errors, unit, integration and end-to-end tests, dependency audits.
- Each milestone has written acceptance criteria and ends with a short verification report covering what was tested, what was checked by hand, and known limitations.
- Documentation is updated alongside the code it describes.

## Getting started

There is nothing to build or run yet. Setup instructions will be added with milestone M0.

## Licence

TBD. OMNIA is intended to be free to use, with no paid licences and no mandatory account.
