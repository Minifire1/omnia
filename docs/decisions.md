# Architecture decisions

Accepted on 8 December 2026. This is the repository copy of OMNIA's architecture decision
record: what was chosen, why, and when to revisit it. [architecture.md](architecture.md) maps these
decisions onto the code. Add a new entry here rather than rewriting an old one when a decision
changes.

Several entries describe parts V1 does not build (the "In V1" column says which). They are kept so
that what V1 does build does not close those paths off; each is marked **not in V1**.

OMNIA is one Rust process with embedded engines. SQLite holds every fact, and every search index is
a rebuildable projection of it.

**Selection rule used throughout:** prefer the option that adds no new process, no storage format
outside SQLite or the filesystem, and the fewest dependencies, unless it fails a hard requirement.

## At a glance

| # | Question | Decision | Runner-up | Revisit when | In V1 |
| --- | --- | --- | --- | --- | --- |
| D1 | Vector store | sqlite-vec (stable 0.1.x), exact search over int8 vectors, in a derived `index.db` | vec1 (IVF from sqlite.org) | About 1M chunks, or queries above 150 ms | Not in V1 |
| D2 | Full-text search | SQLite FTS5, contentless tables in `index.db` | Tantivy | Ranking or language analysis falls short in real use | Yes |
| D3 | Editors | Tiptap 3 (ProseMirror) for notes and documents, CodeMirror 6 for code and Markdown source | Lexical | Not during V1 | Yes |
| D4 | Windows code sandbox | Child process in a Less Privileged AppContainer inside a Job Object | WebAssembly for skills | A skill SDK opens to third parties | Not in V1 |
| D5 | Sync and merging | Yjs CRDT for rich content, signed change log for records, content-addressed chunks for files, QUIC on the LAN | Loro | Loro's editor bindings mature | Not in V1 |
| T1 | Organizations without accounts or a server | Key-based identities, signed membership log, hash-chained audit logs replicated to peers | none | n/a | Personal case only |
| T2 | Portable build vs Windows service | No service in V1; headless tray mode with per-user autostart | Optional service | Work must run before Windows sign-in | No service; tray mode not in V1 |
| T3 | Unrecoverable master password | The password locks the whole workspace; one-time recovery key; optional unlock at Windows sign-in | none | n/a | Not in V1 |

## D1. Vector store: sqlite-vec

**Not in V1** (semantic search is not in V1).

Embeddings go in a `vec0` table inside a separate derived database, `index.db`, stored as int8 with
a float re-score of the top results. All access goes through a `VectorIndex` trait.

**Why.** An in-process SQLite extension needs no extra process or second storage format, and shares
the backup and rebuild path. At personal-workspace scale exact search stays fast and is never
wrong, which also makes index verification simple. LanceDB and Qdrant were rejected as heavier
than the scale requires.

**Rules.** `index.db` is never backed up or synced; it is rebuilt. Each vector records its model,
dimension and source hash so stale vectors are detectable. Vault and sensitive content is never
embedded, because vectors can leak their source text.

## D2. Full-text search: SQLite FTS5

Contentless FTS5 tables in `index.db`, keyed by the canonical row id, so the index holds no copy of
the text. `unicode61` with diacritic folding for prose, `trigram` for code and paths. Hybrid search
merges FTS5 and D1 results with reciprocal rank fusion.

**Why.** It ships inside SQLite with no new dependency, and one derived database means one rebuild
routine and one integrity check. Tantivy stays the fallback behind a `TextIndex` trait.

**Known limits.** No stemming beyond English, so Italian text matches exact word forms only.

## D3. Editors: Tiptap 3 and CodeMirror 6

Tiptap (built-in extensions only, no paid cloud features) for notes and documents; CodeMirror 6 for
code, Markdown source, JSON and YAML. No third editor.

**Why.** ProseMirror's schema-first model suits a structured knowledge base, and both editors have
mature Yjs bindings for D5. Lexical, Milkdown, BlockNote and Monaco were considered and rejected.

**Storage.** In V1 a note is its Markdown text in SQLite with version history. Sync is not in V1; with
sync, notes would become CRDT documents with a Markdown copy beside them for search, export and diffs. Linked
external files (not in V1) stay plain files edited in place.

