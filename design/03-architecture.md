# 03 — Architecture (code layout, runtime, security, build)

> How the code is organised to implement `00-core-spec.md`, `01-ui.md` and `02-db-schema.md`. Language: Rust (stable, edition 2024). Targets: Linux (primary, Fedora) and Windows.

## 1. Workspace layout
```
Cargo.toml                 # workspace
crates/
  termos-core/             # domain: types, validation, typestates, transitions, recurrence math. NO I/O.
  termos-store/            # SQLite: migrations, repositories, change log, transactions, lifecycle (trash/purge)
  termos-vault/            # auth (Argon2id, TOTP), key hierarchy, XChaCha20-Poly1305, keychain (optional)
  termos-integrations/     # HTTP clients per provider, rate limiter, ApiCall logging, FetchJob scheduler
  termos-feeds/            # feed sync logic: soccer matching rules, weather spells, F1, films (uses integrations + store)
  termos-analytics/        # DuckDB attach, views/macros (SQL files), query API returning typed results
  termos-tui/              # ratatui app: layout, regions, modes, keymap, pickers, edit sessions, screens
  termos-app/              # binary `termos`: config, startup, wiring, logging, $EDITOR handoff
  termos-testkit/          # fixtures, fake clock, fake providers, DB builders (dev-dependency only)
design/                    # these docs
migrations/                # V0001__init.sql …  (embedded by termos-store)
analytics/                 # *.sql views and macros (embedded by termos-analytics)
```

### Dependency direction (enforced by `cargo deny`/workspace review)
```
termos-app ─► termos-tui ─► termos-core
     │            │  └────► termos-store ─► termos-core
     │            └───────► termos-analytics ─► termos-core
     ├──► termos-feeds ─► termos-integrations ─► termos-vault ─► termos-core
     │         └────────► termos-store
     └──► termos-vault
```
`termos-core` depends on nothing in the workspace and does no I/O, so every rule in the core spec is unit-testable without a database.

## 2. Key crates (external)
| Purpose | Crate |
|---|---|
| Time | `jiff` |
| IDs | `uuid` (v7) |
| Decimals, currency | `rust_decimal`, `iso_currency` |
| Availability | `opening-hours` |
| URLs, email, phone | `url`, `email_address`, `phonenumber` |
| SQLite | `sqlx` (sqlite, runtime-tokio, macros, migrate, uuid, json) — **compile-time checked queries** with `sqlx::query!` |
| DuckDB | `duckdb` (bundled) |
| TUI | `ratatui`, `crossterm`, `tui-textarea` (command-line editing only) |
| QR in terminal | `qrcode` (rendered with half-block chars) |
| Crypto | `argon2`, `chacha20poly1305` (XChaCha20), `totp-rs`, `secrecy`, `zeroize`, `rand` |
| Keychain (optional) | `keyring` |
| HTTP | `reqwest` (rustls), `tokio` |
| Serialisation | `serde`, `serde_json`, `toml` |
| Errors | `thiserror` (libraries), `anyhow` only in `termos-app` |
| Logging | `tracing`, `tracing-subscriber`, `tracing-appender` (file) |
| Dirs | `directories` (XDG / Windows) |

## 3. Domain layer (`termos-core`)
- **Verified types** (`NonEmptyString`, `Email`, `Money`, `Percent`, …) have private fields and a `TryFrom`/`parse` constructor; invalid values cannot exist.
- **Typestates** as in the core spec (`Task<Todo>`, …). Each module also has an `Any*` enum for values loaded from the DB, with `fn into_state<S>() -> Result<Task<S>, WrongState>`.
- **Rules as data:** every constraint has an ID constant (`RuleId::T4`) used in errors, Changes-pane checks and test names.
```rust
pub struct Violation { pub rule: RuleId, pub message: String, pub field: Option<FieldId> }
pub enum DomainError { Violations(Vec<Violation>), WrongState { from: &'static str, action: &'static str }, NotFound(Id) }
```
- **Context for cross-record rules:** methods that need other records (T7 cycles, FT3 currencies, AG5 weights) take a read-only `&dyn RuleContext` that the store implements over a transaction snapshot; tests implement it in memory.
- **Clock:** all `now`/`today` comes from `trait Clock { fn now(&self) -> Timestamp; fn tz(&self) -> TimeZone; }`. Production uses `SystemClock` + `effective_settings`; tests use `FakeClock`.
- **Dry-run:** every `try_*` method is pure (`self` in, `Result<Self>` out), so the UI validates drafts by calling the same methods on a cloned value. There is no separate validation code path.
- **Recurrence:** `Repeat::occurrences(anchor, tz, from, to) -> impl Iterator<Item = DateTime>` and `Series::plan(...) -> Vec<PlannedInstance>` are pure; the store executes the plan.
- **Change records:** each method returns `(new_value, Vec<Change>)` where `Change { action, before, after }` holds the changed fields; the store writes them to `change_log`.

