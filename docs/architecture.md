# Architecture

This is the working map of the code. The reasoning behind each decision is in the accepted
[architecture decision record](https://claude.ai/artifact/3CQ3CBkCACEJzDCc3fw1BB) and the
[V1 plan](https://claude.ai/artifact/Mx9m8ewUGwTD1hNayNXok5). When the code and this file disagree,
fix one of them in the same pull request.

## Shape

OMNIA is one Rust process with embedded engines. The Tauri shell hosts a WebView2 window for the
React UI, and the UI reaches the Rust core only through a small, versioned command API.

```
apps/desktop/            React + TypeScript UI (Vite)
apps/desktop/src-tauri/  omnia-app      Surface   Tauri shell, window, startup wiring
crates/api/              omnia-api      Surface   Versioned commands and their types (TypeScript generated)
crates/store/            omnia-store    Platform  The only SQLite connection, migrations, settings
crates/kernel/           omnia-kernel   Foundation Data folder, logging with redaction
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

A crate is created only when the milestone that needs it starts. M0 has no `chat`, `knowledge`,
`ai` or `security` crate yet.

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
- **The kernel knows no domain types.** It owns the data folder, logging and, from M1, the single
  outbound HTTP client.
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

Schema version is SQLite's `user_version`. Migrations live in `crates/store/src/migrations.rs`;
never edit a released migration, add a new one.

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
