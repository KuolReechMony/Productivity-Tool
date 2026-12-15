# Idazmahai architecture (as built)

This document describes the code that exists in this repository today: how it is laid
out, how data flows through it, and how to change it safely. It complements the design
specification in [`design/`](../design/README.md):

| You want to know… | Read |
|---|---|
| What a record, field or rule *must* do | [`design/00-core-spec.md`](../design/00-core-spec.md) (source of truth) |
| The SQL schema conventions | [`design/02-db-schema.md`](../design/02-db-schema.md) |
| The planned end-state architecture | [`design/03-architecture.md`](../design/03-architecture.md) |
| How the code *currently* implements it, and why | this document and [`decisions.md`](decisions.md) |
| Details of one crate | its README: [`idazmahai-core`](../crates/idazmahai-core/README.md), [`idazmahai-store`](../crates/idazmahai-store/README.md), [`idazmahai-vault`](../crates/idazmahai-vault/README.md), [`xtask`](../xtask/README.md) |

The API reference is generated from the code comments: `cargo doc --workspace --no-deps --open`
(add `--document-private-items` to include internal helpers).

---

## 1. What exists today

Idazmahai is a keyboard-driven terminal productivity app. The domain, storage and security
layers are complete, and the `idazmahai` binary has a terminal UI for every module.

| Crate | Status | Role |
|---|---|---|
| `idazmahai-core` | built | Domain model: verified types, records, typestates, every single-record rule, recurrence maths, analytics reports. No I/O. |
| `idazmahai-store` | built | SQLite persistence: migrations, repositories, cross-record rules, change log, lifecycle (archive/trash/purge), series generation, list queries for the UI. |
| `idazmahai-vault` | built | Password/TOTP login, key hierarchy, secret encryption, recovery codes and recovery key. |
| `idazmahai-app` | built | The `idazmahai` binary: paths and `config.toml`, system clock, input parsing, the account service (P-01), clipboard/save for secrets (`secure.rs`), `doctor`/`backup`, and the TUI (`src/tui/`: one `View` per sub-view in `modules/`, a generic form engine, calendar and list pickers). See its [README](../crates/idazmahai-app/README.md). |
| `xtask` | built | Developer tasks (`cargo xtask rule-coverage`). |
| `idazmahai-analytics`, `idazmahai-integrations`, `idazmahai-feeds`, `idazmahai-testkit` | not split out | Provider clients and sync live in `idazmahai-app/src/feeds/` (D23, D24); DuckDB export not built; the testkit is deferred (D17). |

Modules implemented in core + store with tests: primitives (Location, Tag, Contact,
Resource), Tasks, Events, Finance, Nutrition, Wikis, Checklists, Inventory, Settings & Modes,
Auth, Career, College, Recurrence (all targets), Integrations (records and secrets), Feeds
(records and list rules), Analytics (in-memory reports). `cargo xtask rule-coverage --strict`
passes: every spec rule has a test.

**In the UI:** every module, per `design/01-ui.md` §10 — Tasks, Events, Money (transactions,
accounts with balances, budgets, subscriptions, institutes), Career (prospects, applications,
positions), School (courses, sessions, assignments, requirements), Food (recipes), Wikis, Lists
(checklists and runs), Items (assets, documents, lent/borrowed), Feeds (soccer, following,
F1, films, weather, synced from BigBallsData, Open-Meteo and OMDb), and Me (profile, security
with two-factor and recovery, modes, tags, places, contacts, links, integrations, trash).
Common to all: numbered windows (`g1`…`g0`, `ga`), forms with per-field ✓/✗ checks from a dry
run of the core methods, calendar and list pickers, search, filter, sort, archive toggle,
trash with undo, history in Details.

**Not built yet:** the series (recurrence) editor; soccer lineups and scorers (the provider
has no documented endpoint for them); DuckDB analytics export; logging; themes; Nerd Font
icons. Provider response parsing is lenient and checked only against recorded samples
(`:feeds check` saves real replies to fix it from).