## 4. Store layer (`termos-store`)
- **sqlx with compile-time checked queries.** `build.rs` applies `migrations/` to a scratch database in `OUT_DIR` and sets `DATABASE_URL` for the crate, so every `sqlx::query!` is checked against the current schema at build time (a typo in a column name is a compile error). `SQLX_OFFLINE=true` skips this for builds that must not touch the filesystem.
- `Store::write().await` returns a `WriteTx` — the only way to write. Repositories implement the `Repo` trait (`insert`, `update`, `get`); `tx.create(&v)` / `tx.save(action, &before, &after)` write the row **and** one change-log row with only the changed fields; `tx.commit()` commits; dropping the `WriteTx` rolls back.
- Writes use a pool with **one** connection (serialised writer); reads use a separate read-only pool (`query_only`).
- **Exception to compile-time checking:** the generic lifecycle operations (trash/restore/purge checks, L4–L7) build SQL from table and column names read from the schema itself (`PRAGMA foreign_key_list`), never from user input, so they use runtime queries. They are exercised for every table by tests.
- DB constraint failures are mapped back to rule IDs: CHECK constraints are named `CONSTRAINT <RULE>[_suffix]`, unique indexes are named after the rule, triggers `RAISE(ABORT, '<RULE>: …')`.
- Repositories per record type: `get`, `list(query)`, `insert`, `update`, plus lifecycle `archive/unarchive/trash/restore/purge` implementing L3–L9 generically from a per-table **reference map** (which tables hold required / optional / vec refs to it), generated from the schema at build time and checked by a test against `PRAGMA foreign_key_list`.
- `purge` sets `_purge_guard.active = 1`, deletes change-log rows for the record (CH3), inserts a tombstone, applies module rules (FT10, series `skipped` on instance purge), deletes the row, resets the guard. All of it runs inside `SAVEPOINT purge`: if a trigger rejects the DELETE (US3, MD1, …) the savepoint is rolled back, so the history and the guard flag are untouched.
- Reads use a pool of read-only connections; list queries are paged (`LIMIT/OFFSET` on indexed sort keys, keyset pagination for change_log).
- Backups: `VACUUM INTO` daily on first start of the day; keep 14.

## 5. Runtime and concurrency (`termos-app`)
```
main thread: UI loop (crossterm events + 50 ms tick) ── draws ratatui frames
tokio runtime (2 workers): FetchJob scheduler, HTTP, feed sync, DuckDB queries
writer: a single-connection sqlx pool; write commands are serialised through it
```
- The UI never blocks on I/O: actions send a command (`WriteCmd`, `QueryCmd`) and render the result when the reply message arrives. Long operations show the status-line spinner.
- **App events** (`AppEvent::DataChanged { record_type, seq }`) invalidate cached list pages; the change-log `seq` is the cache version.
- **FetchJob scheduler:** computes `next_run_at` from triggers, respects mode pauses (MD5), quotas (token bucket per integration), back-off; runs only while the app is unlocked and open.
- **$EDITOR handoff:** UI sends `SuspendForEditor(path)`; main thread leaves the alternate screen, disables raw mode, spawns the editor with inherited stdio, waits, restores, redraws.
- **Lock/auto-lock:** the in-memory data key is held in `secrecy::SecretBox`; locking drops it (zeroized) and pauses jobs.

