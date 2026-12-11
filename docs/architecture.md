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
crates/chat/             omnia-chat     Domain    Conversations, the model router, consent-bound cloud replies, the spending cap
crates/knowledge/        omnia-knowledge Domain   Markdown notes, folders, version history, search snippets, .md export
crates/ai/               omnia-ai       Engine    Model providers: Ollama (M1) and Anthropic (M3); provider keys
crates/security/         omnia-security Platform  authorize(), permission tiers, grants, the hash-chained audit log
crates/store/            omnia-store    Platform  The only SQLite connection, migrations, settings, chat, grant, audit and note rows, the FTS5 index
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

A crate is created only when the milestone that needs it starts. `ai` and `chat` arrived in M1,
`security` in M2, `knowledge` in M4. There is no separate `index` crate yet: the full-text index
lives in `omnia-store` (see Notes below) and moves out when the vector index (decision D1) arrives.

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
- **Only this PC and api.anthropic.com.** `Egress` refuses any host other than `127.0.0.0/8`,
  `::1`, `localhost` and, since M3, `api.anthropic.com` over HTTPS on the default port, before
  connecting. It pins `localhost` to `127.0.0.1`, ignores system proxies and never follows
  redirects. The Ollama address in Settings is checked the same way when it is saved. Content
  only goes to Anthropic in a request the user approved byte for byte (see Cloud models below).
  `crates/kernel/src/egress.rs`, `crates/ai/tests/ollama.rs` and `crates/ai/tests/anthropic.rs`
  test this.
- **Message text is never logged, nor are keys.** Chat logs carry ids, model names, statuses,
  error codes, token counts and timings only. A provider key is registered with the log redactor
  as soon as it is read. The end-to-end suite plants text and a key and checks the log files and
  the database for them.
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
| `index.db`              | The full-text search index (FTS5), derived from `omnia.db`; never backed up, rebuilt when missing |
| `exports/`              | Files the user exported (audit log CSV, notes as `.md`); never overwritten |

Tables (schema 5): `settings` (key/value: `ui.theme`, `ollama.url`, `chat.default_model`,
`cloud.monthly_cap_cents`), `conversations` (with `provider` and `model`) and `messages` (with the
`provider` and `route_reason` of each reply); since M2 `grants`, `audit_log` and `audit_head`;
since M3 `cloud_usage`, one row per cloud request with tokens and cost in billionths of a dollar.
Ids are UUIDv7 text so records keep a stable identity when sync arrives. Deleting a conversation
deletes its messages (foreign key cascade) but not its `cloud_usage` rows, so deleting a
conversation never hides what was spent. Since M4: `folders`, `notes` and `note_versions` (see
Notes below). Since v1.1.1 (schema 7) `messages.cut_off` marks a reply that stopped at its token
limit, and `settings` holds `chat.reply_length` (`short`, `normal` or `long`).

The Anthropic API key is not in the data folder: it is in Windows Credential Manager under
`OMNIA` / `anthropic` (decided for V1).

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

## Permissions and audit (M2)

Every sensitive action goes through `Security::authorize()` in `crates/security`:

1. The [policy table](../crates/security/src/policy.rs) gives the action a tier for its subject.
   The subject is decided by the core from where the call comes from; no command takes one.
2. **Ordinary** actions are allowed and recorded. **Sensitive** actions are allowed by an unused
   "once" approval or a standing grant, otherwise they return `approval_required` with a question.
   **Critical** actions only ever accept a "once" approval: standing grants are ignored for them,
   even one written into the database by hand.
3. The decision is appended to the audit log before `authorize()` returns a `Permit`. Domain code
   requires the permit: `Chat::send`, `Chat::retry` and `Chat::delete` refuse one for another
   action or resource. If the audit row cannot be written, the action does not happen.

| Action                | Subject `user`      | Subject `assistant` |
| --------------------- | ------------------- | ------------------- |
| `settings.write`      | ordinary            | forbidden           |
| `permission.revoke`   | ordinary            | forbidden           |
| `provider.send` local | ordinary            | sensitive           |
| `provider.send` cloud | critical (M3)       | critical            |
| `conversation.delete` | sensitive           | sensitive           |
| `data.export`         | sensitive           | sensitive           |

Nothing acts as the assistant yet; its rows are in place for the first agent feature.