### Where the build differs from `design/03-architecture.md`

| Design says | Code does | Why it matters |
|---|---|---|
| `idazmahai-testkit` crate with builders | Store tests share `crates/idazmahai-store/tests/common/mod.rs`; the app has its own harness | Deferred by decision D17. |
| Separate `idazmahai-tui` crate, background worker | The TUI is `idazmahai-app/src/tui`; store calls block on a current-thread runtime; only feed sync runs on a worker thread with its own `Db` | Decisions D18, D24. |
| CI runs `cargo nextest`, `cargo deny`, coverage | CI runs `cargo fmt`, `cargo clippy`, `cargo test`, `cargo doc`, `cargo xtask rule-coverage --strict`, `cargo deny` and `cargo llvm-cov` (summary only) | `cargo test` instead of nextest (P-10); coverage is reported, not gated. |
| `idazmahai-vault` depends on keychain, HTTP… | Only crypto and auth | Those parts belong to the unbuilt crates. |
| `idazmahai doctor` checks terminal, DuckDB, integrations | v0 checks paths, `integrity_check`, `foreign_key_check`, migrations and record counts | The rest arrives with those features. |

---

## 2. Layers and dependencies

```mermaid
graph LR
    store[idazmahai-store] --> core[idazmahai-core]
    vault[idazmahai-vault] --> core
    store -. dev-dependency, tests only .-> vault
    xtask[xtask] -. reads .-> spec[design/00-core-spec.md]
```

- **`idazmahai-core` depends on nothing in the workspace**, does no I/O and never reads the system
  clock. Every rule in the spec that can be checked from one record is checked here, so it is
  unit-testable without a database.
- **`idazmahai-store` depends only on `idazmahai-core`.** It owns everything that needs more than
  one record or the database.
- **`idazmahai-vault` depends only on `idazmahai-core`.** It knows nothing about SQL; it mutates an
  in-memory `AuthConfig` that the caller then saves through the store.

A future `idazmahai-app` is expected to wire the three together: open the `Store`, run
`Vault::unlock` against the `AuthConfig` loaded with `load_auth`, save the updated record,
and keep the returned `DataKey` in memory while unlocked.

---

## 3. The domain model (`idazmahai-core`)

### 3.1 Records
Every stored record has a [`Meta`](../crates/idazmahai-core/src/meta.rs) header
(`id`, `created_at`, `updated_at`, `archived_at`, `trashed_at`) and implements the `Record`
trait (`RECORD_TYPE` is the name used in the change log).

- **Ids** are UUIDv7 (time-ordered) and come from the `Clock`, so tests get deterministic ids.
- **References** are `Ref<T>`: an id typed by the record it points to. `Option<Ref<T>>` is an
  optional reference, `Vec<Ref<T>>` a list (no duplicates, rule **TG2**).

### 3.2 Verified types
Values that have a validity rule are newtypes with private fields and a validating
constructor (`parse`/`new`): `NonEmptyString`, `Markdown`, `Email`, `PhoneNumber` (E.164),
`Last4`, `RoutingNumber`, `Percent`, `Money` (**MO1**: no more decimals than the currency
allows), `Range<T>` (**R1**), `Availability` (OpenStreetMap opening-hours syntax),
`TzName`, `LatLon`. Deserialisation goes through the same constructor, so an invalid value
can't be loaded from JSON either.

### 3.3 Typestates
Records with a status (Task, Event, FinanceTransaction, Subscription, ChecklistRun,
JobProspect, JobApplication, CourseSession, Assignment, CourseRequirement, LentItem) come in
three parts:

```text
TaskData            the stored record, any status (a plain struct with pub fields)
Task<S>             TaskData wrapped with a zero-sized state marker S (Todo, InProgress, …)
AnyTask             enum over every Task<S>, built from stored data by AnyTask::from_data
```

Transitions exist only on the states they are legal from, so illegal transitions are
compile errors. This is checked with `compile_fail` doctests, e.g. in `tasks.rs`:

