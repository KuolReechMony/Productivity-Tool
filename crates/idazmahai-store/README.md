# idazmahai-store

The SQLite store: migrations, repositories, cross-record rules, the change log, the
record lifecycle (archive / trash / restore / purge) and recurring-series generation.
Implements [`design/02-db-schema.md`](../../design/02-db-schema.md).

Depends only on [`idazmahai-core`](../idazmahai-core/README.md). See
[`docs/architecture.md`](../../docs/architecture.md) §4–§7 and §9 for the big picture, and
`cargo doc -p idazmahai-store --open` for the API.

## Using it

```rust,ignore
use std::sync::Arc;
use idazmahai_core::time::FakeClock;          // production would pass a system clock
use idazmahai_store::{Store, Repo};

let store = Store::open(path, Arc::new(clock)).await?;   // creates the file, runs migrations

// Write: domain method in idazmahai-core, then save through a WriteTx.
let mut tx = store.write().await?;
let any = tx.load_task(id).await?;
let before = any.data().clone();
let after = any.into_todo("start")?.try_start(tx.clock(), &deps)?;
tx.save_task("start", &before, after.data()).await?;    // cross-record rules + change log
tx.commit().await?;                                      // drop without commit = rollback

// Read: any record by id through the Repo trait on a read-only connection.
let t = TaskData::get(&mut store.read().await?, id).await?;
```

`tx.start_task(id)` wraps that exact sequence; most modules have similar convenience methods.

## Module map

| Module | Contents |
|---|---|
| [`store`](src/store.rs) | `Store` (pools, `open`, `write`, `read`, `start_session`), `WriteTx` (`create`, `save`, `log`, `commit`), change-log diffing, `MIGRATOR` |
| [`repo`](src/repo.rs) | `Repo` trait (`TABLE`, `insert`, `update`, `get`) and row helpers for the `Meta` columns |
| [`error`](src/error.rs) | `StoreError`, `StoreResult`, mapping SQLite constraint messages back to rule IDs |
| [`lifecycle`](src/lifecycle.rs) | `RefMap` (FKs read from the schema), generic `archive`/`unarchive`/`trash`/`restore`/`purge`, `ensure_ref_active` (L4); `WriteTx::load` reads any record inside a transaction |
| [`primitives`](src/primitives.rs) | `Repo` for Location, Tag, Contact, Resource (uniqueness is in unique indexes) |
| [`tasks`](src/tasks.rs) | `load_task`, `create_task`, `save_task`, `start_task`, `task_graph`, `task_statuses` (L4, T7, T8, T10, T13) |
| [`events`](src/events.rs) | `load_event`, `create_event`, `save_event` |
| [`finance`](src/finance.rs) | Institutes, accounts (FA2–FA6), transactions (FT3, FT6–FT8, FT10, opening transactions), budgets (FB2–FB5, `budget_spent`), subscriptions (SU3, SU5), `account_balance` |
| [`career`](src/career.rs) | Prospects, `apply_to_job`, applications, `accept`, positions, `trash/purge/restore_application` with JP3 sync |
| [`college`](src/college.rs) | Courses (CO3), sessions (CS1), assignments (AG5), requirements, `trash_course_with_children` |
| [`checklists`](src/checklists.rs), [`inventory`](src/inventory.rs), [`nutrition`](src/nutrition.rs), [`wikis`](src/wikis.rs) | Repositories plus L4 checks; `log_cooked` |
| [`settings`](src/settings.rs) | `bootstrap` (first run), settings, modes (`activate_mode`, MD1), UI state (not logged) |
| [`auth`](src/auth.rs) | `load_auth`, `create_auth`, `save_auth`; `AuthConfig` is stored column by column because its secret fields serialise as `<redacted>` |
| [`recurrence`](src/recurrence.rs) | Series storage and generation: `create_series`, `generate_series`, `generate_all`, `skip_occurrence`, `unskip_occurrence`, `stop_series`, `trash_series`, `edit_future`, `detach_task` |
| [`queries`](src/queries.rs) | List queries for the UI: `task_ids`/`event_ids` per sub-view, `wiki_ids`, `live`/`live_ids`/`trashed_ids` for any record type, the cross-module `trash_items`, `stats` for `idazmahai doctor`, and id lists for the feed caches (`match_ids`, `f1_weekend_ids`, `weather_hours`, team/competition/film names) |

Repositories live in the module of their record, as `impl Repo for X`. The cross-record
operations are methods on `WriteTx` in the same module, so `WriteTx` has methods from every module.

## Migrations

`migrations/0001_foundation.sql` … `0017_feeds.sql`, embedded with `sqlx::migrate!` and
applied by `Store::open`. Conventions (from `design/02-db-schema.md`):

- Every record table starts with the `META` columns and is `STRICT`.
- CHECKs are named after their rule (`CONSTRAINT T1_a CHECK (…)`), unique indexes too
  (`CREATE UNIQUE INDEX TG1 …`), and triggers raise `'<RULE>: message'`. That is what lets
  `StoreError` report rule IDs for database errors.
- FK `ON DELETE` encodes the reference kind: `RESTRICT` required, `SET NULL` optional,
  `CASCADE` for `Vec<Ref>` join tables. **The lifecycle code depends on this.**
- **Never edit a migration that has been applied anywhere**; add a new one.

`build.rs` applies the migrations to a scratch database at build time and sets
`DATABASE_URL`, so every `sqlx::query!` in this crate is checked against the real schema.
If you change a migration and get confusing compile errors, `cargo clean -p idazmahai-store`.

## Adding a repository

1. Migration with the table, its named CHECKs, unique indexes and FKs.
2. `impl Repo for MyRecord` with `insert`, `update` (rewrite child/join rows) and `get`,
   using `sqlx::query!`. For `Vec<Ref<_>>` fields, the `join_table!` macro in `lib.rs` generates
   insert/delete/select helpers.
3. `create_my_record` / `save_my_record` on `WriteTx`: check **L4** for newly added refs with
   `ensure_ref_active`, run any other cross-record rule, then call `self.create(v)` / `self.save(action, b, a)`.
4. Tests in `tests/<module>.rs`: round trip, every cross-record rule, and raw-SQL inserts
   proving each named constraint rejects bad rows (see `raw_err` in `tests/tasks.rs`).
5. Lifecycle (trash/restore/purge, L4–L7) works automatically from the FKs.

## Tests

`tests/<module>.rs` with a fresh database per test from `tests/common/mod.rs`
(`FakeClock` at `2026-12-11T14:00 America/Chicago`). The auth tests use `idazmahai-vault` as a
dev-dependency.

```sh
cargo test -p idazmahai-store
```