## 6. Security
- **Key hierarchy** (core 13.1): password → Argon2id → KEK → data key → secrets. Argon2id params: m = 64 MiB, t = 3, p = 1 (benchmarked at first run to ~0.5 s; stored in the PHC string).
- Secret-derived fields of stored records (password hash, salts, wrapped keys, TOTP secret, recovery-code hashes) are wrapped in `termos_core::auth::Redacted<T>`: `Debug` prints `<redacted>` and serde writes a constant, so they can't reach logs or the change log. Tests scan the change log for the password, TOTP secret, recovery codes and `$argon2id$`.
- `termos-vault` takes its Argon2id cost as `KdfParams`; production uses `KdfParams::RECOMMENDED` (the minimum above), tests use `KdfParams::INSECURE_FOR_TESTS`. The KEK is derived with the cost stored in the password's PHC string.
- Secrets are decrypted only at the moment of use (building an HTTP request) and dropped right after.
- `tracing` fields for requests redact `Authorization`, `x-api-key`, query params named `key|token|secret`. A test asserts no secret value appears in log files or `change_log`.
- Files: data dir `0700`, DB files `0600` on Linux.
- Clipboard copy of secrets clears after 30 s (if the clipboard still holds the same value).
- No full-database encryption in v1: protect `termos.db` with OS disk encryption (LUKS on Fedora, BitLocker on Windows); secrets inside it are encrypted by the app regardless. SQLCipher may be revisited later; it would need a decrypted copy or export step for DuckDB (Q-003).

## 7. Configuration
`$XDG_CONFIG_HOME/termos/config.toml` (Windows `%APPDATA%\termos\config.toml`):
```toml
[ui]
theme = "default-dark"
nerd_font = "auto"          # auto | true | false
line_numbers = "relative"   # relative | absolute | none
editor = ""                 # empty = $VISUAL / $EDITOR / nvim / vi

[security]
auto_lock_after = "15m"
use_keychain = false

[data]
dir = ""                    # empty = XDG default
backups_keep = 14
```
Everything else (modes, integrations, lists) lives in the database, not in config.

## 8. Logging and diagnostics
- `tracing` to `$XDG_STATE_HOME/termos/logs/termos.log`, daily rotation, keep 7. Default level `info`; `TERMOS_LOG=debug` overrides.
- Panics: restore the terminal first (panic hook), then write a report (no secrets) to the log dir and print its path.
- `termos doctor`: checks terminal size/colour/Nerd Font, DB integrity (`PRAGMA integrity_check`, `foreign_key_check`), migrations, DuckDB attach, integration reachability.

## 9. CLI
`termos` (TUI) · `termos doctor` · `termos backup` · `termos export --format json|csv <module>` · `termos import <file>` (later) · `termos sync [job]` (run a FetchJob once, for cron-like use) · `termos --version`.

## 10. Build, CI and release
- Toolchain pinned in `rust-toolchain.toml`; MSRV = pinned stable.
- CI (GitHub Actions) on Linux and Windows: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo nextest run`, `cargo test --doc`, `cargo deny check` (licences, advisories, bans), coverage with `cargo llvm-cov` (Linux; report only, gates in `04-testing.md`).
- Release: `cargo dist` (or plain workflows) producing Linux x86_64 (`.tar.gz`, `.rpm` for Fedora) and Windows x86_64 (`.zip`).
- Commits: Conventional Commits; PRs must reference the design section or rule IDs they implement.

## 11. Implementation order (milestones)
1. **Foundation:** workspace, core verified types, Meta + lifecycle, store with migrations V0001 (primitives + tasks + change_log), FakeClock, testkit.
2. **Tasks end to end:** core Task typestates + rules, store repo, TUI shell (layout, rail, list, details, edit session, Changes pane, date/multi-select pickers, command line), `$EDITOR`.
3. **Auth + vault + modes:** login, TOTP, key hierarchy, modes, Account screens, trash/archive UI.
4. **Analytics v1:** DuckDB attach, task_facts, completion_rate, a stats view.
5. **Events, Finance, Checklists, Inventory, Wikis, Nutrition.**
6. **Recurrence.**
7. **Career, College.**
8. **Integrations + Feeds** (weather first — no key; then soccer, F1, films).
9. **Polish:** themes, `doctor`, export, packaging.