**Approvals.** `approval_required` carries an `ApprovalRequest` with the scopes it may be answered
with. The UI shows it in a modal prompt (`ApprovalProvider`), sends `answer_approval`, and runs the
command again if it was allowed. The UI can only answer requests the core created (kept in memory
for 10 minutes); it cannot name the action, resource or subject, and an answer with a scope the
request did not offer is refused and recorded as a denial. There is no command that creates a
grant. "Allow once" is kept in memory for 2 minutes and covers one matching action. "Always" and
"this conversation" become rows in `grants`, listed in Settings, where revoking one takes effect
on the next check (grants are read from the database every time). A request may carry a binding,
a digest of exactly what will happen; an approval then only covers that same binding, and standing
grants never cover bound requests. M3's consent screen uses this for the payload hash.

**Audit log.** `audit_log` rows hold time, subject, action, resource, conversation id, decision and
reason: ids and names only, never message text or titles. Each row's hash is BLAKE3 over its
length-prefixed fields plus the previous row's hash, and `audit_head` records the last row.
Triggers refuse `UPDATE` and `DELETE` and are re-created on every start. On start (and on "Check
again") the whole chain is verified; an edited, removed, reordered or cut-off row is reported in
the status bar and in Settings. The log keeps working after a break. This is tamper-evident, not
tamper-proof: anyone who can write the file can recompute every hash, until rows are signed with a
device key (decision T1).

**Coverage check.** `apps/desktop/src-tauri/tests/authorize_coverage.rs` reads the command list
from `build.rs`. Every command must be classified, and every command that writes settings, sends
to a provider, deletes or writes a file is run and must leave an audit row.

## Cloud models (M3)

One cloud provider, Anthropic, called over its Messages API with streaming. The pieces:

- **Router** (`crates/chat/src/router.rs`), rules only: the conversation's own model choice, and
  for a new conversation the last local model used. A cloud model is used only when the user
  picked it for the conversation, or approved it once with "Try with Claude" after a local reply
  failed (the conversation stays local). Without a key, while api.anthropic.com does not answer,
  or with the month's cap used up, cloud models are not offered and the reason is shown; local
  models keep working. Every reply stores a one-line reason, such as
  "Local: qwen3:8b, chosen for this conversation", shown under it.
- **Consent, bound to the bytes.** `send_message` to a cloud model builds the exact request body
  (`omnia_ai::anthropic::prepare`, deterministic) and its BLAKE3 digest without saving or sending
  anything. If the worst case fits under the cap, `authorize()` raises a critical
  `provider.send` question bound to that digest, and the error carries a `CloudConsent` with the
  full body, every message (each can be left out: "Edit"), the estimated tokens and the cost
  range. Allowing once and calling again rebuilds the same bytes, the approval matches the
  digest, and `omnia-chat` refuses any permit bound to anything else. The Anthropic client checks
  the digest once more right before connecting and sends that body unchanged. A changed
  conversation or another message is another digest, so it asks again. The question, the
  approval, an edit (recorded as a denial, "changed before sending") and a denial all leave
  audit rows.
- **Spending cap.** The month is the PC's local calendar month. A request goes ahead only if its
  worst case (the prompt plus the longest reply it may ask for, 16,000 tokens) fits in what is
  left, counting the worst case of replies still running; an estimate equal to what is left is
  allowed. This is checked before the question is shown, and again atomically when the reply
  starts. Nothing on the consent screen can bypass it. Lowering the cap is an ordinary settings
  change; raising it (from zero too) is a critical `spend_cap.raise`, bound to the new amount.
- **Usage.** When a cloud reply ends its tokens and cost go into `cloud_usage`: the provider's own
  counts, or for a reply cut off midway OMNIA's generous estimate, marked as such. Prices are a
  table in `crates/ai/src/anthropic.rs` with the date they were checked.
- **Keys.** Saved from Settings into Windows Credential Manager (`credential.write`, audited),
  read only right before a request or a key test (`provider.check`), and never returned by any
  command. While a key is saved, a HEAD request to api.anthropic.com tells whether this PC is
  online; it carries no key and no content.

| Action             | Subject `user` | Subject `assistant` |
| ------------------ | -------------- | ------------------- |
| `credential.write` | ordinary       | forbidden           |
| `provider.check`   | ordinary       | sensitive           |
| `spend_cap.raise`  | critical       | forbidden           |

## Choices made in M3

- **Raw HTTP, not an SDK.** There is no official Anthropic SDK for Rust. The client is a small
  module on top of `Egress` (reqwest with Windows' own TLS), so every byte it sends is the
  approved body.
- **No server-side model fallback.** The consent screen names one model and its price, so a
  request is never silently answered by another model.
- **A local token estimate.** The exact count needs Anthropic's token-counting endpoint, which
  would send the text before consent. OMNIA estimates on the high side instead (two bytes per
  token) and shows it as an estimate.
- **No cloud spending until a cap is set.** The cap starts at zero, so a saved key alone cannot
  spend money.
- **Keys through `keyring` 3** with the Windows Credential Manager backend only. Other systems
  store nothing, and cloud models are simply not offered there.

## Choices made in M2

- **Approval by retry, not by waiting.** A sensitive command fails fast with `approval_required`
  and is simply called again after the answer. Nothing in the core blocks waiting for the UI, so a
  closed window or a reload cannot leave an action half-approved.
- **The audit log lives in `omnia.db`.** One file to back up and export, written by the single
  writer in `omnia-store`. The hash chain format is versioned (`omnia-audit-v1`) so it can change.
- **BLAKE3** for chain hashes, the same family decision D5 uses for file chunks.
- **Deleting a conversation is sensitive** and its prompt replaces M1's inline confirmation. A
  standing grant for it covers every conversation, since each one can only be deleted once.
- **Checking Ollama's status is not audited.** It sends no user content, Egress keeps it on this
  PC, and it runs on every window focus, so recording it would bury real decisions.
- **Property tests: `proptest`** (dev-dependency only) checks random sequences of approvals,
  grants, revokes and waiting against a reference model.


## Notes (M4)

A note is a title and its Markdown text, one row in `notes`, with its history in `note_versions`.
`omnia-knowledge` owns the rules; `omnia-store` reads and writes the rows and keeps the search
index in step in the same call.

- **Markdown is the stored form.** The editor is Tiptap 3 with its StarterKit nodes and the
  official `@tiptap/markdown` extension: a note is parsed from Markdown when it opens and written
  back as Markdown when it is saved. A Vitest test checks that headings, lists, quotes, code,
  links, emphasis and hard breaks come back byte for byte. Underline is switched off because
  Markdown has no form for it. Links never open on click. The "Markdown" toggle swaps the rich
  editor for a CodeMirror 6 view of the same text (decision D3); what is typed there is saved
  exactly as written.
- **Conflict-safe saving.** `revision` goes up by one on every save, and `save_note` names the
  revision the editor started from. If the note has moved on, the save writes nothing and fails
  with `conflict`; the UI stops saving and offers "save mine as a new note" or "load the saved
  note". Nothing is overwritten silently. The editor saves 1 second after typing stops, at once
  on Ctrl+S, when the note is closed or another one opened, and when the window is hidden. A save
  whose title and text equal the stored note writes nothing.
- **History.** The newest version always equals the note. A save within 10 minutes of the newest
  version's first save is folded into it; a later save starts a new version. Restoring a version
  saves it as a new version, so the replaced text stays in the history and a restore can be undone.
  Versions are kept until the note is deleted for good.
- **Trash.** "Move to trash" sets `trashed_at`; the note leaves the list and search but keeps its
  text and history, and can be restored (outside any folder if its folder is gone). Deleting for
  good, one note or the whole trash, is only possible from the trash and asks first.
- **Folders** nest up to 8 levels. Only an empty folder (no notes, no subfolders) can be deleted;
  notes in the trash that pointed at it go back to the top level. Folders cannot be moved into
  another folder yet.
- **Full-text search** (decision D2). `index.db` holds a contentless FTS5 table (`unicode61`,
  diacritics folded) keyed by each note's stable `num` (AUTOINCREMENT, never reused), plus the
  revision each note was indexed at. The store attaches it to its own connection, so the single
  writer updates both files. The two files are not committed atomically together, so on every
  start the indexed revisions are compared with the notes and the index is rebuilt if they
  differ; a missing, damaged or older-format `index.db` is recreated. Settings can also rebuild it.
  What the user types is turned into quoted prefix terms that must all match, so no input is an
  FTS5 syntax error. Title matches weigh 8 times body matches (BM25). Notes in the trash are not
  found. The snippet under a result is cut from the note itself, since the index keeps no text.
  With 5,000 notes (about 25 MB of text) a query takes 0.5 to 19 ms in a release build
  (`crates/store/tests/notes.rs`, ignored test `searching_five_thousand_notes_is_fast`).
- **Export.** One note, one folder with its subfolders, or every note (a new folder with one
  subfolder per notes folder), as `.md` files in `exports/`: the title as a heading, then the
  text. File names are made safe for Windows and never replace an existing file.

| Action          | Subject `user` | Subject `assistant` |
| --------------- | -------------- | ------------------- |
| `note.write`    | ordinary       | forbidden           |
| `note.delete`   | sensitive      | sensitive           |
| `folder.delete` | ordinary       | sensitive           |
| `data.export` (resource `notes`) | sensitive | sensitive |

Every write to a note (create, save, move, trash, restore, restore a version, folder create and
rename) goes through `authorize()` as `note.write`, so the audit log shows that a note changed and
when. In V1 only the user may write notes; the assistant is refused outright until a later
milestone decides how it may. A standing grant for `note.delete` covers every note, like
conversations. The audit log records note and folder ids only (or `notes`, `trash`), never titles
or text, and logs carry ids and revisions only. Reading notes is not authorized in M4: only the
user's own window can call the commands.

## Choices made in M4

- **A `knowledge` domain crate**, as the architecture record names it, rather than notes code in
  `omnia-chat` or `omnia-api`.
- **The index attached to the store's connection, not a second connection.** One writer, no
  locking between two connections, and one place that knows both schemas. The cost is that the
  two files commit separately, which the start-up check covers.
- **`@tiptap/markdown` (MIT, from the Tiptap team) instead of a community Markdown extension.**
  No paid or cloud Tiptap features are used. Tables, images and raw HTML are not in the rich
  editor's schema: they can be written in the Markdown view and are kept as long as the note is
  only edited there, but saving from the rich editor simplifies them.
- **A revision number instead of a content hash** detects conflicting saves: it is cheaper, and
  it also catches two saves of the same text from different places.
- **Versions folded by a 10-minute window instead of a fixed count** (the plan guessed "last 20
  versions"). Autosave every second would push useful versions out of a 20-entry list within a
  minute of typing; a window keeps one version per working session and nothing is ever dropped.
- **No `.md` copy on disk next to the database.** Decision G4 made SQLite rows the stored form
  with Markdown export on request; this replaces the plan's "files on disk" criteria.
- **Every saved edit is an audit row.** With autosave this is roughly one row per pause in
  typing. Saves that change nothing write no row. If this proves too noisy, a later milestone can
  fold them like versions.


## Integration (M5)

M5 joins chat and notes, and adds the pieces a 1.0 needs: a full export, diagnostics and a first
start. Schema 6, API 6.

- **Notes attached to a message.** The composer's "Attach note" opens the Ctrl+K picker in an
  attach mode (recent notes before anything is typed); "Ask in chat" on a note starts a new
  conversation with that note attached. Up to 10 notes go with one message, and the text sent
  (notes plus message) is capped at 1,000,000 characters. `send_message` takes the note ids; the
  core reads each note, refuses one in the trash or missing, and stores a **snapshot** of its
  title, revision and text with the message in `message_attachments` (deleted with the message).
  The model sees each note before the message as
  `<note title="…">` text `</note>`, with `&`, `"` and `<` in the title escaped. Later turns send
  the same snapshot as part of the history, so editing the note afterwards never changes what a
  conversation already said. The transcript lists the notes each message carried (title and
  revision), and each opens the note.
- **Consent for notes.** Sharing a note with a model is its own action, `note.share` (user
  ordinary, assistant forbidden), authorized once per note and send, so the audit log shows which
  note ids went to which conversation. For a local model this happens when the send starts. For
  Claude the consent screen names the attached notes and shows them in full inside the request
  body, and `note.share` is recorded only after that exact request is allowed; changing a note
  between asking and allowing changes the body, so the approval no longer matches and OMNIA asks
  again (the M3 digest rule).
- **Save a reply as a note.** A finished or stopped assistant reply with text has "Save as note":
  a new note outside any folder, titled after the conversation, with the reply's Markdown as its
  text. It is a `note.write` like any other new note.
- **Full export** (Settings → Your data → "Export everything"). `data.export` with resource `all`
  (sensitive, asks). One ZIP in `exports/omnia-export-<date-time>.zip` with:
  `README.txt`; `omnia.db`, a consistent copy made with `VACUUM INTO` (it opens in any SQLite
  tool and can replace the live database to restore); `notes/<folders>/<title>.md` for every note
  not in the trash; `conversations/<date> <title>.md` transcripts that name attached notes;
  `audit-log.csv`; and `manifest.json` (format `omnia-export-v1`, app and schema version, counts,
  and each file's size and BLAKE3 hash). Provider keys live in Windows Credential Manager and are
  never included. A refused export writes nothing; a failed one removes its partial files.
- **Diagnostics** (Settings → Diagnostics). "Run checks" reads only: SQLite `quick_check`, the
  search index state, the audit chain verification, Ollama's status, whether a cloud key is saved
  (not the key), the cap, file sizes and row counts. It needs no permission because it returns no
  content. "Save report with logs" is a `data.export` with resource `diagnostics`: a ZIP with
  `report.txt` and the daily logs, with the Windows profile path replaced by `%USERPROFILE%`, for
  attaching to a bug report.
- **First start.** Until `app.welcome_done` is set, the app opens on a welcome page instead of the
  shell: what OMNIA does and does not do, whether Ollama is reachable (with the install and
  `ollama pull qwen3:8b` steps when it is not), the theme, and that Claude is optional. "Start
  using OMNIA" or "Open Settings" records it once (`finish_welcome`, an ordinary settings write).
- **Accessibility.** Every screen is scanned with axe-core: in Vitest on each run (jsdom, no
  colour contrast) and inside the real WebView2 in the e2e suite (every rule, light and dark).
  Windows High Contrast is handled with a `forced-colors` block so state shown by colour alone
  (current section, selected row, pressed toggle) keeps a visible marker. Ctrl + / Ctrl − / Ctrl 0
  zoom the window (`zoomHotkeysEnabled`).

| Action          | Subject `user` | Subject `assistant` |
| --------------- | -------------- | ------------------- |
| `note.share`    | ordinary       | forbidden           |
| `data.export` (resource `all` or `diagnostics`) | sensitive | sensitive |

## Choices made in M5

- **A snapshot per message instead of a live link to the note.** A conversation is a record of
  what was said; replaying it with today's note text would make old replies answer a question
  they were never asked, and would send changed text to a cloud model under an old approval.
- **Notes before the message, in plain tags.** Small local models follow "context, then
  question" more reliably, and the tags make where a note ends unambiguous. No system prompt is
  added.
- **`note.share` as its own action** rather than reusing `provider.send`: the audit log can then
  answer "which notes have ever left this PC" by note id.
- **The saved reply note has no footer** linking back to the conversation; the text is the
  reply's own Markdown, so editing it does not fight with generated lines.
- **`VACUUM INTO` for the database copy** rather than copying the file: it is consistent while
  the app runs and leaves out free pages and the WAL.
- **Diagnostics hide the profile path** but keep the rest of the paths, which are needed to tell
  where the data folder is.

## Chat essentials (v1.1.1)

Four actions on messages, all in `omnia-chat` and all through the same send path as a new
message: the same busy check (one reply at a time per conversation), the same `provider.send`
authorization, and for Claude the same consent screen, request digest and monthly cap.

| Command          | What it does                                                                 |
| ---------------- | ---------------------------------------------------------------------------- |
| `retry_reply`    | Writes the last reply again. Retry after a failed or interrupted reply, Regenerate after a complete or stopped one. The old reply is deleted. |
| `edit_message`   | Deletes one of the user's messages and every message after it, saves the new text with the same attached-note snapshots, and writes a reply. |
| `continue_reply` | For a reply with `cut_off`: sends the history plus a fixed request to go on (`CONTINUE_PROMPT`, never saved) and appends what comes back to the same reply. |
| `set_reply_length` | Saves `chat.reply_length` (`settings.write`). |

Edit and continue use the conversation's own model. Copy is UI only (the clipboard). The
`ChatEvent::Started` of a continued reply carries the reply with its earlier text, so the UI grows
it in place.

**Reply length** (`omnia_ai::ReplyLength`) is an instruction plus a token limit, applied to every
request: a system message for Ollama with `options.num_predict`, and `system` plus `max_tokens`
for Anthropic. Normal sends no instruction and no Ollama limit, so requests are byte for byte what
they were in 1.0.

| Length | Instruction | Ollama `num_predict` | Anthropic `max_tokens` |
| ------ | ----------- | -------------------- | ---------------------- |
| Short  | a few sentences | 4,096 | 8,000 |
| Normal | none | Ollama's default | 16,000 |
| Long   | full, detailed answers | Ollama's default | 32,000 |

A reply is `cut_off` when the provider ends it for room: Ollama `done_reason: length`, Anthropic
`stop_reason: max_tokens` or `model_context_window_exceeded`. The worst-case cost on the consent
screen and the cap reservation use the request's own `max_tokens`, and the consent screen shows the
instruction. A continued Claude reply has one `cloud_usage` row per request; the reply shows their
sum.

## Choices made in v1.1.1

- **Continue by asking, not by prefilling.** Anthropic does not accept a prefilled assistant turn
  together with thinking, and Ollama's handling depends on the model's template. A short user
  request after the partial reply works with every model; the cost is that a model may restart a
  sentence at the seam.
- **Regenerate and edit replace, they do not branch.** The old reply (and, for an edit, the later
  turns) is deleted, which keeps the history sent to the model a single line. Money spent on a
  replaced Claude reply stays in `cloud_usage` and in the monthly cap, but no longer shows in the
  conversation's own total.
- **Edit removes later turns without asking.** The edit box says how many messages will go before
  anything is sent; Esc cancels. It is not a `conversation.delete`-style approval because nothing
  outside the conversation is touched.
- **The limit counts reasoning.** Both providers count thinking against the token limit, so a
  thinking model on Short can be cut off before it answers; Continue or a longer setting fixes it.

## Context size, titles and find (v1.1.2)

**Every Ollama request sets `options.num_ctx`** (`omnia_ai::context_window`). Without it Ollama
uses its own default, which its app lets people raise to 128k tokens; Ollama then loads every
model with memory for 128k tokens. On a 12 GB card that pushed layers of an 8B model off the GPU
and the first token took minutes (seen in a user's `server.log`: `-c 131072`, 23 of 33 layers on
the GPU, still loading after 70 s). The size is the conversation's text divided by 3 (a token is
about 4 characters in English; 3 leaves room for other languages and code), plus 256 for the
chat template, plus the reply's room (`num_predict` for Short, 8,192 otherwise), rounded up to a
power of two and kept between 8,192 and 32,768. Powers of two mean a growing chat changes size,
and so makes Ollama reload the model, only a couple of times. Past 32k Ollama drops the oldest
messages, as before.

**Titles.** `name_conversation` (`provider.send`, like a reply) asks the conversation's local
model for a title of at most six words once its first reply is complete. The request uses
`think: false`, `num_predict` 32 and the same `num_ctx` as the reply, so Ollama keeps the loaded
model. It goes ahead only if the conversation still has the title taken from the first message,
checked before asking and again before saving, so a rename by the user always wins. Quotes,
Markdown and a "Title:" label are stripped and the result is shortened like any title. Any
failure keeps the first-line title; it is logged, not shown. The UI calls it after the first
reply of a new local conversation.

**Find in chat** is UI only (`FindBar.tsx`): case-insensitive matches in the text nodes of the
user's messages and the rendered replies (not reasoning, buttons or labels), painted with the CSS
Custom Highlight API. A match that crosses formatting (half bold, half plain) is not found.

## Choices made in v1.1.2

- **OMNIA picks the context, not Ollama's setting.** A per-request size that follows the chat
  works on every card; a global 128k does not. The cost is that a conversation longer than 32k
  tokens loses its oldest messages even when the user's Ollama setting would have kept them.
- **No titles from Claude.** A title is not worth a cloud request and its consent screen;
  conversations with Claude keep the first-line title.
- **The wait is explained, not guessed.** The UI cannot know whether Ollama is loading or
  thinking, so after 10 s it says the model is "probably" still loading.
