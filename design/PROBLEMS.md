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
| P-02 | medium | `TzName::from_tz` stores `"UTC"` for a time zone without an IANA name (a fixed offset). A clock with a fixed-offset zone would silently give every new record a UTC zone, and due times would resolve to the wrong instant. | `termos-core/src/tasks.rs` (`TzName::from_tz`) | Return an error (or panic in debug) for unnamed zones, or store the offset (`+05:30`) and accept it in `TzName::parse`. |
| P-03 | medium | The generic `WriteTx::create` / `WriteTx::save` skip a module's cross-record rules (L4, T7, FA4, AG5, JP3, …). Calling them on a Task or FinanceTransaction instead of `create_task` / `save_transaction` bypasses those rules; only DB constraints remain. | `termos-store/src/store.rs` | Make `create`/`save` `pub(crate)` and expose only the typed methods, or add a per-type hook to `Repo` that `create`/`save` always run. |
| P-04 | medium | `AnyX::from_data` for College (sessions, assignments, requirements), Career and Inventory don't re-check that the status matches its timestamps; Checklists only checks CR1. Tasks, Events, Finance transactions and Subscriptions do. A corrupt row is wrapped in the wrong typestate. | `termos-core/src/{college,career,inventory,checklists}.rs` | Run the status/timestamp checks (AG2, CS3, CRQ1, JA3/JP4 log end, CR3) in `from_data` and return `DomainResult`. DB CHECKs exist for most of them, so this is defence in depth. |
| P-05 | low | `Ref::new` accepts any id for any `T`; type and existence are only guaranteed by FKs and **L4** in the store. | `termos-core/src/ids.rs` | Accept it and document it (done), or restrict construction to loaders. |
| P-06 | low | The column-to-rule map for UNIQUE errors is a process-wide static (`UNIQUE_COLS`), filled by every `Store::open`. Two stores with different schemas in one process (e.g. a migration test) share it. | `termos-store/src/error.rs` | Keep the map on `Store` (inside `RefMap`) and map errors in `WriteTx`. |
| P-07 | low | Recurrence generates only Task and Event instances. The other `SeriesTarget` variants are rejected at runtime, so **SE6**/**SE7** and recurring transactions, budgets, sessions, assignments and checklist runs don't exist yet. | `termos-core/src/recurrence.rs`, `termos-store/src/recurrence.rs` | Implement with the remaining modules (milestone order). |

### CI and tests

| ID | Severity | Problem | Where | Suggested fix |
|---|---|---|---|---|
| P-08 | medium | Rule coverage doesn't gate CI: `cargo xtask rule-coverage` runs without `--strict`. 32 of 179 rules have no test (AC1, AC2, CD1–CD5, F1-1, FE1–FE3, IG1–IG3, M1–M4, Q1, SE6, SE7, TL1–TL8, W1–W3), so a new rule can land without a test. `04-testing.md` §9/§11 says CI must fail. | `.github/workflows/ci.yml` | Run `--strict --only <prefixes of built modules>` now, and drop `--only` when the remaining modules exist. |
| P-09 | low | `rule-coverage` doesn't report tests that name a rule ID the spec no longer has (required by `04-testing.md` §9). | `xtask/src/main.rs` | Compare the IDs found in test names with the spec's IDs and list the extras. |
| P-10 | low | CI doesn't run `cargo nextest`, `cargo deny` (licences, advisories) or coverage, which `03-architecture.md` §10 and `04-testing.md` §11 list as gates. `CLAUDE.md` asks contributors to run `cargo nextest run`, but nextest isn't set up. | `.github/workflows/ci.yml` | Add `cargo deny check` (needs a `deny.toml`) and decide between nextest and `cargo test`; update the docs to match. |
| P-11 | low | There is no `termos-testkit` crate (`03-architecture.md` §1, `04-testing.md` §12). Test helpers are copied per file (`s()`, `dt()`, store setup). | `crates/*/tests` | Create the testkit when the UI work starts, or record the decision not to. |

### Design docs out of date with the code

| ID | Severity | Problem | Where | Suggested fix |
|---|---|---|---|---|
| P-12 | low | Migrations live in `crates/termos-store/migrations/`, not a root `migrations/`, and use `sqlx::migrate!` rather than an in-house runner (Q-004's suggested default; Q-004 is still open). | `03-architecture.md` §1, `02-db-schema.md` §5, Q-004 | Answer Q-004 with what's built, and update the docs. |
| P-13 | low | `03-architecture.md` §3 describes a `&dyn RuleContext` passed to core methods, domain methods returning `(value, Vec<Change>)`, and `DomainError::NotFound(Id)`. The code instead uses small lookup traits (`TaskLookup`, `TaskGraph`) plus store-side checks, computes the change-log diff in the store from `before`/`after`, and has `DomainError::Invalid` (not-found is `StoreError::NotFound`). | `03-architecture.md` §3 | Update §3 to describe the built design (see `docs/architecture.md` §3–§5 and `docs/decisions.md` D4, D7). |
| P-14 | low | `03-architecture.md` §4 says the reference map is generated at build time and checked by a test against `PRAGMA foreign_key_list`. The code reads it from the pragma at runtime when the store opens, so there's nothing to compare. | `03-architecture.md` §4 | Update the doc (runtime is simpler and always correct). |

## Resolved

_None yet._
