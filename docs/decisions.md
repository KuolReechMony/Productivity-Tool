# Design decisions

The decisions that shape the code, with why they were made and what they cost. Each one
is written so you can judge whether it still holds before changing it. Product decisions
(what a rule says) live in [`design/00-core-spec.md`](../design/00-core-spec.md) and
[`design/QUESTIONS.md`](../design/QUESTIONS.md); this file covers *how* the code implements them.

Format: **Decision**: what was chosen. *Why*: the reason. *Cost*: what you give up or must keep in mind.

---

## D1. The domain crate does no I/O and never reads the clock
**Decision.** `idazmahai-core` contains every record, rule and transition, and depends on no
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
**Decision.** Single-record rules are in `idazmahai-core`; cross-record rules (**L4** active refs,
**T7** cycles, **FA4** opening order, **AG5** weight sums, **JP3** prospect/application sync…)
are in the store's `create_*` / `save_*` methods, inside the write transaction; SQL CHECKs,
unique indexes and triggers back up whatever SQL can express.
*Why.* Each check runs against a consistent snapshot, and the database still refuses bad data
even if a code path forgets a check.
*Cost.* To change a rule you may need to touch three places (core, store, migration). The
generic `WriteTx::create` / `save` skip module-specific cross-record checks, so callers must
use the typed methods (`create_task`, `save_transaction`, …) where they exist.

## D5. Compile-time checked SQL via a scratch database in `build.rs`
**Decision.** `idazmahai-store/build.rs` applies all migrations to a fresh SQLite file in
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
column by column (`idazmahai-store/src/auth.rs`). Anyone holding an unused recovery code can
reset the password, which is intended (Q-007).

## D13. Vault flows mutate `AuthConfig`; the caller saves it
**Decision.** `Vault` has no database access. Each flow takes `&mut AuthConfig` and returns
the result or an error.
*Why.* Keeps crypto separate from storage, and lets tests run the flows in memory with
cheap `KdfParams::INSECURE_FOR_TESTS`.
*Cost.* **Callers must save `AuthConfig` even when a flow fails**, or the failure counter,
lockout (**AU3**) and used TOTP step / recovery code (**AU2**, **AU6**) are lost.
*Mitigation (P-01).* The app never calls the vault directly: `idazmahai_app::account::Account`
wraps each flow in one write transaction and saves the record (`unlock`, `unlock_failed`, …)
before returning, success or failure.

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

## D17. No `idazmahai-testkit` crate yet (P-11)
**Decision.** Test helpers stay with the crate that uses them: `idazmahai-store/tests/common`
for the store, a small harness at the top of `idazmahai-app/tests/app.rs` for the UI flows.
*Why.* Each crate's tests need different setup (in-memory records, a temp store, a whole
app); a shared crate now would be mostly re-exports.
*Cost.* A few helpers (`s()`, `dt()`) are repeated. Create `idazmahai-testkit` when a second
crate needs the same record builders.

## D18. v0 UI lives in `idazmahai-app`, talks to the store synchronously
**Decision.** The TUI is a module of `idazmahai-app` (`src/tui/`) rather than a separate
`idazmahai-tui` crate, and it calls the async store through `data::Db`, a facade that blocks on
a current-thread tokio runtime.
*Why.* Local SQLite calls take well under the 16 ms frame budget, so a background worker
adds complexity without visible benefit in v0. Keeping the state machine (`tui::app::App`)
free of terminal I/O makes every flow testable with a fake clock and a temp database.
*Cost.* Long-running work (feeds, integrations) will need the planned background worker
(`03-architecture.md` §5) before it can be added to the UI.

---

## D19. Checks on screen are per field, in plain words (owner feedback, 2026-12-15)
**Decision.** The Changes pane and the form show, for each field, ✓ or ✗ with a plain
message; rule IDs (T4, FT2, …) are not shown. Each core violation is attached to a field by
its `Violation::field`, or by the form's rule → field table; the rest are listed as general
problems. Rule IDs stay in code, tests and the spec.
*Why.* The owner found rule IDs noise; what matters is which field to fix and how.
*Cost.* A form whose rule table misses a rule shows that problem as general instead of on
its field; `tests/modules.rs` checks the important ones land on the right field.

