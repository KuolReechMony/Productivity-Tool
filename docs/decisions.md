# Design decisions

The decisions that shape the code, with why they were made and what they cost. Each one
is written so you can judge whether it still holds before changing it. Product decisions
(what a rule says) live in [`design/00-core-spec.md`](../design/00-core-spec.md) and
[`design/QUESTIONS.md`](../design/QUESTIONS.md); this file covers *how* the code implements them.

Format: **Decision**: what was chosen. *Why*: the reason. *Cost*: what you give up or must keep in mind.

---

## D1. The domain crate does no I/O and never reads the clock
**Decision.** `termos-core` contains every record, rule and transition, and depends on no
other workspace crate. All time and all new ids come from a `Clock` trait object.
*Why.* Every rule can be unit-tested in milliseconds without a database, and tests are
deterministic (`FakeClock::at("2026-12-11T14:00:00", "America/Chicago")`, `advance`).
*Cost.* Every method that needs "now" takes `clock: &dyn Clock`. Rules that need other
records can't live here (see D4).

## D2. Typestates plus `Any*` enums for status-driven records
**Decision.** `Task<S>` wraps the stored `TaskData` with a zero-sized state marker; transitions
are methods only on the legal states and consume `self`. `AnyTask::from_data` recovers the
state from a loaded row.
*Why.* Illegal transitions (`Task<Done>::try_start`) don't compile, which `compile_fail`
doctests prove. Methods are pure (`self` in, new value out), so the UI can validate a draft by
calling the same method on a clone: there is no second validation path to keep in sync.
*Cost.* Boilerplate: each record has a marker trait, marker types, a wrapper, an `Any*` enum
and `into_<state>` helpers. Several modules generate these with a local macro (`typestate!`
in `college.rs`, `state!`, `app_state!`, `tx_state!`, `sub_state!`…). The data structs keep
`pub` fields, so code that builds a `TaskData` by hand can bypass the typestate; the store
re-validates and the DB CHECKs are the backstop.

## D3. Every rule has an ID, carried everywhere
**Decision.** Errors are `DomainError::Violations(Vec<Violation { rule: RuleId("T4"), … }>)`.
SQL constraints, unique indexes and trigger messages are named after the rule, and
`StoreError::from(sqlx::Error)` maps them back to the same IDs. Tests are named
`rule_<id>_…`, and `cargo xtask rule-coverage` maps spec rules to tests.
*Why.* One vocabulary from spec to UI to tests: the UI can show "T4: review date must be ≤
due date", and a test can assert that the database rejects a bad row *for the right reason*.
*Cost.* Constraint names are part of the contract: renaming a constraint changes the error.
Rule IDs from SQLite messages are interned (`Box::leak`, once per distinct ID) to get
`&'static str`.

## D4. Rules live in the lowest layer that can see everything they need
**Decision.** Single-record rules are in `termos-core`; cross-record rules (**L4** active refs,
**T7** cycles, **FA4** opening order, **AG5** weight sums, **JP3** prospect/application sync…)
are in the store's `create_*` / `save_*` methods, inside the write transaction; SQL CHECKs,
unique indexes and triggers back up whatever SQL can express.
*Why.* Each check runs against a consistent snapshot, and the database still refuses bad data
even if a code path forgets a check.
*Cost.* To change a rule you may need to touch three places (core, store, migration). The
generic `WriteTx::create` / `save` skip module-specific cross-record checks, so callers must
use the typed methods (`create_task`, `save_transaction`, …) where they exist.

## D5. Compile-time checked SQL via a scratch database in `build.rs`
**Decision.** `termos-store/build.rs` applies all migrations to a fresh SQLite file in
`OUT_DIR` and points `DATABASE_URL` at it; queries use `sqlx::query!`.
*Why.* The schema and the queries can't drift apart: a wrong column name or type is a compile
error, with no checked-in `.sqlx` cache to keep fresh.
*Cost.* The build script needs tokio and sqlx as build dependencies and writes to `OUT_DIR`.
On Windows the URL must be `sqlite:` + forward slashes (fixed in 6734c42). Generic lifecycle
code can't use the macros (D9).