```rust,ignore
fn f(t: Task<Done>, c: &dyn Clock, d: &dyn TaskLookup) { t.try_start(c, d); } // doesn't compile
```

Every method takes `self` by value and returns a new value (`Result<Task<InProgress>, _>`),
so the UI can dry-run an edit on a clone with exactly the same checks that the save will run.

### 3.4 Rules as data
Every constraint in the spec has an ID (`T4`, `FT2`, `SE3`, …). Errors carry it:

```rust,ignore
pub enum DomainError {
    Violations(Vec<Violation>),          // Violation { rule: RuleId("T4"), field, message }
    WrongState { from: String, action: &'static str },
    Invalid { kind: &'static str, message: String },
}
```

`Checks` collects *all* violations of one validation, so the user sees every problem at once.
Tests assert on IDs (`err.has_rule("T4")`), and test names start with `rule_<id>_` so
`cargo xtask rule-coverage` can map every spec rule to its tests.

### 3.5 Time
- `Clock` (`now`, `tz`, `new_id`) is the only source of time. `FakeClock` is the test clock.
- **System instants** (`created_at`, `completed_at`, …) are `jiff::Timestamp`, stored as
  Unix microseconds.
- **User-entered times** (`due_date`, `start`, …) are civil `DateTime`s plus the record's own
  `tz` (the effective time zone when the record was created). Methods like
  `TaskData::due_at()` resolve them to instants with `time::instant`, which uses jiff's
  "compatible" rule for DST gaps and overlaps. So a 9 AM task stays at 9 AM local time when
  the user travels or DST changes.

---

## 4. Rule enforcement: three layers

A rule is enforced in the lowest layer that can see everything it needs:

| Layer | Checks | Example |
|---|---|---|
| `idazmahai-core` | Anything that needs one record (plus the clock) | **T1** status/field table, **E1** start < end, **FT2** accounts per type |
| `idazmahai-store` (Rust, inside the write transaction) | Anything that needs other records or their lifecycle state | **L4** new refs only to Active records, **T7** no dependency cycles, **AG5** weights per course ≤ 100 |
| SQLite (CHECK, UNIQUE, triggers) | A backstop for whatever can be expressed in SQL, plus uniqueness | `CONSTRAINT T1_a CHECK (…)`, `CREATE UNIQUE INDEX TG1 …`, `RAISE(ABORT, 'CH1: …')` |

The database layer is a real backstop: store tests insert bad rows with raw SQL and assert
that the database rejects them with the right rule. Because every CHECK, unique index and
trigger is **named after its rule**, `StoreError::from(sqlx::Error)` turns database errors
back into `DomainError` violations with the same IDs (`error.rs::rule_from_message`). For
column-style UNIQUE errors (`UNIQUE constraint failed: contacts.phone_no`), the store reads
the rule-named unique indexes when it opens and remembers which columns each one covers.

---

## 5. The write path

```mermaid
sequenceDiagram
    participant C as Caller (UI / test)
    participant Core as idazmahai-core
    participant Tx as WriteTx (idazmahai-store)
    participant DB as SQLite (single writer)
    C->>Tx: store.write().await
    C->>Tx: load_task(id) → AnyTask
    C->>Core: any.into_todo("start")?.try_start(clock, &deps)
    Core-->>C: Task<InProgress> (or DomainError with rule IDs)
    C->>Tx: save_task("start", &before, after.data())
    Tx->>Tx: cross-record checks (L4, T7, T10…)
    Tx->>DB: UPDATE tasks …  (CHECKs / triggers run)
    Tx->>DB: INSERT INTO change_log (only changed fields)
    C->>Tx: commit()
```

1. **`Store::write()`** opens a transaction on the single-connection writer pool, so writes
   are serialised. Reads use a separate pool of 4 read-only (`query_only`) connections.
2. The caller loads the record, calls the domain method (pure, all single-record rules), and
   passes `before` and `after` to a `save_*` / `create_*` method.
3. The store runs the cross-record rules, writes the row (and its join/child rows), and
   appends **one change-log row in the same transaction**, holding only the fields that changed.
