# Architecture

This is the working map of the code. The reasoning behind each decision is in the accepted
[architecture decisions](decisions.md) and the
[V1 plan](v1-plan.md). When the code and this file disagree,
fix one of them in the same pull request.

## Shape

OMNIA is one Rust process with embedded engines. The Tauri shell hosts a WebView2 window for the
React UI, and the UI reaches the Rust core only through a small, versioned command API.

```
apps/desktop/            React + TypeScript UI (Vite)
apps/desktop/src-tauri/  omnia-app      Surface   Tauri shell, window, startup wiring
crates/api/              omnia-api      Surface   Versioned commands and their types (TypeScript generated)
crates/chat/             omnia-chat     Domain    Conversations: titles, history, one reply at a time, stop, retry
crates/ai/               omnia-ai       Engine    Model providers; M1 has the Ollama client (streaming)
crates/store/            omnia-store    Platform  The only SQLite connection, migrations, settings, chat rows
crates/kernel/           omnia-kernel   Foundation Data folder, logging with redaction, the outbound HTTP client
```

Crate names follow the architecture decision record rather than the shorter list in the V1 plan
(`core`, `storage`, `providers`, `permissions`), because the record is the more detailed design and
already assigns every later concern to a crate. The plan's names map onto it like this:

| V1 plan name         | Crate in this repository            | Arrives in |
| -------------------- | ----------------------------------- | ---------- |
| `crates/storage`     | `crates/store`                      | M0         |
| `crates/core`        | split into `api`, `kernel`, domains | M0 onward  |
| `crates/providers`   | `crates/ai`                         | M1         |
| `crates/permissions` | `crates/security`                   | M2         |
| `packages/ui`        | `apps/desktop/src/styles` for now   | when a second UI package needs it |

A crate is created only when the milestone that needs it starts. `ai` and `chat` arrived in M1;
there is no `knowledge` or `security` crate yet.

## Layers and rules

Dependencies point downward only: Surface → Domain → Engine → Platform → Foundation.

- **The UI never touches SQLite, the filesystem or the network.** It calls commands in
  `crates/api`. The webview has no Tauri plugins at all (no fs, http, shell, opener), and its
  Content Security Policy only allows connections to Tauri's IPC.
- **Every command is listed explicitly.** `apps/desktop/src-tauri/build.rs` declares the
  commands, Tauri turns each into a permission, and `capabilities/main-window.json` grants them
  to the `main` window only. A command that is not granted cannot be called, and remote origins
  get nothing. `tests/ipc_lockdown.rs` and the end-to-end suite check this.
- **Only `omnia-store` opens the database.** It holds a single connection behind a mutex, which
  makes it the single writer. Other crates use its methods.
- **The kernel knows no domain types.** It owns the data folder, logging and the single outbound
  HTTP client, `Egress`.
- **Nothing leaves this PC in M1.** `Egress` refuses any host other than `127.0.0.0/8`, `::1` and
  `localhost` before connecting, pins `localhost` to `127.0.0.1`, ignores system proxies and never
  follows redirects. The Ollama address in Settings is checked the same way when it is saved.
  `crates/kernel/src/egress.rs` and `crates/ai/tests/ollama.rs` test this.
- **Message text is never logged.** Chat logs carry ids, model names, statuses, error codes and
  timings only. The end-to-end suite plants text in a chat and checks the log files for it.
- **Types that cross into the UI derive `ts_rs::TS`.** `cargo test` writes them to
  `apps/desktop/src/api/bindings/`; CI fails if the committed copy is stale. Do not edit those
  files by hand. Bump `API_VERSION` in `crates/api` on any breaking change.

## Startup

1. `DataDir::resolve()` picks the data folder: `OMNIA_DATA_DIR` if set, otherwise
   `%LOCALAPPDATA%\OMNIA`. Uninstalling the app does not remove it.
2. Logging starts: daily files in `<data>\logs\omnia.<date>.log`, seven kept. Each line passes
   through `Redactor`, which removes API-key and bearer-token shapes plus any value registered with
   `Redactor::register_secret`. `OMNIA_LOG` sets the filter (default `info`).