## D6. One writer connection, a read-only pool, WAL
**Decision.** The writer pool has exactly one connection; readers are a separate pool of 4
connections with `query_only = ON`.
*Why.* SQLite allows one writer anyway; serialising writes in the app avoids `SQLITE_BUSY`
surprises, and WAL lets reads continue during a write.
*Cost.* A long write transaction blocks other writers in the process. Keep `WriteTx` short
and never hold one across user input.

## D7. A change log written in the same transaction, with only the changed fields
**Decision.** `WriteTx::create` / `save` / `log` append one `change_log` row per domain method,
in the same transaction as the data change. `before`/`after` hold only the fields that
differ, with `meta.*` flattened. Triggers make the log append-only and time-monotonic.
*Why.* The log can never miss or invent a change (it commits or rolls back with the data).
It is the planned source for analytics and history, and diffs keep it small.
*Cost.* Records must serialise to JSON. Secret-derived fields must be `Redacted<T>` (D12).
`FakeClock` must not move backwards between writes (CH2).

## D8. Time: civil date-times plus a per-record time zone; instants as microseconds
**Decision.** User-facing times (`due_date`, `start`, `checked_out_at`, …) are civil
`DateTime`s with the record's `tz` (the effective tz at creation). System timestamps are
`Timestamp`s stored as Unix microseconds.
*Why.* "Due Friday 17:00" stays 17:00 local time across DST changes and travel, and is
resolved to an instant only when compared (`due_at()`).
*Cost.* Comparisons must go through `instant(dt, tz)`, never compare a `DateTime` with
`now`. `TzName::from_tz` stores `"UTC"` for a time zone without an IANA name (a fixed
offset); production clocks should always use named zones.

## D9. Generic lifecycle driven by foreign-key semantics
**Decision.** The kind of a reference is encoded in its FK `ON DELETE` action (RESTRICT =
required, SET NULL = optional, CASCADE = list join row). `RefMap` reads all FKs from
`PRAGMA foreign_key_list` when the store opens, and `archive`/`trash`/`restore`/`purge`
enforce **L4–L7** for every table from that map, using runtime SQL built from schema names.
*Why.* One implementation covers every record type, now and in the future; adding a table
with the right FK actions is enough.
*Cost.* Getting the FK action wrong silently changes lifecycle behaviour, so review it in
every migration. This is the one place without compile-time checked SQL.

## D10. Purge is atomic and leaves a tombstone
**Decision.** `purge` runs in `SAVEPOINT purge`: set `_purge_guard`, delete the record's
change-log rows (**CH3**), write `purged_tombstones`, reset the guard, delete the row.
Any failure rolls back to the savepoint.
*Why.* A purge that a trigger rejects (**US3** settings, **MD1** active mode, …) must not leave the
history deleted or the guard flag set. Tombstones let a future analytics sync remove the
record too.
*Cost.* Purge is the only operation that rewrites history.

## D11. Recurrence materialises instances
**Decision.** A `Series` generates ordinary Task/Event rows up to a horizon (default 3 months)
and tracks a high-water mark `generated_until` plus a `skipped` list. Instances carry a
`SeriesLink`; editing an instance on its own marks it `detached`. Generation runs on start
(`generate_all`), assuming the app is opened at least daily (Q-009).
*Why.* Instances behave exactly like hand-made records: they can be started, completed,
trashed, referenced and analysed, with no special cases elsewhere.
*Cost.* Bulk edits need care: `edit_future` splits the series and rewrites only untouched
instances. Generation checks for existing instances of every lifecycle state, so trashed
occurrences don't come back. Purging an instance adds its date to `skipped`. Only Task and
Event targets are implemented.