4. `commit()` makes it all visible at once. **Dropping the `WriteTx` without committing rolls
   everything back**, so a failure halfway through a multi-step operation leaves no partial state.

Every module has typed `create_*` / `save_*` / `load_*` methods on `WriteTx` (for example
`create_task`, `save_transaction`, `apply_to_job`). Use those rather than the generic
`create` / `save` when they exist, because they run the module's cross-record rules. The
generic `create` / `save` are for records whose only cross-record rules are unique indexes
(the primitives, for example).

### 5.1 The change log
- One row per successful domain method: `at`, `record_type`, `record_id`, `action`,
  `before`, `after` (JSON with `meta.*` flattened), `session_id`, `effective_tz`.
- Triggers make it append-only (**CH1**) and time-monotonic (**CH2**). Rows can only be
  deleted by `purge`, while the `_purge_guard` flag is set (**CH3**).
- Secret-derived fields are `Redacted<T>`, which serialises to `"<redacted>"`, so hashes,
  salts and ciphertexts never reach the log.
- `UiState` (`set_ui_state`) is deliberately **not** logged (core spec §13.3).
- The change log is the source for the planned analytics (which isn't built yet).

---

## 6. Record lifecycle

```text
          archive()             trash()
Active ─────────────► Archived ─────────► Trashed ──purge()──► (row deleted, tombstone)
  ▲  ◄─────────────      │                   │
  │     unarchive()      └──── restore() ◄───┘  (restore returns to Active or Archived)
  └──────────────── trash() / restore() ───────┘
```

`idazmahai-core` (`Meta`) enforces the state guards and **L1–L3**, **L9**. The store's
`lifecycle.rs` enforces the rules that need other records, **generically for every table**,
from a `RefMap` that it reads from `PRAGMA foreign_key_list` when it opens:

| FK `ON DELETE` | Meaning | Effect |
|---|---|---|
| `RESTRICT` | required `Ref<T>` | blocks `trash` while a Live record holds it (**L5**), blocks `purge` while any record does (**L7**), and `restore` fails if the target was purged (**L6**) |
| `SET NULL` | `Option<Ref<T>>` | cleared on purge |
| `CASCADE` | `Vec<Ref<T>>` join row | removed on purge |

So **adding a table with the right FK actions is enough for lifecycle to work on it**; no
per-table lifecycle code is needed. Module-specific wrappers exist where the spec adds
rules: `trash_application` (**JP3** sync), `purge_transaction` (**FT10**),
`trash_course_with_children`, `restore_assignment` (**AG5**), `trash_series`.

`purge` runs inside `SAVEPOINT purge`: it sets the guard, deletes the record's change-log
rows, writes a `purged_tombstones` row, resets the guard and deletes the row. If a trigger
rejects the delete (**US3**, **MD1**, …), the savepoint is rolled back and the history is intact.
Purging a series instance also adds its date to the series' `skipped` list, so it is never
regenerated.

---

## 7. Recurrence

A `Series` *materialises* ordinary records, one per occurrence, instead of computing them on
the fly. Instances are normal Tasks/Events with a `SeriesLink { series_id, occurrence, detached }`.

- **Pattern maths** (`Repeat::matches`, `next_after`, `Series::due_dates`) is pure and lives in
  `idazmahai-core::recurrence`.
- **Generation** (`idazmahai-store::recurrence`): `generate_series` creates every missing
  occurrence from `generated_until` up to `today + horizon` (default 3 months), skipping
  `skipped` dates, then moves the high-water mark `generated_until` forward (**G1**).
  `generate_all` runs this for every Active series and is meant to run on app start (**G2**).
  Generation is idempotent: it checks `(series_id, occurrence)`, which is also a unique
  index (**SE3**), and it also counts trashed instances, so a trashed occurrence never comes back.
- **Completion mode** (Task series only, **SE2**): the next instance is created when the
  current one becomes Done or Cancelled (`save_task` → `on_task_finished`, **G3**).
- **Editing one instance** marks it `detached` automatically, so later bulk edits leave it alone.
- **`edit_future(from)`** splits the series: the old one ends the day before `from`, a new one
  starts at the first matching date. Untouched instances on or after `from` are rewritten and
  re-linked, or trashed if they no longer match the new pattern.
- **`stop_series`**, **`skip_occurrence`** / **`unskip_occurrence`**, **`trash_series`** as in the spec.

Instances generated late (their date is already past) skip the `[ON_CREATE]` "in the future"
checks (**T3**/**T5**); this follows the answer to Q-009.

---

## 8. Security (`idazmahai-vault`)

```text
password ──Argon2id(kek_salt, cost from the PHC string)──► KEK
KEK ──XChaCha20-Poly1305──► wraps the 256-bit data key           (AuthConfig.wrapped_data_key)
data key ──XChaCha20-Poly1305──► TOTP secret, future credential secrets
recovery code / 24-word recovery key ──Argon2id──► wraps a copy of the data key (KeyEscrow)
```

- **Login** (`Vault::unlock`): verify the Argon2id password hash, unwrap the data key, then
  (with 2FA) check a TOTP code within ±1 step that is newer than the last one used (**AU2**),
  or an unused recovery code (**AU6**). The lockout after 5 failures doubles from 30 s up to
  15 min (**AU3**).
- **Changing the password** only re-wraps the data key, so encrypted secrets are untouched (**AU4**).
- **A forgotten password** (**AU7**): each recovery code and the recovery key hold their own
  escrowed copy of the data key, so a reset keeps every secret readable.
- Decrypted material lives only in `secrecy`/`zeroize` containers. `DataKey`, `TotpEnrollment`,
  `EncryptedSecret` and `Redacted<T>` all print as `<redacted>`.
- Every vault method mutates `&mut AuthConfig` and **the caller must save it even when the
  method returns an error**: the failure counter, lockout and used-code bookkeeping change on failure.
- Argon2id cost is a parameter: `KdfParams::RECOMMENDED` (64 MiB, t = 3, p = 1) in production
  and `KdfParams::INSECURE_FOR_TESTS` in tests.
- The database also uses `PRAGMA secure_delete = ON`, so deleted rows are overwritten.

The app's `Account` service (`idazmahai-app/src/account.rs`) is the only caller of the vault
flows and saves the record after every attempt (P-01). The auto-lock timer is in the TUI
run loop (`[security] auto_lock_after`). Not built yet: keychain storage, and whole-database
encryption (Q-003: rely on disk encryption).

---

## 9. Database

- SQLite in WAL mode with `foreign_keys = ON`, `trusted_schema = OFF`, `secure_delete = ON`,
  `recursive_triggers = OFF`, a 5 s busy timeout (`Store::open`).
- 14 migrations in `crates/idazmahai-store/migrations/`, applied by `Store::open`
  (`sqlx::migrate!`, embedded at compile time). Tables are `STRICT`.
- Encodings follow [`design/02-db-schema.md` §3.1](../design/02-db-schema.md): ids as 16-byte
  BLOBs, timestamps as INTEGER microseconds, dates and civil date-times as TEXT, decimals and
  money as exact decimal TEXT, enums as variant names with an `IN (…)` CHECK.
- **Compile-time checked SQL.** `crates/idazmahai-store/build.rs` applies the migrations to a
  scratch database in `OUT_DIR` and sets `DATABASE_URL` to it, so every `sqlx::query!` is
  checked against the current schema when the crate compiles. A typo in a column name is a
  compile error. `SQLX_OFFLINE=true` skips this.
- The one exception is `lifecycle.rs`, which builds SQL from table and column names read from
  the schema (never from user input), so it uses runtime queries.

---

## 10. Testing and CI

| Where | What |
|---|---|
| `crates/idazmahai-core/tests/*.rs` | Rules and transitions per module, with `FakeClock` (no database). |
| `crates/idazmahai-core/src/*.rs` doc comments | `compile_fail` doctests proving that illegal transitions don't compile. |
| `crates/idazmahai-store/tests/*.rs` | Round trips, cross-record rules, raw-SQL backstop tests, lifecycle, change log. Each test opens a fresh database in a temp dir (`tests/common/mod.rs`). |
| `crates/idazmahai-vault/tests/auth.rs` + unit tests in `lib.rs` | Login, 2FA, recovery, lockout, crypto round-trips and tamper detection. |
| `cargo xtask rule-coverage` | Lists every spec rule ID and how many `rule_<id>_…` tests cover it. |

CI (`.github/workflows/ci.yml`) runs on Linux and Windows: a separate `fmt` job, then
`cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`,
`cargo doc --workspace --no-deps` with `RUSTDOCFLAGS=-D warnings` (Linux only, catches broken
doc links) and `cargo xtask rule-coverage`. Build output is cached per OS with `Swatinem/rust-cache`; only
`main` writes the cache, and branches restore it.

All three library crates set `#![warn(missing_docs)]`, and CI's `-D warnings` turns a
missing doc comment on a public item into a build failure.

---

## 11. Making common changes

### Add a field to an existing record
1. Add it to the core struct with a `///` doc, and to its `New*` input type if it is set on create.
2. Add single-record rules to the record's `validate` (with the rule ID from the spec).
3. Add a migration `crates/idazmahai-store/migrations/00NN_<name>.sql` (`ALTER TABLE … ADD COLUMN`,
   with a CHECK named after the rule if there is one). **Never edit an applied migration.**
4. Update the repository's `insert` / `update` / `get` in `idazmahai-store`. The `sqlx::query!`
   macros will refuse to compile until the SQL matches the new schema.
5. If it is a reference, check **L4** for it in the module's `create_*` / `save_*`, and choose
   the FK `ON DELETE` action by kind (required / optional / list, see §6).
6. Update `design/00-core-spec.md` and `design/02-db-schema.md` in the same commit.

### Add a rule
1. Give it an ID in `design/00-core-spec.md` (never reuse a retired ID).
2. Enforce it in the lowest layer that can see everything it needs (§4); use the ID in the
   error (`Checks::require(ok, "XY1", || …)` or `DomainError::rule("XY1", …)`).
3. If SQL can express it, add a named constraint/index/trigger as a backstop.
4. Add at least one accepting and one rejecting test named `rule_xy1_…`.

### Add a new record type
1. Core: a struct with `pub meta: Meta`, `impl_record!`, `validate`, a `try_new` and methods.
   Use the typestate pattern if it has a status (copy one of the `typestate!`-style macros).
2. Store: a migration with the `META` columns and the right FK actions, an `impl Repo`, and
   `create_*` / `save_*` methods with its cross-record rules. Lifecycle works automatically.
3. Tests in both crates, named after the rules.

### Add a series target
Extend `SeriesTarget` handling in `Series::check_template`, the `build_*`/`*_fields`
methods, and `instance_exists`, `create_instance`, `instances_from`, `trash_instance` and
`move_instance` in `idazmahai-store/src/recurrence.rs`, plus an `UPDATE … series_*` in that
module's `write_joins`.

---

## 12. Debugging tips

- **`error returned from database: no such column …` at compile time**: a `sqlx::query!`
  doesn't match the migrations. Fix the query or add a migration; `cargo clean -p idazmahai-store`
  forces `build.rs` to rebuild the scratch database.
- **A `StoreError::Db` where you expected a rule ID**: the constraint that fired isn't named
  after a rule. Name it in a new migration.
- **`StoreError::Corrupt`**: a stored value no longer parses into its domain type. Either a
  migration changed an encoding without converting old rows, or the database was edited by hand.
- **CH2 error in tests**: change-log `at` values must not decrease. With `FakeClock`, don't
  move the clock backwards between writes.
- **Inspect a test database**: point the test at a fixed path instead of `tempdir()` and open
  it with `sqlite3`. The `change_log` table shows exactly what each operation changed.
