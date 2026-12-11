# OMNIA

**A local-first AI workspace for the Windows desktop.**

OMNIA brings an AI assistant, a personal knowledge base and everyday working tools into one desktop app. It runs on your PC, works offline with local models, and never sends your data to a cloud provider without asking you first and showing exactly what will be sent.

> **Status: V1 (v1.1.2).** All six V1 milestones are done; v1.1.x adds chat essentials.
> You can chat with the models installed in your local [Ollama](https://ollama.com), fully offline,
> with conversations saved on your PC. With your own Anthropic API key you can also use Claude:
> before every cloud message OMNIA shows exactly what would be sent and what it may cost, sends
> nothing until you allow it, and stops at a monthly spending cap you set. Markdown notes with
> folders, history and full-text search (Ctrl+K) live in the same local database, and any note can
> go with a chat message. Sensitive actions ask first, every decision is kept in a tamper-evident
> audit log, and everything can be exported in one ZIP. See the [user guide](docs/user-guide.md)
> and the [roadmap](#roadmap).

---

## Why OMNIA

Most AI apps are a chat box in front of someone else's server. OMNIA starts from the opposite end:

- Your PC is the main place where the work runs and where the data lives.
- Local models (through [Ollama](https://ollama.com)) are a first-class option, not a fallback.
- Cloud models are available when you want them, but each use is an explicit, informed decision.
- Notes, chats and files stay readable and exportable in open formats.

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

## V1 scope

V1 proves the three ideas everything else depends on: **local-first AI, explicit consent before data leaves the PC, and permissions enforced in the Rust core rather than the UI.**

The V1 plan was approved on 8 December 2026.

**In V1**

- Windows 10/11 x64 desktop app, English UI.
- Chat with multiple conversations, streamed replies, stop and regenerate.
- Local models through Ollama (installed and managed by the user), working fully offline.
- One cloud provider, **Anthropic Claude**, with a consent screen before every cloud request showing the exact payload, target model and estimated cost. Approving one request never approves the next.
- A monthly spending cap for cloud use. Raising it is a critical action that always needs explicit approval.
- A rule-based model router: local by default, cloud only as a proposal you approve, with a one-line reason for every choice.
- Markdown notes stored in SQLite with folders, version history, a rich editor, full-text search and `.md` export.
- A core permission model with an append-only, hash-chained audit log and a viewer.
- No silent overwrites, a rebuildable search index, and export of all data as a ZIP (API keys excluded).
- An unsigned Windows `.msi` installer built by CI. It is not code-signed, so Windows SmartScreen warns on install.

**Not in V1**

Agents and automations, Agent/Code/Research modes, web search and browser, more than one cloud provider, semantic search and knowledge graph, AI-written notes or memory, linked external folders, sync/LAN/NAS/collaboration, password manager, vault and master password, encryption at rest, tray/background/auto-update, portable build, Linux, mobile, multimedia, 3D, science, finance, calendar and study tools.

### Roadmap

Every milestone must end in a working, installable build.

| Milestone | Goal |
| --- | --- |
| **M0 Foundations** | Empty app shell that installs, starts, stores data and passes CI. Design system written down before any real screen. |
| **M1 Local chat** | Chat with any installed Ollama model, fully offline, conversations saved locally. |
| **M2 Permissions & audit** | Every sensitive action goes through one capability check in the core and is recorded. Built *before* cloud access on purpose. |
| **M3 Cloud & consent** | Anthropic Claude, rule-based router, consent screen for every cloud request, usage tracking and the monthly spending cap. |
| **M4 Notes & search** | Notes in SQLite with conflict-safe saving, history, the Tiptap editor, full-text search and `.md` export. |
| **M5 Integration & release** | Attach notes to chats under the consent rules, export, first-run flow, accessibility pass, V1 release. |

All six are done and shipped as v1.0.0. New features now arrive in v1.x releases: the middle
number is a theme, the last a small step inside it. v1.1.1 adds copy, regenerate, edit and resend,
a reply length setting and continuing a cut-off reply. v1.1.2 lets the local model title new
chats, adds `Ctrl+F` inside a chat, and fixes replies that waited minutes when Ollama's own
context setting was large.

## Technology

### Stack

| Layer | Choice |
| --- | --- |
| Desktop shell | [Tauri 2](https://tauri.app) |
| Frontend | React + TypeScript |
| Core | Rust |
| Structured data | SQLite, the single source of truth |
| Full-text search | SQLite FTS5 |
| Notes and documents editor | [Tiptap 3](https://tiptap.dev) (ProseMirror) |
| Code and Markdown source editor | [CodeMirror 6](https://codemirror.net) |
| API keys in V1 | Windows Credential Manager |
| Local models | [Ollama](https://ollama.com) |
| Repository | Single monorepo |
| Platform | Windows 10/11 x64 |

Search indexes are always derived from SQLite. They can be rebuilt at any time and are never backed up or treated as the primary store.

### Architecture

OMNIA is **one Rust process with embedded engines**, shown in a WebView2 window.

The core is a Rust workspace of crates in four layers, with dependencies pointing downward only:

| Layer | Responsibility |
| --- | --- |
| **Surface** | Tauri shell and the versioned command/event API the UI talks to. TypeScript types are generated from Rust. |
| **Domain** | Notes and chat. Domain modules never call each other directly. |
| **Engine** | AI providers, model router and cloud-send approvals. |
| **Platform** | Storage, the search index, security and audit, credentials. |

A few rules hold everywhere:

- The UI never touches SQLite, the filesystem or the network. It only calls the API.
- Every action on a resource carries a capability token, minted only by the security module. A permission is checked in one place, so the UI cannot do anything the core has not allowed.
- Only the storage module opens the database, and only one outbound HTTP client exists, which logs every request.

### Security model

Data is not encrypted at rest beyond what Windows provides. The one API key lives in Windows Credential Manager.

The code map, the crate names and the rules above as they apply to the code are in
[docs/architecture.md](docs/architecture.md), the reasoning behind each choice in
[docs/decisions.md](docs/decisions.md), and the full V1 plan in [docs/v1-plan.md](docs/v1-plan.md).
The design system, accepted for V1, is in [docs/design.md](docs/design.md).

### Still open

- Wordmark and app icon are placeholders.

## How the project will be built

- Plan first, then build one milestone at a time.
- Feature branches and pull requests; nothing unverified lands on `main`.
- CI and quality gates are mandatory: formatting, linting with warnings as errors, unit, integration and end-to-end tests, dependency audits.
- Each milestone has written acceptance criteria and ends with a short verification report covering what was tested, what was checked by hand, and known limitations.
- Documentation is updated alongside the code it describes.

## Try it

Builds are published on the [Releases page](https://github.com/Minifire1/omnia/releases).

**What you will see.** OMNIA 1.0 is a chat and notes app that is local first. The first start
shows a short welcome page that checks Ollama for you. It finds
[Ollama](https://ollama.com) on your PC, lists the models you have installed, and lets you chat
with any of them: replies stream in, you can stop them, and conversations are saved so you can
search, rename and delete them later. Any message can be copied, your own can be edited and sent
again, the last reply can be regenerated, a reply that hit the length limit can be continued, and
Settings sets how long replies should be. Reasoning from thinking models such as `qwen3` is kept
apart in a collapsed section. Every failure (Ollama not running, a model not installed, a reply
cut off) is explained in the conversation with what to do next.

Cloud models are optional. Add an Anthropic API key and a monthly cap in Settings, and Claude
appears in the model list. Before each message to Claude you see the full request, the estimated
cost and what is left of your cap; you can leave earlier messages out, and nothing is sent until
you allow that one request. When a local reply fails, "Try with Claude" offers the same thing as
a one-off. Each reply says which model wrote it and why, and cloud replies show their cost.
Without a key, OMNIA only connects to services on your own PC.

Notes are Markdown text written in a formatting editor (Markdown shortcuts such as `#`, `-` or
`**` work as you type) or straight as Markdown, saved on their own as you write (or at once with
Ctrl+S), grouped in nested folders and kept with their history, so any earlier version can be
restored. Ctrl+K searches the words of every note from anywhere in the app. A note, a folder or
all notes can be exported as `.md` files. Deleted notes go to a trash first; deleting them for good
asks.

Notes and chat work together: "Attach note" in the message box (or "Ask in chat" on a note) sends
notes with your message, and each message keeps the version it was sent with. Any finished reply
can be saved as a note. Settings → Your data exports everything (database copy, notes as Markdown,
transcripts, audit log) as one ZIP, and Settings → Diagnostics checks the database, the search
index and the audit log and can save a report with the logs for a bug report. A short
[user guide](docs/user-guide.md) covers all of it.

**Before you start,** install [Ollama](https://ollama.com/download) and at least one model (see
below), for example `ollama pull qwen3:8b` in a terminal. If Ollama listens somewhere other than
`127.0.0.1:11434`, set the address in OMNIA's Settings (only addresses on this PC are accepted).

**Which model to install.** A model runs fast when it fits in your graphics card's memory (VRAM):
roughly its download size plus 1–2 GB. One that does not fit still works, partly on the CPU, but
replies come much more slowly. Recommended (checked December 2026):

| Your PC | Model | Download | Command |
| --- | --- | --- | --- |
| No dedicated GPU, or under 6 GB of VRAM | Qwen3 4B | 2.5 GB | `ollama pull qwen3:4b` |
| 8–12 GB of VRAM (for example an RTX 3060) | **Qwen3 8B** (the default suggestion) | 5.2 GB | `ollama pull qwen3:8b` |
| 12 GB of VRAM, second opinion | Gemma 4 12B | 7.7 GB | `ollama pull gemma4:12b` |
| 24 GB of VRAM | Qwen3.8 27B | 18 GB | `ollama pull qwen3.8:27b` |

Qwen3 models think before they answer; OMNIA shows that reasoning in a collapsed section. You can
install several and pick one per conversation. OMNIA uses text only, so a model's image or audio
abilities are not used in V1. Check each model's licence on its [Ollama page](https://ollama.com/library)
if that matters for your use.

**Install it** (Windows 10/11 x64):

1. Open the [Releases page](https://github.com/Minifire1/omnia/releases) and download the `.msi`
   from the newest release. A `.sha256` file next to it lets you check the download.
2. Run the `.msi`. The installer is not code-signed, so Windows SmartScreen will warn you. Choose
   **More info**, then **Run anyway**.
3. Open **OMNIA** from the Start menu.

Contributors can also download the `omnia-windows-msi` artifact from any green
[CI run on `main`](https://github.com/Minifire1/omnia/actions/workflows/ci.yml?query=branch%3Amain).

OMNIA keeps its data in `%LOCALAPPDATA%\OMNIA` (a SQLite database, a rebuildable search index and
daily log files).
Uninstalling from Windows Settings removes the app but leaves that folder, so delete it by hand if
you want a clean slate.

## Build from source

Requirements on Windows 10/11 x64:

- [Rust](https://rustup.rs) (stable, 1.92 or newer) with the MSVC toolchain
- Node.js 22.13 or newer and [pnpm](https://pnpm.io) 10 (`corepack enable` picks the pinned version)
- Microsoft WebView2 runtime (preinstalled on Windows 11)

```powershell
pnpm install
pnpm dev          # runs the app with hot reload
pnpm build        # builds the .msi into target/release/bundle/msi
```

Checks, the same ones CI runs:

```powershell
pnpm --filter @omnia/desktop check     # TypeScript, ESLint, Vitest
pnpm --filter @omnia/desktop exec vite build
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                 # also regenerates TypeScript bindings
pnpm --filter @omnia/desktop tauri build --no-bundle --features e2e-devtools
$env:OMNIA_E2E_EXE = "$PWD\target\release\omnia.exe"; pnpm --filter @omnia/desktop e2e
```

`cargo test` needs `apps/desktop/dist` to exist, so run the Vite build once first. Set
`OMNIA_DATA_DIR` to run the app against a different data folder, and `OMNIA_LOG=debug` for more
detailed logs.

## Licence

OMNIA is free software, released under the [GNU General Public License v3.0](LICENSE). It is free to use, with no paid licences and no mandatory account.