## D4. Windows code sandbox: AppContainer and Job Object

**Not in V1** (V1 runs no third-party code).

Any code OMNIA did not ship runs as a child process with no file, registry or network access by
default. Each grant is explicit. The Job Object caps memory, CPU, process count and time, and kills
the whole tree on cancel. Files reach the sandbox through a staging folder; outputs come back only
after approval.

**Why.** It is a real OS boundary that needs no Windows Pro edition, VM or WSL install. Python with
native libraries cannot run under WebAssembly. A Linux backend (Landlock, seccomp, cgroups) would sit
behind the same `Sandbox` trait.

**Limit.** AppContainer is not a VM; a kernel exploit escapes it.

## D5. Sync: three data classes, one transport

**Not in V1.**

| Data | Merge | When it cannot merge |
| --- | --- | --- |
| Notes, documents, shared chats | Yjs CRDT (`yrs` in Rust) | Never; concurrent edits always merge |
| Tasks, settings, agent definitions | Signed per-device change log with field-level before and after values | Both values kept, the user picks |
| Files and attachments | Content-addressed chunks (BLAKE3) | Both versions kept side by side |

Records such as budgets and permissions must never merge silently, which is why one CRDT for
everything was rejected. Transport is QUIC with pinned device keys, discovery by mDNS, pairing by a
short code or QR. Nothing listens on a public interface. An optional home server is just another
peer: it relays and archives but holds no authority, and losing it loses nothing.

## T1. Organizations and audit without accounts or a server

Each person has a locally generated Ed25519 identity key; each device key is signed by it. An
organization is a signed, append-only membership log that every peer verifies; when admins act at
the same time, removals win over grants. Each device writes a signed, hash-chained audit log that
is replicated to peers. Shared workspaces have their own key, rotated when a member is removed.

**What it cannot do.** A removed member keeps what was already synced. A single-user audit log is
tamper-evident, not tamper-proof. This model needs an external security review before
organizations ship. V1 covers the personal case only.

## T2. No Windows service in V1

**Not in V1:** the tray mode and the portable edition below; V1 has no background work.

Background work runs in OMNIA's own headless mode: the same executable in the tray, started by a
per-user autostart entry with no admin rights. A single-instance lock keeps one writer to SQLite.
Every background scenario in the spec happens while the user is signed in, so a service adds
nothing yet.

The portable edition keeps data next to the executable, has autostart off by default and cannot use
sign-in unlock.

## T3. Master password

**Not in V1.** With a vault, a random workspace key encrypts the database, the index and internal
files. The master password (through Argon2id) and a one-time recovery key each wrap that key.
Windows Hello and an optional sign-in unlock are conveniences on one device, never a recovery
method. Losing both the password and the recovery key loses the workspace; setup says so plainly
and asks for confirmation that the recovery key is stored.

V1 ships without encryption and keeps its one API key in Windows Credential Manager. Encrypting
existing data would then be one migration. No agent or provider ever reads the vault
directly.

## Module boundaries

One Rust workspace in layers, with dependencies pointing downward only:
Surface (`app`, `api`), Domain (`knowledge`, `files`, `chat`, …), Engine (`agents`, `ai`),
Platform (`store`, `index`, `security`, `vault`, `sandbox`, `sync`), Foundation (`kernel`).

- The UI talks only to `api`; it never touches SQLite, files or the network.
- Every resource action carries a capability token minted only by `security`.
- Only `store` opens the main database, only `vault` sees secrets, only `sandbox` starts third-party
  code, and only `kernel`'s egress client and `sync` open network connections.
- Domain crates never depend on each other; they cooperate through events or shared traits.
- Python runs only as sandboxed sidecars, each justified in its own decision entry.

Crates are created only when the milestone that needs them starts. See
[architecture.md](architecture.md) for what exists today.

## Risks to watch

| Risk | Mitigation |
| --- | --- |
| sqlite-vec maintenance slows | `VectorIndex` trait; vec1 or LanceDB as replacements |
| The AppContainer crate is young | Vendor, wrap, test escape attempts in CI, fall back to the `windows` crate |
| CRDT documents grow over long histories | Periodic snapshots and compaction |
| Users skip storing the recovery key | Setup cannot finish without confirming it |