## D20. Fixed window numbers and short names (owner feedback, 2026-12-15)
**Decision.** Modules are windows `g1`…`g9`, `g0` (Feeds) and `ga` (Account, named "Me"),
shown in a 10-column rail with names of at most 6 letters (Money, School, Food, Lists,
Items, …). Module action keys never reuse global keys; where `design/01-ui.md` had a clash it
was changed (grade `%`, cooked `c`, offer `$`, rejected `x`). Keys in hints are written
`[key]` in green.
*Why.* Letters were hard to remember and two-letter labels hard to read; tmux-style numbers
are stable and visible.

## D21. Calendar picker built on ratatui's own `Monthly` widget
**Decision.** Date and date-time fields open a picker drawn with `ratatui::widgets::calendar::Monthly`
(feature `widget-calendar`), with a small selection layer in `tui/picker.rs`.
*Why.* The ratatui project's `ratatui-date-input` crate is only a name reservation with no
code yet; `rat-widget`'s date input brings chrono and its own focus/event framework. The
built-in widget fits the existing key handling and jiff dates (converted to `time::Date`).
*Cost.* Swap to `ratatui-date-input` when it ships, if it does more.

## D22. Feeds without provider clients (superseded by D23)
**Decision.** Soccer, F1 and weather views read the stored caches and explain that a data
provider is needed; film lists work offline (an IMDb id or link is enough). Provider clients
(HTTP, quotas, sync jobs) are a separate milestone with the background worker (D18).
*Why.* Every cached feed row carries a `SourceRef` to an integration and an API call (core
§11–12), and tracking-list teams must come from a provider search (TL7), so there is nothing
honest to type in by hand.

## D23. Provider clients: BigBallsData, Open-Meteo, OMDb (owner choice, 2026-12-15)
**Decision.** Soccer and F1 come from BigBallsData (`x-api-key` header), weather from
Open-Meteo (no key), film details and title search from OMDb (`apikey` query parameter,
core `ImdbUnofficial`; core gains `AuthScheme::ApiKeyQuery`). Keys are typed masked in
Me → Integrations, sealed with the data key and only revealed for a request; the change
log and `api_calls` hold the path template, never the URL with its query. Parsing is
lenient (several field names tried per value, unknown rows counted as skipped) because the
providers' response bodies are not fully documented; `:feeds check` saves raw replies so
shapes can be fixed from real samples. BigBallsData has no team search, so the team list is
paged and filtered locally, then cached for the session.
*Why.* The owner's choice of providers; OMDb is the stable, keyed way to read IMDb data.

## D24. HTTP with `ureq` + rustls on `ring`; sync on a worker thread
**Decision.** `ureq` 3 (blocking) with rustls on the `ring` provider and the Mozilla roots
(`webpki-roots`). The UI thread never waits on the network for scheduled syncs: a `sync`
thread opens its own `Db` on the same file (SQLite WAL), runs due jobs every 30 s, and
reports back over a channel; the UI reloads on the next tick. `r` / `:sync` asks the worker
to run everything. An `Http` trait has a `Recorded` double, so every flow is tested offline.
*Why.* No async HTTP stack next to the sync `Db` facade; `ring` needs no C toolchain or
NASM on Windows, unlike rustls' default `aws-lc-rs` (ring's provider constructor is marked
deprecated in rustls 0.23 but still supported).

## D25. Confirm by pressing the key twice
**Decision.** Purging and discarding pending changes are confirmed by pressing the same key
again (`D` `D`, `q` `q`); `Esc` or any other key cancels. No `y`/`n` prompt.
*Why.* Owner feedback: reaching for `y` broke the flow; the double press works with the
hand already on the key and still can't happen by one stray press.

## D26. Renamed TermOS → Idazmahai (v0.3)
**Decision.** Crates, binary (`idazmahai`), folders (`~/.local/share/idazmahai`,
`~/.config/idazmahai`), database file, environment variables (`IDAZMAHAI_*`) and the TOTP
issuer all use the new name. `scripts/rename.sh OLD NEW` did it (three spellings, then
`git mv`). On start, an old install's default folders are moved to the new ones if the new
ones don't exist, and a `termos.db` in any data folder is renamed.
*Why.* Owner request. Existing authenticator entries keep working: the issuer is only a label.