3. `Store::open` reads the schema version first. If the file was written by a newer OMNIA it
   stops with `SchemaTooNew` before changing anything. Otherwise it enables WAL and applies
   pending migrations, each in its own transaction with its version bump.
4. If any of this fails, the window still opens and every command returns the error, so the UI
   shows a clear message instead of the app closing silently.

## Data

| Path in the data folder | What it is                                       |
| ----------------------- | ------------------------------------------------ |
| `omnia.db`              | SQLite database, the single source of truth      |
| `logs/`                 | Rotating log files, secrets redacted             |

Tables (schema 2): `settings` (key/value: `ui.theme`, `ollama.url`, `chat.default_model`),
`conversations` and `messages`. Ids are UUIDv7 text so records keep a stable identity when sync
arrives. Deleting a conversation deletes its messages (foreign key cascade).

Schema version is SQLite's `user_version`. Migrations live in `crates/store/src/migrations.rs`;
never edit a released migration, add a new one.

## Chat (M1)

A reply runs inside the `send_message` (or `retry_reply`) command:

1. `omnia-chat` validates the message, creates the conversation if needed, marks it busy (one
   reply at a time per conversation) and saves the user's message plus an empty reply with status
   `streaming`.
2. It sends the whole history (text only; reasoning is never sent back) to Ollama's `/api/chat`
   and forwards each piece to the UI over a Tauri `Channel` as `ChatEvent`s: `started`, then
   `thinking` and `content`.
3. When the reply ends it is saved once with its final status: `complete`, `stopped` (the user
   pressed Stop; the text so far is kept) or `failed` with a stable `errorCode` and a message that
   says what to do. The command returns that final message.
4. `stop_reply` wakes the running reply, which drops the HTTP stream; closing the connection makes
   Ollama stop generating.

A reply still marked `streaming` when OMNIA starts was cut off by the app closing; startup marks it
`interrupted` so the UI can offer Retry. Text received before such a close is not kept (replies are
written to the database once, at the end).

Ollama failures are never command errors: they become a failed reply in the transcript, so the
explanation stays next to the message it belongs to. Command errors are reserved for requests the
core refuses (`invalid_input`, `not_found`, `busy`, `not_local`).

## Choices made in M0

- **SQLite access: `rusqlite` (bundled SQLite), not `sqlx`.** The V1 plan marked `sqlx` as a
  guess. `rusqlite` fits the single-writer design without an async pool, bundles a known SQLite
  build with FTS5 (needed in M4), and loads extensions such as `sqlite-vec` directly. Queries are
  plain SQL kept inside `omnia-store`.
- **TypeScript types: `ts-rs`.** Generated from the Rust types, checked in CI.
- **UI end-to-end tests: Playwright attached to WebView2 over the DevTools protocol.** This drives
  the real app window on Windows without a separate WebDriver. The DevTools port only opens in a
  test build (cargo feature `e2e-devtools` plus `OMNIA_E2E_DEVTOOLS_PORT`), never in the shipped
  `.msi`; CI separately starts the installed `.msi` build and checks it creates its data. It only works on Windows; on
  other platforms the UI is covered by Vitest and the IPC rules by `ipc_lockdown.rs`.

## Choices made in M1

- **HTTP: `reqwest` with default features off.** Async, so a reply can be stopped at any point and
  stalls are caught with timeouts; no TLS backend and no system proxy support are compiled in,
  because M1 only talks to localhost. M3 enables TLS for the Anthropic API.
- **Timeouts.** 3 s to connect, 10 s for the version and model list, 5 min for the first reply
  chunk (loading a model from disk can be slow) and 2 min of silence once a reply is streaming.
- **Ids: UUIDv7** (`uuid` crate) for conversations and messages.
- **Markdown: `react-markdown` + `remark-gfm`.** Replies are Markdown. Raw HTML is skipped, links
  render as text with their address and images as their description, so a reply can neither
  navigate the webview away nor load anything from the network.
- **Tests without Ollama.** `omnia-ai` has a scriptable fake Ollama server (feature
  `test-support`) used by the Rust tests, and `apps/desktop/e2e/mock-ollama.js` plays the same role
  for the end-to-end suite. Behaviour against a real Ollama is checked by hand; see
  [verification/m1.md](verification/m1.md).
