# idazmahai-core

The Idazmahai domain model: every record type, verified value type, status transition and
single-record rule from [`design/00-core-spec.md`](../../design/00-core-spec.md).

- **No I/O, no system clock.** Time and new ids come from the [`Clock`](src/time.rs) trait;
  tests use `FakeClock`.
- **No other workspace crate.** Everything else depends on this crate, not the other way round.
- **Every rule has its spec ID** in errors (`DomainError::Violations`), so the UI and tests can name it.

See [`docs/architecture.md`](../../docs/architecture.md) for how this crate fits with the
store and the vault, and [`docs/decisions.md`](../../docs/decisions.md) for why it is built this
way. The API reference is `cargo doc -p idazmahai-core --open`.

## Module map

| Module | Contents | Rules checked here |
|---|---|---|
| [`ids`](src/ids.rs) | `Id` (UUIDv7), `Ref<T>` typed references | — |
| [`time`](src/time.rs) | `Clock`, `FakeClock`, `instant(dt, tz)`, DB encodings, `SpanVal` | — |
| [`rules`](src/rules.rs) | `RuleId`, `Violation`, `DomainError`, `DomainResult`, `Checks` collector | — |
| [`meta`](src/meta.rs) | `Meta` header, `LifecycleState`, `Record` trait, `edit_record` helper | L1, L2, L3, L9 + lifecycle state guards |
| [`types`](src/types.rs) | `NonEmptyString`, `Markdown`, `Email`, `PhoneNumber`, `Last4`, `RoutingNumber`, `Percent`, `Money`, `Range`, `Availability` | MO1, R1 |
| [`enums`](src/enums.rs) | `str_enum!`, `impl_record!`, `setters!` macros | — |
| [`primitives`](src/primitives.rs) | `Location`, `Tag`, `Contact`, `Resource`, normalisation for unique indexes | C1, RS2, RS3, TG2 helper |
| [`tasks`](src/tasks.rs) | `TaskData`, `Task<S>`, `AnyTask`, `NewTask`, `TaskLookup`/`TaskGraph` | T1–T5, T7, T9–T14, TG2 |
| [`events`](src/events.rs) | `EventData`, `Event<S>`, `AnyEvent`, `NewEvent` | E1–E3, E5, E6 |
| [`finance`](src/finance.rs) | Institutes, accounts, transactions (`FinanceTransaction<S>`), budgets, subscriptions (`Subscription<S>`), `balance` | FA1, FA3, FA5, FA8, FT1–FT5, FT7, FT8, FB1–FB3, FB6, SU1–SU4, SU6 |
| [`career`](src/career.rs) | `JobProspect<S>` → `JobApplication<S>` → `JobPosition` | JP1, JP2, JP4–JP6, JA2–JA5, JPo2–JPo4 |
| [`college`](src/college.rs) | `Course`, `CourseSession<S>`, `Assignment<S>`, `CourseRequirement<S>` | CO1, CS1–CS3, AG1–AG4, CRQ1 |
| [`checklists`](src/checklists.rs) | `Checklist` templates, `ChecklistRun<S>` | CL1, CR1–CR3 |
| [`inventory`](src/inventory.rs) | `Asset`, `Document`, `LentItem<S>` | DO1, LI1 |
| [`nutrition`](src/nutrition.rs) | `Recipe`, `Ingredient`, `CookedLog` | RE1, RE3, RE4, IN1 |
| [`wikis`](src/wikis.rs) | `Wiki` | TG2 |
| [`settings`](src/settings.rs) | `UserSettings` (+ overrides), `Mode`, `Module` | US1–US3, MD1–MD3 (MD4/MD5 helpers) |
| [`auth`](src/auth.rs) | `AuthConfig`, `TotpConfig`, `RecoveryCode`, `KeyEscrow`, `EncryptedSecret`, `Redacted<T>` | AU1, AU2 (step reuse), AU3 lockout maths, AU6 count |
| [`recurrence`](src/recurrence.rs) | `Series`, `Repeat`, `SeriesEnd`, `Offsets`, `SeriesLink`, task/event templates | SE1, SE2, SE4, SE5 (via `check_template`), SE8, G1, G3 maths |

Rules that need other records (uniqueness, L4–L8, T7 across tasks, FA4, AG5, JP3, …) are
enforced by [`idazmahai-store`](../idazmahai-store/README.md).

## How a record is built

Every record follows the same shape. Using `Wiki` (no status) and `Task` (with status) as examples:

```rust,ignore
// 1. The struct: `pub meta: Meta` first, then the fields, every one documented.
pub struct Wiki { pub meta: Meta, pub title: NonEmptyString, pub notes: Markdown, … }
impl_record!(Wiki, "Wiki");                    // Record trait; the name used in the change log

impl Wiki {
    // 2. A constructor that validates.
    pub fn try_new(clock: &dyn Clock, title: NonEmptyString, notes: Markdown) -> DomainResult<Self>;
    // 3. `validate`: every single-record [ALWAYS] rule, collected with `Checks`.
    pub fn validate(&self, clock: &dyn Clock) -> DomainResult<()>;
    // 4. Edits go through `edit` = Active check (L3) + change + touch updated_at (L9) + validate.
    fn edit(self, clock, f) -> DomainResult<Self> { edit_record(self, clock, Self::validate, f) }
    setters! { try_update_title => title: NonEmptyString, … }   // generates `edit`-based setters
}
```

Records with a status add the typestate layer: `TaskData` (the stored struct), state marker
types (`Todo`, `InProgress`, …) implementing `TaskState`, the wrapper `Task<S>` with
transitions on the legal states only, and `AnyTask::from_data` for loaded rows. Transitions
take `self` and return the new state:

```rust,ignore
let clock = FakeClock::at("2026-12-11T14:00:00", "America/Chicago");
let t: Task<Todo> = Task::try_new(&clock, NewTask::new(title, "2026-12-19T17:00".parse()?))?;
let t: Task<InProgress> = t.try_start(&clock, &HashMap::new())?;   // T12, T13 guards
let t: Task<Done> = t.try_complete(&clock)?;
// t.try_start(..) here would not compile.
```

Errors look like this:

```rust,ignore
match Task::try_new(&clock, past_due_draft) {
    Err(e) if e.has_rule("T5") => { /* due date must be in the future */ }
    …
}
```

## Conventions to keep

- `pub` items need a `///` doc (the crate has `#![warn(missing_docs)]`, and CI denies warnings).
- Use the spec's rule ID in every check (`c.require(ok, "T4", || …)`); mention it in docs as `**T4**`.
- Never call `Timestamp::now()`, `SystemTime`, or anything that touches files or the network.
- Methods are pure: take `self` (or `&self`), return a new value. No interior mutability.
- New status-driven record → typestate (see `college.rs`'s `typestate!` macro for a compact version).
- Stored enums → `str_enum!` (stored as the variant name; renaming one needs a migration).
- `compile_fail` doctests document transitions that must not compile.

## Tests

`crates/idazmahai-core/tests/<module>.rs`, one file per module, with `FakeClock`. Test names
start with `rule_<id>_` for every rule they cover (`cargo xtask rule-coverage` reads them).

```sh
cargo test -p idazmahai-core            # unit, integration and doc tests (incl. compile_fail)
```