## D27. One BigBallsData integration per sport
**Decision.** BigBallsData keys are scoped to a single sport, so the app sets up two
integrations of that provider, *BigBallsData Soccer* and *BigBallsData F1*, each with its own
key. Code names what it needs with `feeds::call::Source` (Soccer, F1, Weather, Films) and finds
the integration by name (unique, IG1). An install from before this had one integration called
*BigBallsData*: it is renamed to *BigBallsData Soccer* (keeping its key), and its `f1.schedule`
job is archived and replaced by `f1.calendar` on the F1 integration (a job's integration can't
change, and job names stay unique even when archived).
*Why.* Owner: each key only works for one sport.

## D28. Weather as a day graph; Nerd Font glyphs, never emoji (owner request)
**Decision.** Feeds → Weather shows one day at a time as a graph drawn cell by cell
(`tui/weather_chart.rs`): a braille temperature line with max/min markers, precipitation bars
with a rain/snow/thunder glyph, and night/day background shading from sunrise and sunset. Days
are rows of a *paged* view (`View::paged`, `View::canvas`), so `h`/`l` and `←`/`→` move between
them and the Details pane stays open. Hourly weather now stores the WMO weather code as `Sky`,
plus feels-like, humidity and wind (migration 0018, nullable). Weather glyphs come from Nerd
Font when `ui.nerd_font` is on (`auto`: on except `TERM=linux`), else one-cell Unicode.
°C/°F is a display toggle for the session.
*Why.* A graph reads faster than a 48-row table. Emoji are two cells wide (and some terminals
draw them one cell), which breaks a graph's columns; Nerd Font glyphs and the fallbacks are one
cell. The terminal can't tell whether a Nerd Font is installed, so `auto` assumes it except on
the text console, and `nerd_font = "false"` turns it off.

---

## Answered questions and where the code applies them
All questions in [`design/QUESTIONS.md`](../design/QUESTIONS.md) are answered (none open):

| Question | What the code does | Where |
|---|---|---|
| Q-001 Feeds: domestic leagues of Europe-list clubs | Europe list adds `BothListTeams` domestic league and cup matches, plus cup finals | `idazmahai-core/src/feeds.rs` |
| Q-002 Task started after its due date | Still a miss in `completion_rate`; separate late-completion report | `idazmahai-core/src/analytics.rs` (`lateness_report`) |
| Q-003 Whole-database encryption | Not encrypted; relies on OS disk encryption (LUKS/BitLocker) | — |
| Q-004 Migration tool | `sqlx::migrate!` | `idazmahai-store/src/store.rs` |
| Q-005 Keychain vs password | Password-derived KEK; no keychain | `idazmahai-vault` |
| Q-006 Opening balance of a debt account | An Expense out of the debt account | `FinanceAccount::try_record_opening_balance` |
| Q-007 Recovery codes and the recovery key | Password reset with a recovery code or the 24-word key; new codes need login + authenticator | `idazmahai-vault/src/auth.rs`, `idazmahai-app/src/account.rs` |
| Q-008 Skipping future dates | SE4 accepts future skip dates | `idazmahai-store/src/recurrence.rs` |
| Q-009 Late generation | Generated at start-up (after unlock) and shown as overdue | `idazmahai-app` calls `generate_all` after unlock |
| Q-010 Known problems | Fixed, accepted or deferred: see [`design/PROBLEMS.md`](../design/PROBLEMS.md) | — |

## Sharp edges
Easy to trip over, though not bugs:

- **`Ref::new` doesn't check anything** (P-05, accepted). The target's type and existence are
  guaranteed by FKs and **L4** in the store, not by the constructor.
- **Generic `WriteTx::create` / `save` refuse types with module rules** (P-03). Use the typed
  method the error names (`create_task`, `save_transaction`, …).
- **Never call `Vault` flows directly from UI code**; go through `idazmahai_app::account::Account`
  so failures are saved (P-01, D13).
- **`UNIQUE_COLS` is process-wide** (P-06, accepted): fine while every store in a process has
  the same schema.
