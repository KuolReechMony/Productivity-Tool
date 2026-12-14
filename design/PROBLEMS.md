# Known problems

Problems found while documenting the code (2026-12-12): places where the code and the design
disagree, gaps in what CI enforces, and API sharp edges. None of them is a test failure today.
The owner decides what to do with each one: see **Q-010** in [`QUESTIONS.md`](QUESTIONS.md).

Severity: **high** = can silently lose security state or data; **medium** = can let a rule
violation or a regression through; **low** = documentation drift or an inconvenience.

When a problem is fixed or accepted, move it to **Resolved** with a one-line note and the commit.

## Open

### Code and API

| ID | Severity | Problem | Where | Suggested fix |
|---|---|---|---|---|
| P-01 | high | Vault flows change `AuthConfig` even when they fail (failure counter, `locked_until`, used TOTP step, used recovery code). If a caller saves only on success, lockout (**AU3**) and single use (**AU2**, **AU6**) stop working. Nothing in the API forces the save. | `termos-vault/src/auth.rs` (`unlock`, `attempt`, `check_code`) | Return the updated record alongside the result (e.g. `(AuthConfig, DomainResult<T>)`), or add a store-level `unlock` that always saves before returning. |

### CI and tests

| ID | Severity | Problem | Where | Suggested fix |
|---|---|---|---|---|
| P-11 | low | There is no `termos-testkit` crate (`03-architecture.md` §1, `04-testing.md` §12). Test helpers are copied per file (`s()`, `dt()`, store setup). | `crates/*/tests` | Create the testkit when the UI work starts, or record the decision not to. |

### Design docs out of date with the code

| ID | Severity | Problem | Where | Suggested fix |
|---|---|---|---|---|

## Resolved

| ID | Problem | Resolution (2026-12-14) |
|---|---|---|
| P-02 | `TzName::from_tz` stores `"UTC"` for a time zone without an IANA name (a fixed offset). A clock with a fixed-offset zone would silently give every new record a UTC zone, and due times would resolve to the wrong instant. | Fixed: `TzName::from_tz` stores a nameless zone as its offset (`+05:30`) and `TzName::parse`/`tz()` accept it; test `fixed_offset_zones_keep_their_offset`. |
| P-03 | The generic `WriteTx::create` / `WriteTx::save` skip a module's cross-record rules (L4, T7, FA4, AG5, JP3, …). Calling them on a Task or FinanceTransaction instead of `create_task` / `save_transaction` bypasses those rules; only DB constraints remain. | Fixed: `Repo::TYPED_API` names the typed methods; the generic `WriteTx::create`/`save` refuse those types (internal code uses `create_raw`/`save_raw`); test `generic_create_and_save_refuse_types_with_module_rules`. Added `save_run` for checklist runs. |
| P-04 | `AnyX::from_data` for College (sessions, assignments, requirements), Career and Inventory don't re-check that the status matches its timestamps; Checklists only checks CR1. Tasks, Events, Finance transactions and Subscriptions do. A corrupt row is wrapped in the wrong typestate. | Fixed: `from_data` re-validates (College macro, Lent items, Checklist runs CR1–CR3) or checks the status log (Career JP4/JA3/JA5) and returns `DomainResult`; test `from_data_rejects_status_timestamp_mismatch`. |
| P-05 | `Ref::new` accepts any id for any `T`; type and existence are only guaranteed by FKs and **L4** in the store. | Accepted: documented on `Ref::new`; type and existence are guaranteed by FKs and L4 in the store. |
| P-06 | The column-to-rule map for UNIQUE errors is a process-wide static (`UNIQUE_COLS`), filled by every `Store::open`. Two stores with different schemas in one process (e.g. a migration test) share it. | Accepted: the app opens one store per process and every store in the test suite has the same schema, so the shared map is always right. Revisit if two schemas ever share a process. |
| P-07 | Recurrence generates only Task and Event instances. The other `SeriesTarget` variants are rejected at runtime, so **SE6**/**SE7** and recurring transactions, budgets, sessions, assignments and checklist runs don't exist yet. | Fixed by merging `module/recurrence-targets`: sessions, assignments, transactions, budgets and checklist runs recur (SE6, SE7 tested). |
| P-08 | Rule coverage doesn't gate CI: `cargo xtask rule-coverage` runs without `--strict`. 32 of 179 rules have no test (AC1, AC2, CD1–CD5, F1-1, FE1–FE3, IG1–IG3, M1–M4, Q1, SE6, SE7, TL1–TL8, W1–W3), so a new rule can land without a test. `04-testing.md` §9/§11 says CI must fail. | Fixed: CI runs `cargo xtask rule-coverage --strict`; 183/183 rules have tests (the spec formatting of AC3, G3, DO2, LI3 was normalised so they are counted). |
| P-09 | `rule-coverage` doesn't report tests that name a rule ID the spec no longer has (required by `04-testing.md` §9). | Fixed: `rule-coverage` lists test names citing unknown ids and fails in `--strict`; `f1_1` maps to F1-1 only. |
| P-10 | CI doesn't run `cargo nextest`, `cargo deny` (licences, advisories) or coverage, which `03-architecture.md` §10 and `04-testing.md` §11 list as gates. `CLAUDE.md` asks contributors to run `cargo nextest run`, but nextest isn't set up. | Fixed: `deny.toml` + a `cargo deny` CI job (crates marked `publish = false`), a report-only `cargo llvm-cov` job; plain `cargo test` is the test runner (docs updated). `cargo deny` found RUSTSEC-2026-0459 in the bundled SQLite: upgraded sqlx 0.8 → 0.9 (SQLite 3.54.1 via libsqlite3-sys 0.39.1); dynamic SQL is wrapped in `AssertSqlSafe`. |
| P-12 | Migrations live in `crates/termos-store/migrations/`, not a root `migrations/`, and use `sqlx::migrate!` rather than an in-house runner (Q-004's suggested default; Q-004 is still open). | Fixed: Q-004 answered (sqlx migrator); `03-architecture.md` §1 and `02-db-schema.md` §5 describe the real layout. |
| P-13 | `03-architecture.md` §3 describes a `&dyn RuleContext` passed to core methods, domain methods returning `(value, Vec<Change>)`, and `DomainError::NotFound(Id)`. The code instead uses small lookup traits (`TaskLookup`, `TaskGraph`) plus store-side checks, computes the change-log diff in the store from `before`/`after`, and has `DomainError::Invalid` (not-found is `StoreError::NotFound`). | Fixed: `03-architecture.md` §3 describes lookup traits + store-side checks, store-computed diffs and the real `DomainError`. |
| P-14 | `03-architecture.md` §4 says the reference map is generated at build time and checked by a test against `PRAGMA foreign_key_list`. The code reads it from the pragma at runtime when the store opens, so there's nothing to compare. | Fixed: `03-architecture.md` §4 says the reference map is read from `PRAGMA foreign_key_list` at open. |