## D12. Secrets: key hierarchy, escrows and `Redacted<T>`
**Decision.** Password → Argon2id → KEK → wraps a random 256-bit data key → encrypts
secrets with XChaCha20-Poly1305. Recovery codes and the 24-word recovery key each escrow
their own copy of the data key. Every secret-derived field in `AuthConfig` is `Redacted<T>`.
*Why.* Changing the password re-wraps one key instead of re-encrypting every secret. A
forgotten password can be reset without losing secrets (**AU7**). `Redacted` makes leaking a
hash into logs or the change log impossible by construction.
*Cost.* `AuthConfig` implements `Serialize` but not `Deserialize`, so the store reads it
column by column (`termos-store/src/auth.rs`). Anyone holding an unused recovery code can
reset the password, which is intended (Q-007).

## D13. Vault flows mutate `AuthConfig`; the caller saves it
**Decision.** `Vault` has no database access. Each flow takes `&mut AuthConfig` and returns
the result or an error.
*Why.* Keeps crypto separate from storage, and lets tests run the flows in memory with
cheap `KdfParams::INSECURE_FOR_TESTS`.
*Cost.* **Callers must save `AuthConfig` even when a flow fails**, or the failure counter,
lockout (**AU3**) and used TOTP step / recovery code (**AU2**, **AU6**) are lost.

## D14. Balances are derived, not stored
**Decision.** An account's balance is the sum of the effects of its Live, Completed
transactions (`finance::balance`, `WriteTx::account_balance`); a reversal's effect is the
negation of the original's. The first Completed transaction on an account automatically
becomes its opening transaction (**FA5**).
*Why.* No stored total can drift from the ledger; corrections are reversals, so history stays intact (**FT7**, **FT9**).
*Cost.* Balance queries scan the account's transactions (fine at personal scale). The
opening balance of a debt account is recorded as an Expense while Q-006 is open.

## D15. Stored enums use the variant name
**Decision.** `str_enum!` enums are stored as TEXT holding the variant name, with an
`IN (…)` CHECK in the migration.
*Why.* Readable rows and change-log entries, no number-to-meaning tables.
*Cost.* Renaming a variant is a data migration (update rows and the CHECK).

## D16. Store errors keep domain errors intact
**Decision.** `StoreError::Domain(DomainError)` wraps rule violations from any layer;
`NotFound`, `Corrupt`, `Db` and `Migrate` cover the rest.
*Why.* Callers handle "the user broke a rule" the same way, wherever it was detected.
*Cost.* An unnamed constraint shows up as `Db`, not as a rule; name new constraints after rules.

---

## Open questions affecting the code
From [`design/QUESTIONS.md`](../design/QUESTIONS.md):

| Question | What the code does now | Where |
|---|---|---|
| Q-001 Feeds: domestic leagues of Europe-list clubs | Nothing yet (Feeds not built) | — |
| Q-002 Productivity baseline when a task starts after its due date | Nothing yet (analytics not built) | — |
| Q-003 Whole-database encryption | Not encrypted; relies on OS disk encryption | — |
| Q-004 Migration tool | `sqlx::migrate!` (differs from the suggested in-house runner) | `termos-store/src/store.rs` |
| Q-005 Keychain vs password | Password-derived KEK; no keychain | `termos-vault` |
| Q-006 Opening balance of a debt account | An Expense out of the debt account (`// QUESTION(Q-006)`) | `FinanceAccount::try_record_opening_balance` |

## Sharp edges found while documenting
These aren't necessarily bugs, but they're easy to trip over. The full list, with severities and
suggested fixes, is [`design/PROBLEMS.md`](../design/PROBLEMS.md) (decision pending in Q-010):

- **Rule coverage doesn't gate CI.** CI runs `cargo xtask rule-coverage` without `--strict`
  (32 of 179 rules have no test, mostly in unbuilt modules). Add `--strict --only <prefixes>`
  for the built modules if you want it enforced.
- **`TzName::from_tz` falls back to `"UTC"`** for zones without an IANA name (D8).
- **`Ref::new` doesn't check anything.** The target's type and existence are guaranteed by
  FKs and **L4** in the store, not by the constructor.
- **Some `Any*::from_data` don't re-check status consistency** (College, Career, Inventory,
  Checklists only check CR1). They rely on the checks run at every change and on the DB CHECKs.
- **Generic `WriteTx::create` / `save` skip module rules** (D4). Prefer the typed methods.
