# 00 — Core Specification (domain model, constraints, transitions)

> Source of truth for every record, rule and state transition. All other design docs (`01-ui.md`, `02-db-schema.md`, `03-architecture.md`, `04-testing.md`) implement or test what is defined here. If another doc disagrees with this one, this one wins — and the disagreement goes in `QUESTIONS.md`.

# Application Design System Specification — v2

## Legend & Conventions
- `'APP'`: The application being built
- `[Type]`: A data type inside the `'APP'` design system
- `[T]`: A generic data type
- `[T][]` / `Vec<T>`: A vector of `[T]`
- `Ref<T>`: An `ID` that must point to an existing record of type `T`
- `now`: current `Timestamp`; `today`: current `Date` in the effective time zone (see UserSettings)
- `instant(dt, tz)`: converts a civil `DateTime` to a `Timestamp` using time zone `tz`
- Constraint scopes:
  - **`[ALWAYS]`**: must hold for every stored state
  - **`[ON_CREATE]`**: checked only when the record is created
  - **`[ON_EDIT]`**: checked when the named field is changed
  - **`[GUARD]`**: precondition of a transition or method
- Rule IDs are unique across the whole spec (Assignments use `AG*`, Credentials use `CD*`).
- Recurrence works by **materialising**: a `Series` creates one ordinary record per occurrence (see Recurrence).

---

## Objects

### Type Aliases

| # | Type Alias | Rust Mapping | Crate | Notes |
|---|---|---|---|---|
| 1 | `ID` | `uuid::Uuid` (v7) | `uuid` | Primary identifier for every record |
| 2 | `Timestamp` | `jiff::Timestamp` | `jiff` | **System tracking:** when the app recorded an action |
| 3 | `Date` | `jiff::civil::Date` | `jiff` | Calendar date |
| 4 | `Time` | `jiff::civil::Time` | `jiff` | Wall-clock time |
| 5 | `DateTime` | `jiff::civil::DateTime` | `jiff` | User-intended date + time; resolved to an instant with a `Tz` |
| 6 | `Tz` | `jiff::tz::TimeZone` | `jiff` | Time zone |
| 7 | `Span` | `jiff::Span` | `jiff` | Duration |
| 8 | `Availability` | `opening_hours::OH` | `opening-hours` | Availability schedule |
| 9 | `Url` | `url::Url` | `url` | Validated URL |
| 10 | `Decimal` | `rust_decimal::Decimal` | `rust_decimal` | Exact decimal |
| 11 | `CurrencyCode` | `iso_currency::Currency` | `iso_currency` | ISO 4217 currency |

### Verified Types (validated at the UI, wrapped after validation)
| Type | Wraps | Rule |
|---|---|---|
| `NonEmptyString` | `String` | Stored **trimmed**; `!s.trim().is_empty()` |
| `PhoneNumber` | `String` | Valid phone number, stored as E.164 |
| `Email` | `String` | Valid email address |
| `Last4` | `String` | Exactly 4 ASCII digits |
| `RoutingNumber` | `String` | Valid routing number for the institution's country |
| `Percent` | `Decimal` | `>= 0` |
| `Markdown` | `String` | Non-empty after trim; stored as-is (not rendered or sanitised at storage time) |

```rust
struct Money { amount: Decimal, currency: CurrencyCode }
```
- **MO1** `[ALWAYS]` `amount.scale() <= currency.minor_units()` (2 for USD, 0 for JPY)

### Range
```rust
struct Range<T: PartialOrd> { min: T, max: T }
```
- **R1** `[ALWAYS]` `min <= max` *(changed from `<` so a fixed value such as an exact salary is allowed)*

---

## Record Lifecycle (applies to EVERY record)

### Common header
```rust
struct Meta {
    id: ID,
    created_at: Timestamp,
    updated_at: Timestamp,          // == created_at on creation
    archived_at: Option<Timestamp>, // Some => stashed (set aside, untouched, restorable)
    trashed_at: Option<Timestamp>,  // Some => record is in the trash
}
```
`active`, `deleted_at` and `Option<updated_at>` are removed.
- **Live** = `trashed_at.is_none()`
- **Active** = Live and `archived_at.is_none()`

### Archive = stash only
Archiving works like `git stash`: the record is set aside **exactly as it is**, hidden from default views and pickers, and can be brought back unchanged.
- It is **not** a business state. Archiving has no guards, no side effects and no meaning such as "closed".
- Archived records **still count** in balances, metrics and history queries. Stashing only hides; it never rewrites history.
- An archived record is frozen: every method that changes data requires `unarchive()` first.

### Lifecycle states & transitions
```
        archive()                 trash()               purge()
 Active ─────────► Archived ─────────────► Trashed ───────────► (removed from DB)
   ▲  ◄─unarchive()──┘                       │
   │                                         │ restore() → back to Active or Archived
   └─────────────trash()─────────────────────┘    (archived_at is kept)
 Any state ───────────────purge()────────────────────────────► (removed from DB)
```

| Transition | Guard | Effect |
|---|---|---|
| `archive()` | Active | `archived_at = now` |
| `unarchive()` | Archived and Live | `archived_at = None` |
| `trash()` | Live; **L5** | `trashed_at = now` |
| `restore()` | Trashed; **L6** | `trashed_at = None` (returns to whichever of Active/Archived it was) |
| `purge()` | any state; **L7** | Row deleted; references cleaned per **L7** |

### Lifecycle constraints
- **L1** `[ALWAYS]` `created_at <= updated_at <= now`
- **L2** `[ALWAYS]` `trashed_at` and `archived_at`, when Some, are each `>= created_at` and `<= now`
- **L3** `[GUARD]` Every method that changes data, other than the lifecycle transitions, requires the record to be **Active**.
- **L4** `[GUARD]` A **new** reference may only point to an **Active** record. Existing references to a record that is later archived or trashed are kept and shown as "(archived)" or "(trashed)".
- **L5** `trash()` is rejected if any **Live** record holds a **required** `Ref` (non-`Option`, non-`Vec`) to it. Optional and `Vec` references do not block trashing.
- **L6** `restore()` is rejected if the record's own required `Ref`s point to purged records.
- **L7** `purge()` is rejected if any record (Live or Trashed) holds a **required** `Ref` to it. Otherwise, in the same DB transaction, optional refs to it are set to `None` and it is removed from every `Vec<Ref<_>>`. Module-specific purge rules below take precedence.
- **L8** `[ALWAYS]` Uniqueness constraints are checked across **Live and Trashed** records, so a restore never conflicts.
- **L9** Every successful change sets `updated_at = now`.

---

## Primitives (shared records, referenced by `Ref<T>`)

### 1. `Location`
```rust
struct Location {
    meta: Meta,
    name: NonEmptyString,
    address: NonEmptyString,
    unit: Option<NonEmptyString>,
    coordinates: Option<LatLon>,   // needed for weather; looked up or entered manually
}
struct LatLon { lat: Decimal, lon: Decimal }   // -90..=90, -180..=180
```
- **UI:** every `Ref<Location>` field fuzzy-searches `name` and `address`, or creates a new Location and selects it.
- **LO1** `[ALWAYS]` `(normalize(address), unit.map(normalize))` is UNIQUE. This covers the original cases: same address without and with a unit, and same address with different units, are distinct.
- **LO2** `[ALWAYS]` `name.to_lowercase()` is UNIQUE. *(Resolves the rule-3 ambiguity: names are always distinct, so the picker never shows two identical entries.)*
- **Methods (Live):** `rename(name)`, `set_address(address, unit)` (rechecks LO1).

### 2. `Tag`
```rust
struct Tag { meta: Meta, name: NonEmptyString }
```
- **TG1** `[ALWAYS]` `name.to_lowercase()` is UNIQUE.
- "No tag" is an **empty** `Vec<Ref<Tag>>`; `Tag(None)` is removed.
- Every module record has `tags: Vec<Ref<Tag>>`.
- **TG2** `[ALWAYS]` No duplicate IDs inside any `tags` vec.
- **Methods (Live):** `rename(name)`, `merge_into(self, other: Ref<Tag>)` (moves all usages to `other`, then purges self).

### 3. `Contact`
```rust
struct Contact {
    meta: Meta,
    name: NonEmptyString,
    email: Option<Email>,
    phone_no: Option<PhoneNumber>,
    phone_availability: Option<Availability>,
}
```
- **C1** `[ALWAYS]` `phone_no.is_some() == phone_availability.is_some()`
- **C2** `[ALWAYS]` `name.to_lowercase()` is UNIQUE
- **C3** `[ALWAYS]` `email` is UNIQUE when `Some`
- **C4** `[ALWAYS]` `phone_no` is UNIQUE when `Some`
- *(The original rejection rule 4 is already covered by C4.)*
- **Methods (Live):** `rename(name)`, `set_email(Option<Email>)`, `set_phone(Option<(PhoneNumber, Availability)>)` (sets both fields together, keeping C1 true).

### 4. `Resource`
```rust
struct Resource {
    meta: Meta,
    title: NonEmptyString,
    link: Url,
    expiry: Option<Date>,
}
```
- **RS1** `[ALWAYS]` `normalize(link)` is UNIQUE (lowercase host, no fragment, no trailing `/`)
- **RS2** `[ON_CREATE]` `expiry.map_or(true, |e| e > today)`
- **RS3** `[ON_EDIT expiry]` the new `expiry` must be `> today`
- **Derived:** `is_expired() = expiry.map_or(false, |e| e <= today)`
- **Methods (Live):** `retitle(title)`, `relink(url)`, `set_expiry(Option<Date>)`

---

## Data Modules

### 1. Tasks

```rust
enum TaskStatus { Todo, InProgress, Waiting, Done, Cancelled }

struct Task<S: TaskState> {
    meta: Meta,
    title: NonEmptyString,
    description: Option<NonEmptyString>,
    status: TaskStatus,
    review_date: Option<Date>,
    due_date: DateTime,
    original_due_date: DateTime,      // immutable; for honest productivity metrics
    estimate: Option<Span>,           // optional effort guess; enables estimate-vs-actual insight
    last_reviewed_at: Option<Timestamp>,
    tz: Tz,                           // effective tz at creation; resolves due_date to an instant
    waiting_on: Option<NonEmptyString>,
    reopened_from: Option<Ref<Task>>, // set only by reopen_as_new()
    available_from: Option<DateTime>,   // the task cannot be started before this (resolved with `tz`)
    course_id: Option<Ref<Course>>,       // course task (see College)
    assignment_id: Option<Ref<Assignment>>,
    depends_on: Vec<Ref<Task>>,
    tags: Vec<Ref<Tag>>,
    resources: Vec<Ref<Resource>>,
    locations: Vec<Ref<Location>>,
    started_at: Option<Timestamp>,    // system-recorded actions -> Timestamp
    completed_at: Option<Timestamp>,
    cancelled_at: Option<Timestamp>,
    series: Option<SeriesLink>,         // set when generated by a Series (see Recurrence)
}
fn due_at(&self) -> Timestamp { instant(self.due_date, self.tz) }
```

**Constraints**

| Status | `started_at` | `completed_at` | `cancelled_at` | `waiting_on` |
|---|---|---|---|---|
| Todo | None | None | None | None |
| InProgress | Some | None | None | None |
| Waiting | Some | None | None | Some |
| Done | Some | Some | None | None |
| Cancelled | any | None | Some | None |

- **T1** `[ALWAYS]` The status/field table above holds.
- **T2** `[ALWAYS]` `started_at <= completed_at` and `started_at <= cancelled_at` when both are Some. Every action timestamp is `<= now`.
- **T3** `[ON_CREATE]` `review_date.map_or(true, |r| r >= today)`
- **T4** `[ALWAYS]` `review_date.map_or(true, |r| r <= due_date.date())`
- **T5** `[ON_CREATE]` `due_at() > meta.created_at`; `original_due_date == due_date`
- **T6** `[ALWAYS]` `original_due_date` never changes after creation.
- **T7** `[ALWAYS]` `depends_on` has no duplicates, does not contain `self.id`, and the dependency graph has no cycles.
- **T8** `[ALWAYS]` `reopened_from == Some(t) ⇒ t.status ∈ {Done, Cancelled}`; each task is reopened at most once (the new task can itself be reopened later, which forms a chain).
- **T10** `[ALWAYS]` `assignment_id == Some(a) ⇒ course_id == Some(a.course_id)`
- **T11** `[ALWAYS]` `available_from.map_or(true, |a| a < due_date)`
- **T12** `[GUARD start()]` `available_from.map_or(true, |a| instant(a, tz) <= now)`. Starting before the available date is rejected.
- **T13** `[GUARD start()]` every `depends_on` task is Done or Cancelled.
- **T14** `[ALWAYS]` `estimate.map_or(true, |e| e > 0)` (a positive span).
- **Derived phase** (Todo only): `NotYetAvailable` (now < available_from), `Available`
- **T9** `[ON_CREATE via reopen]` the new `due_date` must be in the future (`due_at() > now`); T3 applies to the new `review_date`.

**Transitions**
```
 Todo ──start──► InProgress ──wait──► Waiting
  │                 │   ▲               │
  │                 │   └────resume─────┘
  │                 ├──complete──► Done                (terminal)
  │                 │                ▲
  │                 │   Waiting ──complete──┘
  └──cancel──► Cancelled ◄──cancel── InProgress | Waiting   (terminal)
```

| Transition | From | Guard | Effect |
|---|---|---|---|
| `start()` | Todo | now >= `available_from` (T12); every `depends_on` task is Done or Cancelled (T13) | `started_at = now` |
| `wait(reason)` | InProgress | — | `waiting_on = Some(reason)` |
| `resume()` | Waiting | — | `waiting_on = None` |
| `complete()` | InProgress, Waiting | — | `completed_at = now`, `waiting_on = None` |
| `cancel()` | Todo, InProgress, Waiting | — | `cancelled_at = now`, `waiting_on = None` |

Done and Cancelled are **terminal** and can never be reopened, which protects the productivity history. The UI's "Reopen" action calls `reopen_as_new()`: it creates a **new** Todo task that copies the content, requires a new `due_date` (and a new `review_date` if one is wanted), and links back to the original through `reopened_from`.

**Methods**
```rust
// Constructors
impl Task<Todo> {
    fn try_new(title, description, review_date, due_date, depends_on, tags, resources, locations)
        -> Result<Task<Todo>, Error>;                       // T3, T5, T7
}

// Non-terminal states: Todo | InProgress | Waiting
impl<S: OpenTaskState> Task<S> {
    fn try_update_title(self, NonEmptyString) -> Result<Self, Error>;
    fn try_update_description(self, Option<NonEmptyString>) -> Result<Self, Error>;
    fn try_update_review_date(self, Option<Date>) -> Result<Self, Error>;   // T4, and >= today
    fn try_set_estimate(self, Option<Span>) -> Result<Self, Error>;         // positive span
    fn try_set_available_from(self, Option<DateTime>) -> Result<Self, Error>; // guard: status == Todo; T11
    fn try_set_course(self, course: Option<Ref<Course>>, assignment: Option<Ref<Assignment>>) -> Result<Self, Error>; // T10
    fn is_available(&self) -> bool;   // None => available immediately
    fn try_mark_reviewed(self, next_review_date: Option<Date>) -> Result<Self, Error>;
        // last_reviewed_at = now; logs whether the review happened by review_date
    fn try_update_due_date(self, DateTime) -> Result<Self, Error>;          // T4; original_due_date unchanged
    fn try_set_dependencies(self, Vec<Ref<Task>>) -> Result<Self, Error>;  // T7
    fn try_cancel(self) -> Result<Task<Cancelled>, Error>;
}
impl Task<Todo>       { fn try_start(self)  -> Result<Task<InProgress>, Error>; }
impl Task<InProgress> { fn try_wait(self, reason: NonEmptyString) -> Result<Task<Waiting>, Error>;
                        fn try_complete(self) -> Result<Task<Done>, Error>; }
impl Task<Waiting>    { fn try_resume(self) -> Result<Task<InProgress>, Error>;
                        fn try_update_waiting_on(self, NonEmptyString) -> Result<Self, Error>;
                        fn try_complete(self) -> Result<Task<Done>, Error>; }

// All states
impl<S: TaskState> Task<S> {
    fn set_tags(self, Vec<Ref<Tag>>) -> Result<Self, Error>;
    fn set_resources(self, Vec<Ref<Resource>>) -> Result<Self, Error>;
    fn set_locations(self, Vec<Ref<Location>>) -> Result<Self, Error>;
    fn duplicate(&self, new_due_date: DateTime) -> Result<Task<Todo>, Error>;  // copy with no link back
}
impl<S: TerminalTaskState> Task<S> {   // Done | Cancelled
    fn reopen_as_new(&self, due_date: DateTime, review_date: Option<Date>) -> Result<Task<Todo>, Error>; // T8, T9
}

// Loading from the DB, where the status is only known at runtime
enum AnyTask { Todo(Task<Todo>), InProgress(Task<InProgress>), Waiting(Task<Waiting>),
               Done(Task<Done>), Cancelled(Task<Cancelled>) }
```

**Productivity queries**
```rust
enum Baseline { CreatedAt, StartedAt }
enum DueRef   { Original, Current }
enum CancelledPolicy { Exclude, CountAsMiss }

struct CompletionQuery {
    window: Range<Timestamp>,     // any span inside [settings.app_started_at, now]
    baseline: Baseline,
    due: DueRef,
    within_pct: Percent,          // "completed within x% of the allotted time"
    cancelled: CancelledPolicy,
}
struct CompletionReport {
    excluding_trashed: Option<Percent>,
    including_trashed: Option<Percent>,   // adds tasks trashed while open (see Trashed tasks)
    trashed_while_open: u32,
}
fn completion_rate(q: &CompletionQuery) -> CompletionReport;   // a value is None when its population is empty
```
- **Q1** `[GUARD]` `settings.app_started_at <= q.window.min` and `q.window.max <= now`
- **Population:** tasks with `due_at(due) ∈ window`. Cancelled tasks are handled by `cancelled`. Purged tasks are gone by definition.
- **Trashed tasks:** every task metric is reported **twice**, excluding and including trashed tasks.
  - Only tasks trashed while in a **significant stage** (Todo, InProgress, Waiting) are added in the "including" variant. Trashing open work is a real signal (silently dropped work), and it counts as a **miss**.
  - Tasks trashed after reaching Done or Cancelled are housekeeping. Their outcome was already final, so they are treated exactly like Live tasks in both variants.
  - The stage at trash time comes from the change log (the `trash` entry's `before.status`).
- **Ratio:** `r = (completed_at − base) / (due_at − base)`. If `due_at <= base` (e.g. a task only started after its due date with `Baseline::StartedAt`), any completion counts as a miss (Q-002).
- **Hit:** `status == Done && r <= within_pct / 100`. Tasks still open after their due date are misses.
- **Result:** `hits / population × 100`
- Other useful queries from the same fields: average `r`, the share of tasks whose due date was moved (`due_date != original_due_date`), and throughput (Done per week).

**Late completions** (how many finished tasks were late, and by how much)
```rust
struct LatenessQuery { window: Range<Timestamp>, due: DueRef }   // Q1 applies
struct LatenessReport {
    completed: u32,                 // Done tasks with due_at(due) ∈ window
    completed_late: u32,            // of those, completed_at > due_at
    share_late: Option<Percent>,    // None when nothing was completed
    started_after_due: u32,         // late ones only started after their due date
    mean_late, median_late, p90_late, max_late: Option<Duration>,  // completed_at − due_at, late ones only
    buckets: LateBuckets,           // < 1 day, 1–3 days, 3–7 days, 1–4 weeks, > 4 weeks
}
fn lateness_report(q: &LatenessQuery) -> LatenessReport;
```
- A late completion is still a miss in `completion_rate`; this report says how late. Tasks trashed after reaching Done count like Live ones; open and cancelled work is not part of it.

---

### 2. Events

```rust
enum EventStatus { Planned, Cancelled }

struct Event<S: EventState> {
    meta: Meta,
    title: NonEmptyString,
    description: Option<NonEmptyString>,
    status: EventStatus,
    start: DateTime,
    end: DateTime,
    tz: Tz,
    attended: bool,                   // replaces `missed: DateTime`
    location: Option<Ref<Location>>,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
    cancelled_at: Option<Timestamp>,
    series: Option<SeriesLink>,         // set when generated by a Series (see Recurrence)
}
fn start_at(&self) -> Timestamp { instant(self.start, self.tz) }
fn end_at(&self)   -> Timestamp { instant(self.end, self.tz) }
```
`planned_at` is removed (same as `meta.created_at`).

**Constraints**
- **E1** `[ALWAYS]` `start < end`
- **E2** `[ALWAYS]` `attended ⇒ end_at() <= now && status == Planned`
- **E3** `[ALWAYS]` `cancelled_at.is_some() ⇔ status == Cancelled`
- **E4** `[ON_CREATE]` `status == Planned && attended == false`
- **E5** `[GUARD cancel(), reinstate()]` only while `now < end_at()`.
- **E6** `[GUARD cancel(), reschedule()]` the event is not attended.

**Derived phase** (Planned only): `Upcoming` (now < start_at), `Ongoing` (start_at <= now < end_at), `Past` (end_at <= now).
**Derived** `missed() = status == Planned && !attended && end_at() <= now`

**Transitions**

| Transition | From | Guard | Effect |
|---|---|---|---|
| `mark_attended()` | Planned | `end_at() <= now` | `attended = true` |
| `unmark_attended()` | Planned | `attended` | `attended = false` |
| `cancel()` | Planned | `!attended && now < end_at()` | `cancelled_at = now` |
| `reinstate()` | Cancelled | `now < end_at()` | `cancelled_at = None` |

**Methods**
```rust
impl Event<Planned> {
    fn try_new(title, description, start, end, location, resources, tags) -> Result<Self, Error>; // tz = effective tz
    fn try_reschedule(self, start: DateTime, end: DateTime) -> Result<Self, Error>; // guard: !attended; E1
    fn try_mark_attended(self) -> Result<Self, Error>;
    fn try_unmark_attended(self) -> Result<Self, Error>;
    fn try_cancel(self) -> Result<Event<Cancelled>, Error>;
}
impl Event<Cancelled> { fn try_reinstate(self) -> Result<Event<Planned>, Error>; }
impl<S: EventState> Event<S> {
    fn try_update_title(self, NonEmptyString) -> Result<Self, Error>;
    fn try_update_description(self, Option<NonEmptyString>) -> Result<Self, Error>;
    fn set_location(self, Option<Ref<Location>>) -> Result<Self, Error>;
    fn set_resources(self, Vec<Ref<Resource>>) -> Result<Self, Error>;
    fn set_tags(self, Vec<Ref<Tag>>) -> Result<Self, Error>;
}
// Query: attendance_rate(window) = attended / (attended + missed) over Planned events with end_at ∈ window
```

---

### 3. Finance

#### 3.1 `FinanceInstitute`
```rust
enum FinanceInstituteType { Bank, CreditUnion, Lender, CryptoExchange, Other }

struct FinanceInstitute {
    meta: Meta,
    title: NonEmptyString,
    institute_type: FinanceInstituteType,
    routing_no: Option<RoutingNumber>,
    locations: Vec<Ref<Location>>,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}
```
- **FI1** `[ALWAYS]` `title.to_lowercase()` is UNIQUE
- No business states. Archiving is the generic stash (see Record Lifecycle).

```rust
impl FinanceInstitute {
    fn try_new(title, institute_type, routing_no, locations, resources, tags) -> Result<Self, Error>;
    fn try_update(self, title, institute_type, routing_no) -> Result<Self, Error>;
    fn set_locations(..); fn set_resources(..); fn set_tags(..);
}
```

#### 3.2 `FinanceAccount`
```rust
enum FinanceAccountType { Checking, Savings, CreditCard, HYSA, HSA, Loan, Cash }

struct FinanceAccount {
    meta: Meta,
    institute_id: Option<Ref<FinanceInstitute>>,          // None only for Cash
    account_type: FinanceAccountType,                     // was missing in v1
    title: NonEmptyString,
    description: NonEmptyString,
    account_no_last4: Option<Last4>,
    currency: CurrencyCode,
    interest_rate: Option<Percent>,
    opening_transaction_ids: Vec<Ref<FinanceTransaction>>, // where the first balance came from
    review_date: Date,
    last_reviewed_at: Option<Timestamp>,
    review_pattern: Option<Repeat>,     // next review_date is computed on mark_reviewed()
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}
fn balance(&self) -> Money; // derived: Σ effect of Live Completed transactions touching this account (archived ones included)
```
- **FA1** `[ALWAYS]` `(account_type == Cash) ⇔ institute_id.is_none()`
- **FA2** `[ON_CREATE]` the institute, if any, is Active (L4)
- **FA3** `[ALWAYS]` each `opening_transaction_ids` entry is Completed, touches this account (`account_from` or `account_to`), and has `money.currency == currency`
- **FA4** `[ALWAYS]` no Completed transaction touching this account has an earlier `completed_at` than the earliest opening transaction. *(The opening transactions really are the first balance.)*
- **FA5** `[ALWAYS]` `opening_transaction_ids` has no duplicates. It is empty only while the account has no Completed transactions.
- **FA6** `[ON_EDIT currency]` allowed only while no transaction touches the account
- **FA7** `[ALWAYS]` `(title, institute_id)` is UNIQUE
- **FA8** `[GUARD mark_reviewed()]` the next review date is after today.
- No business states. A closed account is simply stashed; its history and balance stay intact.

```rust
impl FinanceAccount {
    fn try_new(institute_id, account_type, title, description, last4, currency,
               interest_rate, review_date, resources, tags) -> Result<Self, Error>;
    fn try_record_opening_balance(self, money: Money, on: DateTime) -> Result<(Self, FinanceTransaction<Completed>), Error>;
        // creates an Income into the account, or for Loan/CreditCard debt an Expense out of it (the
        // balance shows the amount owed as negative), and appends its id (Q-006)
    fn try_add_opening_transaction(self, Ref<FinanceTransaction>) -> Result<Self, Error>; // FA3–FA5
    fn try_update(self, title, description, last4, interest_rate) -> Result<Self, Error>;
    fn try_set_review_date(self, Date) -> Result<Self, Error>;
    fn try_mark_reviewed(self, next_review_date: Date) -> Result<Self, Error>; // next > today; last_reviewed_at = now
    fn balance(&self) -> Money; fn set_resources(..); fn set_tags(..);
}
```

#### 3.3 `FinanceTransaction`
```rust
enum FinanceTransactionType   { Income, Expense, Transfer }
enum FinanceTransactionStatus { Planned, Completed, Cancelled }

struct FinanceTransaction<S: TxState> {
    meta: Meta,
    transaction_type: FinanceTransactionType,
    status: FinanceTransactionStatus,
    money: Money,
    money_to: Option<Money>,                  // only for cross-currency transfers
    description: NonEmptyString,
    account_from: Option<Ref<FinanceAccount>>,
    account_to: Option<Ref<FinanceAccount>>,
    budget_id: Option<Ref<FinanceBudget>>,
    subscription_id: Option<Ref<Subscription>>,
    reverses: Option<Ref<FinanceTransaction>>, // was a required ID in v1
    planned_for: DateTime,                     // renamed from planned_at
    completed_at: Option<DateTime>,            // user-entered (e.g. the day the bank cleared it)
    cancelled_at: Option<Timestamp>,
    tz: Tz,
    tags: Vec<Ref<Tag>>,
    series: Option<SeriesLink>,                // salary, rent, subscription payments
}
```
- **FT1** `[ALWAYS]` `money.amount > 0`, and `money_to.amount > 0` when Some
- **FT2** `[ALWAYS]` account presence by type:
  - Income: `from == None`, `to == Some`
  - Expense: `from == Some`, `to == None`
  - Transfer: both Some and `from != to`
- **FT3** `[ALWAYS]` currencies:
  - `money.currency == from.currency` (or `to.currency` for Income)
  - Transfer: `money_to.is_some() ⇔ from.currency != to.currency`, and the received currency (`money_to` or `money`) equals `to.currency`
- **FT4** `[ALWAYS]` `completed_at.is_some() ⇔ Completed`; `cancelled_at.is_some() ⇔ Cancelled`
- **FT5** `[ALWAYS]` `instant(completed_at, tz) <= now`
- **FT6** `[ON_CREATE]` the accounts are Active (L4)
- **FT7** `[ALWAYS]` reversal rules when `reverses == Some(t)`:
  - `t` is Completed, and `t.reverses == None` (a reversal cannot itself be reversed)
  - self has the same type, accounts and money as `t`
  - at most one transaction reverses `t`
  - **balance effect of a reversal = −(effect of `t`)**
- **FT8** `[ALWAYS]` `budget_id.is_some() ⇒ type == Expense`, `budget.money.currency == money.currency`, and the transaction date (`completed_at` or `planned_for`) is within the budget's period
- **FT9** `[ALWAYS]` once Completed, only `description` and `tags` can change; corrections are made by reversal
- **FT10** trash/purge of a Completed transaction is rejected while it is referenced by a reversal or by any account's `opening_transaction_ids`. Planned and Cancelled transactions can be trashed or purged freely.

| Transition | From | Guard | Effect |
|---|---|---|---|
| `complete(at)` | Planned | accounts are Active; FT5 | `completed_at = Some(at)` |
| `cancel()` | Planned | — | `cancelled_at = now` |
| `reinstate()` | Cancelled | accounts are Active | `cancelled_at = None` |
| `reverse(description)` | Completed | FT7 | creates a **new** Completed transaction with `reverses = Some(self.id)` |

```rust
impl FinanceTransaction<Planned> {
    fn try_new(type, money, money_to, description, from, to, budget_id, planned_for, tags) -> Result<Self, Error>;
    fn try_update(self, money, money_to, description, from, to, budget_id, planned_for) -> Result<Self, Error>;
    fn try_complete(self, at: DateTime) -> Result<FinanceTransaction<Completed>, Error>;
    fn try_cancel(self) -> Result<FinanceTransaction<Cancelled>, Error>;
}
impl FinanceTransaction<Completed> {
    fn try_new_completed(..., completed_at: DateTime) -> Result<Self, Error>; // log something already done
    fn try_reverse(&self, description: NonEmptyString) -> Result<FinanceTransaction<Completed>, Error>;
    fn try_update_description(self, NonEmptyString) -> Result<Self, Error>;
}
impl FinanceTransaction<Cancelled> { fn try_reinstate(self) -> Result<FinanceTransaction<Planned>, Error>; }
impl<S> FinanceTransaction<S> { fn set_tags(..); }
```

#### 3.4 `FinanceBudget`
```rust
struct FinanceBudget {
    meta: Meta,
    title: NonEmptyString,
    description: NonEmptyString,
    money: Money,
    start: Date,
    end: Date,
    rollover_unused: bool,
    rolls_into: Option<Ref<FinanceBudget>>,
    tags: Vec<Ref<Tag>>,
    series: Option<SeriesLink>,         // budget periods (see Recurrence)
}
fn spent(&self) -> Money;     // Σ Live, Completed Expense transactions with this budget_id (net of reversals)
fn remaining(&self) -> Money; // money − spent (+ rolled-in amount)
```
`planned_at` is removed (same as `meta.created_at`).
- **FB1** `[ALWAYS]` `start <= end`, `money.amount > 0`
- **FB2** `[ALWAYS]` `rolls_into == Some(b) ⇒ rollover_unused && b.start > self.end && b.money.currency == money.currency`
- **FB3** `[ALWAYS]` the rollover chain has no cycles; each budget is rolled into by at most one budget
- **FB4** `[ON_EDIT start/end]` all linked transactions stay inside the new period
- **FB5** `[ON_EDIT money.currency]` allowed only while no transaction is linked
- **FB6** `[GUARD try_update()]` an Ended budget cannot be changed.
- **Derived phase:** `Upcoming` (today < start), `Active`, `Ended` (today > end). The phase is time-driven, so there are no transitions.

```rust
impl FinanceBudget {
    fn try_new(title, description, money, start, end, rollover_unused, tags) -> Result<Self, Error>;
    fn try_update(self, title, description, money, start, end) -> Result<Self, Error>; // guard: phase != Ended
    fn try_set_rollover(self, rollover_unused: bool, rolls_into: Option<Ref<FinanceBudget>>) -> Result<Self, Error>;
    fn spent(&self) -> Money; fn remaining(&self) -> Money; fn set_tags(..);
}
```

#### 3.5 `Subscription`
```rust
enum SubscriptionStatus { Trial, Active, Paused, Cancelled }

struct Subscription<S: SubState> {
    meta: Meta,
    account_id: Ref<FinanceAccount>,
    budget_id: Option<Ref<FinanceBudget>>,   // was required in v1
    status: SubscriptionStatus,
    title: NonEmptyString,
    description: NonEmptyString,
    money: Money,
    started_on: Date,
    trial_end_date: Option<Date>,
    next_billing_date: Date,                 // = earliest Planned transaction of the billing series, when one exists
    auto_renew: bool,
    paused_at: Option<Timestamp>,
    cancelled_at: Option<Timestamp>,
    contacts: Vec<Ref<Contact>>,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
    billing_series_id: Option<Ref<Series>>, // generates the Planned payment transactions (see Recurrence)
}
```
`active: bool` is replaced by `status`.
- **SU1** `[ALWAYS]` `status == Trial ⇒ trial_end_date.is_some()`; `trial_end_date >= started_on`
- **SU2** `[ALWAYS]` `paused_at.is_some() ⇔ Paused`; `cancelled_at.is_some() ⇔ Cancelled`
- **SU3** `[ALWAYS]` `money.currency == account.currency`, and `money.amount > 0`
- **SU4** `[ALWAYS]` `next_billing_date >= started_on`
- **SU5** `[ON_CREATE]` the account is Active (L4)
- **SU6** `[GUARD resume(), reactivate()]` the new next billing date is today or later.

| Transition | From | Guard | Effect |
|---|---|---|---|
| `convert()` | Trial | — | status = Active |
| `pause()` | Active | — | `paused_at = now` |
| `resume(next_billing_date)` | Paused | `next_billing_date >= today` | `paused_at = None` |
| `cancel()` | Trial, Active, Paused | — | `cancelled_at = now`, `paused_at = None` |
| `reactivate(next_billing_date)` | Cancelled | account Active; date >= today | `cancelled_at = None`, status = Active |

```rust
impl Subscription<Trial> {
    fn try_new(account_id, budget_id, title, description, money, started_on, trial_end_date,
               next_billing_date, auto_renew, contacts, resources, tags) -> Result<Self, Error>;
    fn try_convert(self) -> Result<Subscription<Active>, Error>;
}
impl Subscription<Active> {
    fn try_new_active(...) -> Result<Self, Error>;  // no trial
    fn try_record_payment(self, paid_on: DateTime, next_billing_date: Date)
        -> Result<(Self, FinanceTransaction<Completed>), Error>; // Expense with subscription_id; next date moves forward
    fn try_pause(self) -> Result<Subscription<Paused>, Error>;
}
impl Subscription<Paused>    { fn try_resume(self, next: Date) -> Result<Subscription<Active>, Error>; }
impl Subscription<Cancelled> { fn try_reactivate(self, next: Date) -> Result<Subscription<Active>, Error>; }
impl<S: NotCancelled> Subscription<S> {
    fn try_update(self, title, description, money, budget_id, auto_renew) -> Result<Self, Error>;
    fn try_change_account(self, Ref<FinanceAccount>) -> Result<Self, Error>; // SU3
    fn try_cancel(self) -> Result<Subscription<Cancelled>, Error>;
}
impl<S> Subscription<S> { fn set_contacts(..); fn set_resources(..); fn set_tags(..); }
```

---

### 4. Career

**Chain rule:** every record in the career history comes from the stage before it.
```
JobProspect ──apply──► JobApplication ──accept──► JobPosition
```
- Every `JobApplication` applies to an existing `JobProspect`.
- Every `JobPosition` comes from an `Accepted` `JobApplication`.
- No stage can be skipped, either between records or inside a record's own status flow.
- Past jobs (from before using the app) are entered with the same chain. A "Log past job" UI action creates the prospect, application and position in one go, walking every stage with user-entered dates.

#### 4.1 `JobProspect`
```rust
enum JobProspectStatus { Researching, ReadyToApply, Applied, Abandoned }
enum WorkMode { OnSite, Remote, Hybrid }
enum JobCompensationType { Hourly, Annually }

struct Compensation { range: Range<Money>, period: JobCompensationType }

struct ProspectStatusChange { status: JobProspectStatus, on: DateTime } // user-entered, defaults to now

struct JobProspect<S: ProspectState> {
    meta: Meta,
    role_title: NonEmptyString,
    company_name: NonEmptyString,              // renamed from company_title
    description: NonEmptyString,
    status: JobProspectStatus,
    status_log: Vec<ProspectStatusChange>,
    apply_by: Option<DateTime>,                // was required in v1
    estimated_compensation: Option<Compensation>,
    work_mode: WorkMode,
    available_from: Option<DateTime>,     // applications open on this date; cannot apply before it
    location: Option<Ref<Location>>,
    contacts: Vec<Ref<Contact>>,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}
```
- **JP1** `[ALWAYS]` `work_mode ∈ {OnSite, Hybrid} ⇒ location.is_some()`
- **JP2** `[ALWAYS]` `range.min.currency == range.max.currency`
- **JP3** `[ALWAYS]` `status == Applied ⇔` a Live JobApplication exists for this prospect
- **JP5** `[ALWAYS]` `available_from` and `apply_by` both Some ⇒ `available_from < apply_by`
- **JP6** `[GUARD apply()]` `available_from.map_or(true, |a| a <= applied_at)`, and `applied_at` resolves to `<= now`. Applying before the available date is rejected.
- **JP4** `[ALWAYS]` `status_log` is non-empty, starts with `Researching`, is sorted by `on` (all `<= now`), ends with the current `status`, and contains `ReadyToApply` before any `Applied` *(no skipping)*

| Transition | From | Guard | Effect |
|---|---|---|---|
| `mark_ready()` | Researching | — | ReadyToApply |
| `back_to_research()` | ReadyToApply | — | Researching |
| `apply(..)` | ReadyToApply **only** | JP6 | Applied; creates a `JobApplication` |
| *(automatic)* | Applied | the last Live application is trashed or purged | ReadyToApply |
| `abandon()` | Researching, ReadyToApply | — | Abandoned |
| `revive()` | Abandoned | — | Researching |

Every transition appends to `status_log`.

```rust
impl JobProspect<Researching> {
    fn try_new(role_title, company_name, description, apply_by, estimated_compensation,
               work_mode, location, contacts, resources, tags) -> Result<Self, Error>;
    fn try_mark_ready(self, on: DateTime) -> Result<JobProspect<ReadyToApply>, Error>;
}
impl JobProspect<ReadyToApply> {
    fn try_apply(self, application_form: Markdown, applied_at: DateTime)
        -> Result<(JobProspect<Applied>, JobApplication<Applied>), Error>;
    fn try_back_to_research(self, on: DateTime) -> Result<JobProspect<Researching>, Error>;
}
impl<S: PreApply> JobProspect<S> {   // Researching | ReadyToApply
    fn try_update(self, role_title, company_name, description, apply_by, estimated_compensation,
                  work_mode, available_from, location) -> Result<Self, Error>;
    fn try_abandon(self, on: DateTime) -> Result<JobProspect<Abandoned>, Error>;
}
impl JobProspect<Abandoned> { fn try_revive(self, on: DateTime) -> Result<JobProspect<Researching>, Error>; }
impl<S> JobProspect<S> { fn set_contacts(..); fn set_resources(..); fn set_tags(..); }
```

#### 4.2 `JobApplication`
```rust
enum JobApplicationStatus {
    Applied, Screening, Interviewing, Offer,   // ordered stages
    Accepted, Declined, Rejected, Withdrawn,   // terminal; Declined = I turned down the offer
}

struct StatusChange { status: JobApplicationStatus, on: DateTime } // user-entered, defaults to now

struct JobApplication<S: ApplicationState> {
    meta: Meta,
    job_prospect_id: Ref<JobProspect>,        // required: no application without a prospect
    application_status: JobApplicationStatus,
    status_log: Vec<StatusChange>,
    application_form: Markdown,               // questions + answers as filled in, kept for reference
    applied_at: DateTime,                     // == status_log[0].on
    last_feedback_date: Option<Date>,
    response_required_by: Option<DateTime>,
    tags: Vec<Ref<Tag>>,
}
```
- **JA1** `[ALWAYS]` at most one **non-terminal** Live application per prospect
- **JA2** `[ON_CREATE]` the prospect is `ReadyToApply`, and `applied_at >=` the prospect's `ReadyToApply` entry in its `status_log`
- **JA3** `[ALWAYS]` `status_log` starts with `Applied` at `applied_at`, is sorted by `on` (all `<= now`), ends with the current status, and **walks the stages in order with no skips**: `Applied → Screening → Interviewing → Offer`. A terminal entry is always last:
  - `Accepted` and `Declined` must follow `Offer`
  - `Rejected` and `Withdrawn` may follow any non-terminal stage
- **JA4** `[ALWAYS]` `last_feedback_date.map_or(true, |d| applied_at.date() <= d && d <= today)`
- **JA5** `[ALWAYS]` `response_required_by.is_some() ⇒ status ∈ {Interviewing, Offer}`
- **JA7** `[ALWAYS]` `application_form` is a non-empty Markdown document. Suggested layout: one `## Question` heading per question, followed by the answer. It is free text and can be edited at any time, even after the application reaches a terminal state, because it is a personal record and not part of the status history.
- **JA6** `trash()`/`purge()` are rejected while a JobPosition references this application (**L5**/**L7**)

| Transition | From | To |
|---|---|---|
| `to_screening(on)` | Applied | Screening |
| `to_interviewing(on)` | Screening **only** | Interviewing |
| `receive_offer(on, respond_by)` | Interviewing **only** | Offer |
| `accept(on, position)` | Offer **only** | Accepted → creates `JobPosition` |
| `decline(on)` | Offer **only** | Declined |
| `reject(on)` | Applied, Screening, Interviewing, Offer | Rejected |
| `withdraw(on)` | Applied, Screening, Interviewing, Offer | Withdrawn |

If a company skipped a stage in real life (e.g. no screening call), it is still logged, on the same date as the next stage. That keeps the chain intact. Terminal states never change.

```rust
impl<S: OpenApplication> JobApplication<S> {     // Applied | Screening | Interviewing | Offer
    fn try_record_feedback(self, on: Date) -> Result<Self, Error>;
    fn try_reject(self, on: DateTime) -> Result<JobApplication<Rejected>, Error>;
    fn try_withdraw(self, on: DateTime) -> Result<JobApplication<Withdrawn>, Error>;
}
impl JobApplication<Applied>      { fn try_to_screening(self, on: DateTime) -> Result<JobApplication<Screening>, Error>; }
impl JobApplication<Screening>    { fn try_to_interviewing(self, on: DateTime) -> Result<JobApplication<Interviewing>, Error>; }
impl JobApplication<Interviewing> { fn try_receive_offer(self, on: DateTime, respond_by: Option<DateTime>)
                                        -> Result<JobApplication<Offer>, Error>; }
impl JobApplication<Offer> {
    fn try_accept(self, on: DateTime, position: NewJobPosition) -> Result<(JobApplication<Accepted>, JobPosition), Error>;
    fn try_decline(self, on: DateTime) -> Result<JobApplication<Declined>, Error>;
}
impl<S> JobApplication<S> {
    fn try_update_application_form(self, Markdown) -> Result<Self, Error>; // allowed in every status
    fn set_tags(..);
}
```

#### 4.3 `JobPosition`
```rust
struct JobPosition {
    meta: Meta,
    job_application_id: Ref<JobApplication>,  // required: every job comes from an application
    title: NonEmptyString,                    // company comes from application → prospect
    start: Date,
    end: Option<Date>,
    compensation: Money,
    pay_period: JobCompensationType,
    weekly_hours: Decimal,
    work_mode: WorkMode,
    location: Option<Ref<Location>>,
    resources: Vec<Ref<Resource>>,
    contacts: Vec<Ref<Contact>>,
    tags: Vec<Ref<Tag>>,
}
fn company_name(&self) -> NonEmptyString; // derived through application → prospect
```
- **JPo1** `[ALWAYS]` the application's status is `Accepted`; exactly one position per Accepted application
- **JPo2** `[ALWAYS]` `start >=` the date of the application's `Accepted` entry; `end.map_or(true, |e| start < e)`
- **JPo3** `[ALWAYS]` `0 < weekly_hours <= 168`, `compensation.amount > 0`
- **JPo4** `[ALWAYS]` `work_mode ∈ {OnSite, Hybrid} ⇒ location.is_some()`
- **Derived phase:** `Upcoming` (today < start), `Current`, `Ended` (end <= today)
- A position is created only by `JobApplication<Offer>::try_accept`. There is no standalone constructor.

```rust
impl JobPosition {
    // no try_new: see JobApplication<Offer>::try_accept
    fn try_update(self, title, compensation, pay_period, weekly_hours, work_mode, location) -> Result<Self, Error>;
    fn try_end(self, on: Date) -> Result<Self, Error>;        // guard: end.is_none(); JPo2
    fn try_clear_end(self) -> Result<Self, Error>;            // fix a wrongly entered end date
    fn company_name(&self) -> NonEmptyString;
    fn set_contacts(..); fn set_resources(..); fn set_tags(..);
}
```

### 5. Nutrition

```rust
struct Ingredient {               // value object embedded in Recipe (no id)
    name: NonEmptyString,
    quantity: Option<Decimal>,
    unit: Option<NonEmptyString>,
    is_optional: bool,
}

struct Recipe {
    meta: Meta,
    title: NonEmptyString,
    description: NonEmptyString,
    prep_time_mins: u32,
    cook_time_mins: u32,
    servings: u8,
    ingredients: Vec<Ingredient>,
    instructions: Vec<NonEmptyString>,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}
```
- **IN1** `[ALWAYS]` `quantity.map_or(true, |q| q > 0)`; `unit.is_some() ⇒ quantity.is_some()`
- **RE1** `[ALWAYS]` `servings >= 1`; `ingredients` and `instructions` are non-empty
- **RE2** `[ALWAYS]` `title.to_lowercase()` is UNIQUE
- **RE3** `[ALWAYS]` no two ingredients have the same `name.to_lowercase()`
- **RE4** `[GUARD log_cooked()]` the cooked time is not in the future; servings ≥ 1.
- No states.

```rust
impl Recipe {
    fn try_new(...) -> Result<Self, Error>;
    fn try_update_meta(self, title, description, prep, cook, servings) -> Result<Self, Error>;
    fn try_add_ingredient(self, Ingredient) -> Result<Self, Error>;
    fn try_update_ingredient(self, index: usize, Ingredient) -> Result<Self, Error>;
    fn try_remove_ingredient(self, index: usize) -> Result<Self, Error>;   // RE1
    fn try_set_instructions(self, Vec<NonEmptyString>) -> Result<Self, Error>;
    fn scaled(&self, servings: u8) -> Recipe;   // view only, not persisted
    fn log_cooked(&self, on: DateTime, servings: u8) -> Result<(), Error>; // change-log only; cooking frequency insight
    fn set_resources(..); fn set_tags(..);
}
```

---

### 6. Wikis

```rust
struct Wiki {
    meta: Meta,
    title: NonEmptyString,
    notes: Markdown,                 // non-empty; kept as written (01-ui.md renders it)
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}
```
- **WI1** `[ALWAYS]` `title.to_lowercase()` is UNIQUE
- No states.
- **Methods:** `try_new`, `try_update_title`, `try_update_notes`, `set_resources`, `set_tags`

---

### 7. Checklists (template + run)

```rust
struct ChecklistStep {                       // value object (renamed from SequentialList)
    title: NonEmptyString,
    duration_to_next_step: Option<Span>,
}

struct Checklist {                           // the template
    meta: Meta,
    title: NonEmptyString,
    steps: Vec<ChecklistStep>,
    tags: Vec<Ref<Tag>>,
    series: Option<SeriesLink>,         // set when generated by a Series (see Recurrence)
}

enum ChecklistRunStatus { InProgress, Completed, Abandoned }

struct ChecklistRun<S: RunState> {           // one execution of a template
    meta: Meta,
    checklist_id: Ref<Checklist>,
    status: ChecklistRunStatus,
    steps: Vec<ChecklistStep>,               // snapshot of the template at start
    checked_at: Vec<Option<Timestamp>>,      // one entry per step
    started_at: Timestamp,
    completed_at: Option<Timestamp>,
    abandoned_at: Option<Timestamp>,
}
```
- **CL1** `[ALWAYS]` `steps` is non-empty; `duration_to_next_step` is positive and is `None` on the last step
- **CL2** `[ALWAYS]` `title.to_lowercase()` is UNIQUE
- **CR1** `[ALWAYS]` `checked_at.len() == steps.len()`
- **CR2** `[ALWAYS]` sequential: `checked_at[i].is_some() ⇒ checked_at[i-1].is_some()`, and the timestamps never decrease
- **CR3** `[ALWAYS]` `Completed ⇔` every step is checked and `completed_at.is_some()`; `abandoned_at.is_some() ⇔ Abandoned`
- **Derived:** step `i+1` is *due* at `checked_at[i] + steps[i].duration_to_next_step`
- Editing a template never changes existing runs, because runs keep a snapshot.

| Transition | From | Guard | Effect |
|---|---|---|---|
| `check_next()` | InProgress | — | first unchecked step = now; when all are checked → Completed |
| `uncheck_last()` | InProgress | at least one step checked | last checked step = None |
| `abandon()` | InProgress | — | `abandoned_at = now` |
| `resume()` | Abandoned | — | `abandoned_at = None` |

```rust
impl Checklist {
    fn try_new(title, steps, tags) -> Result<Self, Error>;
    fn try_update_title(self, NonEmptyString) -> Result<Self, Error>;
    fn try_set_steps(self, Vec<ChecklistStep>) -> Result<Self, Error>;  // CL1
    fn start_run(&self) -> Result<ChecklistRun<InProgress>, Error>;     // guard: template is Live
    fn set_tags(..);
}
impl ChecklistRun<InProgress> {
    fn try_check_next(self) -> Result<AnyChecklistRun, Error>;          // may become Completed
    fn try_uncheck_last(self) -> Result<Self, Error>;
    fn try_abandon(self) -> Result<ChecklistRun<Abandoned>, Error>;
}
impl ChecklistRun<Abandoned> { fn try_resume(self) -> Result<ChecklistRun<InProgress>, Error>; }
```

---

### 8. Inventory

```rust
struct Asset {
    meta: Meta,
    title: NonEmptyString,
    description: NonEmptyString,
    location: Option<Ref<Location>>,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}

struct Document {
    meta: Meta,
    title: NonEmptyString,
    received: Date,                    // was DateTime
    expires: Option<Date>,
    asset_id: Option<Ref<Asset>>,      // e.g. a warranty for an asset
    resources: Vec<Ref<Resource>>,     // where the file lives
    tags: Vec<Ref<Tag>>,
}

enum LendDirection { LentOut, Borrowed }

struct LentItem<S: LendState> {
    meta: Meta,
    title: NonEmptyString,
    description: NonEmptyString,
    direction: LendDirection,
    contact: Ref<Contact>,
    asset_id: Option<Ref<Asset>>,
    checked_out_at: DateTime,
    due_date: Option<DateTime>,
    returned_at: Option<DateTime>,
    tz: Tz,
    resources: Vec<Ref<Resource>>,
    tags: Vec<Ref<Tag>>,
}
```
- **AS1** `[ALWAYS]` `title.to_lowercase()` is UNIQUE
- **DO1** `[ALWAYS]` `received <= today`; `expires.map_or(true, |e| e > received)`
- **DO2** Derived: `Valid` / `Expired` (`expires <= today`)
- **LI1** `[ALWAYS]` `due_date.map_or(true, |d| d > checked_out_at)`; `returned_at.map_or(true, |r| r >= checked_out_at)`; times resolve to `<= now`
- **LI2** `[ALWAYS]` `direction == LentOut && asset_id == Some(a) ⇒` there is no other Out LentItem for `a`
- **LI3** Derived: `overdue() = Out && due_date < now`
- `contact` is a required `Ref`, so a Contact can't be trashed while a Live LentItem references it (**L5**).
- **States:** `Out` (`returned_at == None`), `Returned`

| Transition | From | Guard | Effect |
|---|---|---|---|
| `mark_returned(at)` | Out | LI1 | `returned_at = Some(at)` |
| `undo_return()` | Returned | LI2 | `returned_at = None` |

```rust
impl Asset    { fn try_new(..); fn try_update(..); fn set_location(..); fn set_resources(..); fn set_tags(..); }
impl Document { fn try_new(..); fn try_update(self, title, received, expires) -> Result<Self, Error>;
                fn set_asset(..); fn set_resources(..); fn set_tags(..); }
impl LentItem<Out> {
    fn try_new(title, description, direction, contact, asset_id, checked_out_at, due_date, ...) -> Result<Self, Error>;
    fn try_update(self, title, description, due_date, contact) -> Result<Self, Error>;
    fn try_mark_returned(self, at: DateTime) -> Result<LentItem<Returned>, Error>;
}
impl LentItem<Returned> { fn try_undo_return(self) -> Result<LentItem<Out>, Error>; }
impl<S> LentItem<S> { fn set_resources(..); fn set_tags(..); }
```
`AssetInventory`, `DocumentInventory` and `LentItemsInventory` are queries (Live records of each type), not stored types.

---

### 9. UserProfile

```rust
struct UserSettings {                      // singleton record
    meta: Meta,
    app_started_at: Timestamp,             // set once on first run; lower bound for all history queries
    home_tz: Tz,
    active_hours: Availability,
    overrides: Vec<SettingsOverride>,      // interpretation of `temporary_diff_user_settings`
}

struct SettingsOverride {
    period: Range<Timestamp>,
    home_tz: Option<Tz>,
    active_hours: Option<Availability>,
}
fn effective_settings(&self, at: Timestamp) -> (Tz, Availability); // the override covering `at`, else base
```
- **US1** `[ALWAYS]` `app_started_at` is immutable and `<= meta.created_at`
- **US2** `[ALWAYS]` override periods don't overlap, and each sets at least one field
- **US3** UserSettings cannot be trashed or purged.
- **Methods:** `set_home_tz(Tz)`, `set_active_hours(Availability)`, `try_add_override(SettingsOverride)`, `try_remove_override(index)`, `effective_settings(at)`

---

### 10. College

Handles courses only: their sessions, assignments, required materials and syllabus. Course work is done with ordinary **Tasks** linked through `course_id` / `assignment_id`, so all task metrics apply to studying too.

```
Course ──┬── CourseSession   (one record per lecture / lab / tutorial / exam)
         ├── Assignment      (opens → due → submitted)
         ├── CourseRequirement (books, materials)
         └── Task            (course tasks, via Task.course_id / assignment_id)
```

#### 10.1 `Course`
```rust
struct Course {
    meta: Meta,
    code: NonEmptyString,              // e.g. "CS 341"
    title: NonEmptyString,
    term: NonEmptyString,              // e.g. "Fall 2026"
    start: Date,
    end: Date,
    syllabus: Option<Markdown>,
    instructors: Vec<Ref<Contact>>,    // always Contact records, reusable later (references, networking)
    location: Option<Ref<Location>>,   // default location for new sessions
    resources: Vec<Ref<Resource>>,     // course site, LMS link, ...
    tags: Vec<Ref<Tag>>,
}
```
- **CO1** `[ALWAYS]` `start <= end`
- **CO2** `[ALWAYS]` `(lower(code), lower(term))` is UNIQUE
- **CO4** `[ALWAYS]` instructors are stored only as `Contact` records, never as free text. The instructor picker fuzzy-searches Contacts or creates one. Instructors stay in Contacts after the course ends or is trashed.
- **CO3** `[ON_EDIT start/end]` every session still falls within the new dates
- **Derived phase:** `Upcoming`, `Running`, `Finished` (by date)
- Sessions, assignments and requirements hold a required `Ref<Course>`, so a course can't be trashed while Live children exist (**L5**). The UI offers "trash course with everything".

```rust
impl Course {
    fn try_new(code, title, term, start, end, syllabus, instructors, location, resources, tags) -> Result<Self, Error>;
    fn try_update(self, code, title, term, start, end) -> Result<Self, Error>;
    fn try_set_syllabus(self, Option<Markdown>) -> Result<Self, Error>;
    fn set_instructors(..); fn set_location(..); fn set_resources(..); fn set_tags(..);
    fn trash_with_children(self) -> Result<(), Error>;   // trashes sessions, assignments, requirements, then self
}
```

#### 10.2 `CourseSession`
One record per occurrence. A `Series` (e.g. "every Mon/Wed 10:00") creates these in bulk.
```rust
enum SessionKind { Lecture, Lab, Tutorial, Seminar, Exam, OfficeHours, Other }
enum SessionStatus { Scheduled, Cancelled }

struct CourseSession<S: SessionState> {
    meta: Meta,
    course_id: Ref<Course>,
    kind: SessionKind,
    title: Option<NonEmptyString>,       // e.g. "Week 3: Graphs"
    status: SessionStatus,
    start: DateTime,
    end: DateTime,
    tz: Tz,
    attended: bool,
    location: Option<Ref<Location>>,
    notes: Option<Markdown>,
    resources: Vec<Ref<Resource>>,       // slides, recordings
    cancelled_at: Option<Timestamp>,
    series: Option<SeriesLink>,
}
```
- **CS1** `[ALWAYS]` `start < end`, and `course.start <= start.date()` and `end.date() <= course.end`
- **CS2** `[ALWAYS]` `attended ⇒ end_at() <= now && status == Scheduled`
- **CS3** `[ALWAYS]` `cancelled_at.is_some() ⇔ Cancelled`; `Cancelled ⇒ !attended`
- **Derived:** `missed() = Scheduled && !attended && end_at() <= now`
- Transitions and guards are the same as Event: `mark_attended`, `unmark_attended`, `cancel` (the course cancelled it), `reinstate`.

```rust
impl CourseSession<Scheduled> {
    fn try_new(course_id, kind, title, start, end, location, resources) -> Result<Self, Error>; // location defaults to course.location
    fn try_reschedule(self, start, end) -> Result<Self, Error>;   // guard: !attended; CS1
    fn try_mark_attended(self) -> Result<Self, Error>;
    fn try_unmark_attended(self) -> Result<Self, Error>;
    fn try_cancel(self) -> Result<CourseSession<Cancelled>, Error>;
}
impl CourseSession<Cancelled> { fn try_reinstate(self) -> Result<CourseSession<Scheduled>, Error>; }
impl<S> CourseSession<S> { fn set_notes(..); fn set_location(..); fn set_resources(..); }
```

#### 10.3 `Assignment`
```rust
enum AssignmentStatus { Pending, Submitted, Excused }

struct Assignment<S: AssignmentState> {
    meta: Meta,
    course_id: Ref<Course>,
    title: NonEmptyString,
    instructions: Option<Markdown>,
    status: AssignmentStatus,
    opens_at: DateTime,
    due: DateTime,
    original_due: DateTime,              // immutable; extensions are visible
    tz: Tz,
    weight: Option<Percent>,             // share of the final grade, 0–100
    submitted_at: Option<Timestamp>,
    excused_at: Option<Timestamp>,
    grade: Option<Percent>,              // optional percentage score
    resources: Vec<Ref<Resource>>,       // submission link, rubric
    tags: Vec<Ref<Tag>>,
    series: Option<SeriesLink>,          // e.g. weekly problem sets
}
```
- **AG1** `[ALWAYS]` `opens_at < due`; `original_due` never changes after creation
- **AG2** `[ALWAYS]` `submitted_at.is_some() ⇔ Submitted`; `excused_at.is_some() ⇔ Excused`
- **AG3** `[ALWAYS]` `submitted_at >= instant(opens_at, tz)` and `<= now`
- **AG4** `[ALWAYS]` `grade.is_some() ⇒ Submitted`; `0 <= grade` (values above 100 allowed for extra credit); `0 <= weight <= 100`
- **AG5** `[ALWAYS]` the sum of `weight` across a course's Live assignments is `<= 100`
- **Derived phase** (Pending only): `NotOpen` (now < opens_at), `Open`, `Overdue` (now > due_at)
- **Derived:** `late() = submitted_at > due_at()`

| Transition | From | Guard | Effect |
|---|---|---|---|
| `submit()` | Pending | now >= opens_at | `submitted_at = now` |
| `unsubmit()` | Submitted | `grade.is_none()` | `submitted_at = None` (wrong button) |
| `excuse()` | Pending | — | `excused_at = now` (dropped or not required) |
| `unexcuse()` | Excused | — | `excused_at = None` |
| `extend(new_due)` | Pending | `new_due > due` | `due = new_due` (logged) |
| `record_grade(g)` | Submitted | — | `grade = Some(g)` |
| `clear_grade()` | Submitted | — | `grade = None` |

```rust
impl Assignment<Pending> {
    fn try_new(course_id, title, instructions, opens_at, due, weight, resources, tags) -> Result<Self, Error>;
    fn try_update(self, title, instructions, opens_at, weight) -> Result<Self, Error>;
    fn try_extend(self, new_due: DateTime) -> Result<Self, Error>;
    fn try_submit(self) -> Result<Assignment<Submitted>, Error>;
    fn try_excuse(self) -> Result<Assignment<Excused>, Error>;
    fn create_task(&self, title: NonEmptyString, due_date: DateTime) -> Result<Task<Todo>, Error>; // course + assignment links set
}
impl Assignment<Submitted> {
    fn try_unsubmit(self) -> Result<Assignment<Pending>, Error>;
    fn try_record_grade(self, Percent) -> Result<Self, Error>;
    fn clear_grade(self) -> Result<Self, Error>;
}
impl Assignment<Excused> { fn try_unexcuse(self) -> Result<Assignment<Pending>, Error>; }
impl<S> Assignment<S> { fn set_resources(..); fn set_tags(..); }
```

#### 10.4 `CourseRequirement`
```rust
enum RequirementKind { Book, Material, Software, Equipment, Other }
enum RequirementStatus { Needed, Acquired, NotNeeded }

struct CourseRequirement<S: RequirementState> {
    meta: Meta,
    course_id: Ref<Course>,
    kind: RequirementKind,
    title: NonEmptyString,
    details: Option<NonEmptyString>,     // author, edition, ISBN, version
    required: bool,                      // false = recommended
    status: RequirementStatus,
    acquired_at: Option<Timestamp>,
    asset_id: Option<Ref<Asset>>,        // link to Inventory once owned
    resources: Vec<Ref<Resource>>,       // store / library links
}
```
- **CRQ1** `[ALWAYS]` `acquired_at.is_some() ⇔ Acquired`; `asset_id.is_some() ⇒ Acquired`

| Transition | From | Effect |
|---|---|---|
| `acquire(asset_id)` | Needed | `acquired_at = now` |
| `mark_not_needed()` | Needed | — |
| `back_to_needed()` | Acquired, NotNeeded | clears `acquired_at` and `asset_id` |

```rust
impl CourseRequirement<Needed> {
    fn try_new(course_id, kind, title, details, required, resources) -> Result<Self, Error>;
    fn try_update(self, kind, title, details, required) -> Result<Self, Error>;
    fn try_acquire(self, asset_id: Option<Ref<Asset>>) -> Result<CourseRequirement<Acquired>, Error>;
    fn try_mark_not_needed(self) -> Result<CourseRequirement<NotNeeded>, Error>;
}
impl<S: Resolved> CourseRequirement<S> { fn try_back_to_needed(self) -> Result<CourseRequirement<Needed>, Error>; }
impl<S> CourseRequirement<S> { fn set_resources(..); }
```

---

### 11. Integrations & Credentials

The shared layer for every external service. Today it serves the Feed module (BigBallsData, Open-Meteo, IMDb); later GitHub, X, Cloudflare, email (IMAP/SMTP), Gmail and online calendars (CalDAV, Google, Microsoft) plug into the same records.

#### 11.1 `Integration`
```rust
enum Provider {
    BigBallsData, OpenMeteo, ImdbUnofficial,              // used now (ImdbUnofficial = OMDb, omdbapi.com)
    GitHub, X, Cloudflare, Email, Gmail,
    GoogleCalendar, MicrosoftCalendar, CalDav,            // planned
    Custom,
}
enum AuthScheme {
    None,
    ApiKeyHeader { header: NonEmptyString },   // BigBallsData: x-api-key
    ApiKeyQuery { param: NonEmptyString },     // OMDb: ?apikey=
    Bearer, Basic, OAuth2, AwsSigV4,
}

struct Integration {
    meta: Meta,
    provider: Provider,
    name: NonEmptyString,                  // e.g. "BigBallsData Soccer"; one provider may have several
                                           // integrations when its keys are scoped (one per sport)
    base_url: Url,
    auth: AuthScheme,
    enabled: bool,                         // a disabled integration never makes calls
    quota: Option<Quota>,                  // limits from the provider's plan, for budgeting and alerts
    notes: Option<Markdown>,
}
struct Quota { per_day: Option<u32>, per_minute: Option<u32>, plan: Option<NonEmptyString>, monthly_cost: Option<Money> }
```
- **IG1** `[ALWAYS]` `name.to_lowercase()` is UNIQUE
- **IG2** `[ALWAYS]` `auth != None ⇒` the integration has at least one Live, non-revoked Credential before it can be enabled
- **IG3** `[GUARD any call]` `enabled`, a usable credential exists (when `auth != None`), and the local rate limiter allows it (see 11.3)

#### 11.2 `Credential`
```rust
enum CredentialKind {
    ApiKey,                                                 // BigBallsData, Cloudflare API token
    BearerToken,                                            // GitHub PAT
    Basic { username: NonEmptyString },                     // CalDAV, app passwords
    MailServer { imap: HostPort, smtp: HostPort, username: NonEmptyString }, // generic email
    OAuth2 { client_id: NonEmptyString, scopes: Vec<NonEmptyString>,
             access_expires_at: Option<Timestamp> },        // Gmail, Google/Microsoft calendar, X
    AwsKeys { access_key_id: NonEmptyString, region: NonEmptyString }, // for AWS-signed APIs later
}
enum CredentialStatus { Active, Expired, Revoked }

struct Credential<S: CredentialState> {
    meta: Meta,
    integration_id: Ref<Integration>,
    label: NonEmptyString,                 // e.g. "personal PAT, read-only"
    kind: CredentialKind,                  // non-secret parts, readable
    secret: EncryptedSecret,               // key / token / password / refresh token / AWS secret
    fingerprint: NonEmptyString,           // "…" + last 4 characters (fewer for secrets under 12 chars), for recognising it in lists
    is_default: bool,                      // CD3: the Active credential calls use; the first one added becomes it
    status: CredentialStatus,
    expires_at: Option<Timestamp>,         // provider-side expiry, if known
    rotated_at: Option<Timestamp>,
    revoked_at: Option<Timestamp>,
    last_used_at: Option<Timestamp>,
    last_verified_at: Option<Timestamp>,   // last successful `test()`
}

struct EncryptedSecret {                   // stored as BLOB columns
    ciphertext: Vec<u8>,
    nonce: [u8; 24],
    key_version: u16,                      // which data key encrypted it
}
```
**Encryption at rest**
- Each secret is encrypted with **XChaCha20-Poly1305**, using a random nonce per secret, under a 256-bit **data key**.
- The data key is itself stored encrypted ("wrapped") by a key derived from the **login password** with Argon2id, and also by the recovery key and each recovery code (13.1, AU7). The OS keychain is an optional convenience, off by default (Q-005).
- Changing the password re-wraps the data key only. Rotating the data key re-encrypts every secret and bumps `key_version`.
- Decrypted values live only in memory, in `secrecy::SecretString` (zeroized on drop). They are never written to logs, the change log, DuckDB, crash reports or the clipboard (except through an explicit "copy" action that clears the clipboard after 30 s).

**Constraints**
- **CD1** `[ALWAYS]` `revoked_at.is_some() ⇔ Revoked`
- **CD2** `[ALWAYS]` `kind` is compatible with the integration's `auth` (e.g. `AwsKeys` only with `AwsSigV4`; `ApiKey` with `ApiKeyHeader` or `ApiKeyQuery`)
- **CD3** `[ALWAYS]` at most one **Active** credential per integration is the default; the others are kept for rotation. Revoking the default promotes the newest other Active one; with none left, an integration that needs auth is disabled (IG2).
- **CD4** `[ALWAYS]` the change log records credential actions (create, rotate, revoke, test) with the **fingerprint only**, never the secret
- **CD5** purging a credential overwrites its ciphertext before deleting the row (`secure_delete` pragma on the credentials table)
- **Derived:** `Active` with `expires_at <= now` shows as `Expired` until rotated

| Transition | From | Effect |
|---|---|---|
| `rotate(new_secret)` | Active, Expired | new ciphertext and fingerprint; `rotated_at = now`; status Active |
| `revoke()` | Active, Expired | `revoked_at = now`; never used again |
| `test()` | Active | one cheap call to the provider; sets `last_verified_at` or reports the error |
| `refresh()` (OAuth2) | Active, Expired | uses the refresh token; updates `access_expires_at` |

```rust
impl Credential<Active> {
    fn try_new(integration_id, label, kind, secret: SecretString, expires_at) -> Result<Self, Error>;
    fn try_rotate(self, secret: SecretString) -> Result<Self, Error>;
    fn try_revoke(self) -> Result<Credential<Revoked>, Error>;
    fn test(&self) -> Result<(), Error>;
    fn reveal(&self) -> Result<SecretString, Error>;      // UI copy action only; logged as "revealed"
}
```

#### 11.3 `ApiCall` (usage log and source of truth)
Every outgoing request is logged, successful or not.
```rust
struct ApiCall {
    id: ID,
    at: Timestamp,
    integration_id: Ref<Integration>,
    credential_id: Option<Ref<Credential>>,
    job: NonEmptyString,              // why: "soccer.live_poll", "weather.hourly_refresh", "film.lookup"
    method: NonEmptyString,
    endpoint: NonEmptyString,         // path template, e.g. "/v1/matches/live" (no secrets, no query values that identify you)
    status: Option<u16>,              // None = network error / timeout
    latency_ms: u32,
    response_bytes: u32,
    records_changed: u32,             // how many stored records the response actually updated
    rate_remaining: Option<u32>,      // from provider headers, when given
    error: Option<NonEmptyString>,
}
```
- **AC1** append-only, like the change log; synced to DuckDB. Triggers reject UPDATE and DELETE; only the retention job (AC3) deletes, behind a guard flag. `api_calls` is not written to the change log; a credential's `last_used_at` is logged at most once a day.
- **AC2** Request and response **bodies are not stored**, only the metadata above, so no personal data or secrets end up in the log.
- **AC3** Retention: raw rows are kept 90 days (configurable). Daily rollups per integration, job and endpoint (calls, errors, bytes, records_changed, p50/p95 latency) are kept forever.
- **Rate limiting:** a local token bucket per integration enforces `quota` before the provider does. Errors back off exponentially (1 → 2 → 4 … up to 30 min).

**Source of truth:** every record fetched from outside carries where it came from.
```rust
struct SourceRef {
    integration_id: Ref<Integration>,
    external_id: NonEmptyString,       // the provider's id for this thing
    api_call_id: ID,                   // the call that last changed it
    fetched_at: Timestamp,
}
```

**Usage insights** (for deciding what to cut)
| Insight | Signal |
|---|---|
| Calls per integration / job / endpoint | per day, week, month; share of quota used |
| Wasted calls | calls with `records_changed == 0`, per job (e.g. polling with nothing live) |
| Error rate & latency | per endpoint; failing credentials |
| Cost | `monthly_cost` ÷ useful calls |
| Unused | integrations or credentials with no calls in N days; credentials never verified; data that's fetched but never opened in the UI (from the app's view log) |

#### 11.4 Settings → Integrations pane
A keyboard-driven pane in UserSettings that lists **everything** in one table: integration, provider, status, credential label and fingerprint (secret always masked), expiry, last used, calls today / quota, error rate.
- Actions: add integration, add / rotate / revoke / test credential, enable / disable, edit quota, reveal-and-copy (with confirmation).
- Integrations needing attention sort to the top: expired, failing, near quota, or unused for 30+ days.

#### 11.5 `FetchJob` (scheduler)
```rust
enum JobTrigger {
    Every(Span),                                    // fixed interval
    Daily(Time),                                    // once a day at a local time
    Relative { to: JobAnchor, offset: Span, repeat: Option<Span>, until: Span }, // around match kickoffs etc.
}
struct FetchJob {
    meta: Meta,
    name: NonEmptyString,                           // matches ApiCall.job
    integration_id: Ref<Integration>,
    module: Module,                                 // the module it feeds; paused with it (MD5)
    trigger: JobTrigger,
    enabled: bool,
    next_run_at: Option<Timestamp>,
    last_run_at: Option<Timestamp>,
    last_outcome: Option<NonEmptyString>,
    consecutive_failures: u16,
}
```
- Jobs only run while the app is open. On start, overdue jobs run once (no catch-up storm).
- A job whose integration is disabled or whose credential is missing is skipped and shown in the Integrations pane.

---

### 12. Feeds

Read-mostly data from outside, shown in the app.
- **Fetched records** (matches, sessions, weather, film metadata) are a **cache**. They are updated on refresh, carry a `SourceRef`, and are **not** trashed, archived or written to the change log. Their history lives in `ApiCall` instead.
- **User-curated records** (team lists, watchlist entries, weather locations) are normal records with the full lifecycle.

#### 12.1 Formula 1 (schedule only)
```rust
enum F1SessionKind { Practice1, Practice2, Practice3, SprintQualifying, Sprint, Qualifying, Race }

struct F1Weekend {                    // fetched
    source: SourceRef,
    season: u16,
    round: u8,
    name: NonEmptyString,             // "Monaco Grand Prix"
    circuit: NonEmptyString,
    country: NonEmptyString,
    sessions: Vec<F1Session>,
    status: F1WeekendStatus,          // Scheduled | Cancelled
}
struct F1Session { kind: F1SessionKind, start: Timestamp, end: Option<Timestamp> }
```
- **F1-1** `(season, round)` is UNIQUE; sessions are sorted by `start`, and the Race is the last session
- **Job** `f1.schedule`: Daily. Fetches the current season, and the next season once it's published. Times are stored in UTC and shown in the effective tz.
- BigBallsData's site is inconsistent about F1: it lists it as "coming soon" in one place and as covered in another. If F1 isn't available, the free **Jolpica-F1** API (the Ergast successor, no key needed) is the fallback. Either way the model is the same.

#### 12.2 Soccer

**Fetched records**
```rust
enum TeamKind { Club, National }
enum CompetitionKind { League, Cup, International, Friendly }
enum MatchStatus { Scheduled, Live, HalfTime, FullTime, Postponed, Cancelled, Abandoned }

struct Team { source: SourceRef, name: NonEmptyString, short_name: Option<NonEmptyString>, country: NonEmptyString, kind: TeamKind }
struct Competition { source: SourceRef, name: NonEmptyString, country: Option<NonEmptyString>, kind: CompetitionKind }

struct Match {
    source: SourceRef,
    competition_id: ID,
    season: NonEmptyString,           // "2026/27"
    stage: Option<NonEmptyString>,    // "Matchday 12", "Semi-final", "Final"
    is_final: bool,                   // the deciding match of a cup / knockout competition
    home_team_id: ID,
    away_team_id: ID,
    kickoff: Timestamp,
    venue: Option<NonEmptyString>,
    status: MatchStatus,
    score: Option<Score>,             // { home: u8, away: u8, penalties: Option<(u8, u8)> }
    minute: Option<u8>,
    tracked_by: Vec<TrackingListKind>, // why this match is in the app
    lineups: Option<Lineups>,
}
struct Lineups { home: TeamLineup, away: TeamLineup, fetched_at: Timestamp }
struct TeamLineup { formation: Option<NonEmptyString>, starting: Vec<Player>, bench: Vec<Player> }
struct Player { name: NonEmptyString, number: Option<u8>, position: Option<NonEmptyString> }
```
- **M1** `home_team_id != away_team_id`
- **M2** `score.is_some() ⇔ status ∈ {Live, HalfTime, FullTime, Abandoned}`; `minute.is_some() ⇒ status ∈ {Live, HalfTime}`
- **M3** `lineups.is_some() ⇒` each side has 11 starters (warning only, as data can be partial)
- **M4** `tracked_by` is non-empty; a match no list tracks any more is dropped at the next sync
- **Status flow** (set by the provider; the app only checks that it moves forward): `Scheduled → Live ⇄ HalfTime → FullTime`; `Scheduled → Postponed → Scheduled` (new kickoff); `Scheduled | Postponed → Cancelled`; `Live | HalfTime → Abandoned`. A missed live poll may jump straight from Scheduled/Postponed to any later state (e.g. FullTime from `soccer.results`).

**Tracking lists (user-curated)**
```rust
enum TrackingListKind { Favourite, England, Europe, National }
enum MatchRule {
    AnyListTeam,      // at least one team is on the list
    BothListTeams,    // both teams are on the list
}

struct ScopedCompetition {
    competition: ExternalCompetitionRef,   // provider id + cached name
    rule: MatchRule,
}

struct TrackingList {
    meta: Meta,
    kind: TrackingListKind,                // exactly one list of each kind
    teams: Vec<ExternalTeamRef>,           // provider team id + cached name, verified on add
    competitions: Vec<ScopedCompetition>,  // where the list applies, and how
    include_cup_finals: bool,              // a final of any in-scope competition is always added
}
```

**Current lists**
| List | Teams |
|---|---|
| **Favourite** | Liverpool |
| **England** | Liverpool, Manchester City, Manchester United, Chelsea, Arsenal, Tottenham Hotspur |
| **Europe** | Barcelona, Real Madrid, Atlético Madrid, Bayern Munich, Borussia Dortmund, Paris Saint-Germain, Inter, AC Milan, Juventus, Napoli |
| **National** | Spain, Argentina, France, England, Portugal, Brazil, Morocco, Belgium, Netherlands, Colombia, Germany, Italy, USA |

**Rules per list**
| List | Competition scope | Rule |
|---|---|---|
| **Favourite** | all competitions, **including friendlies** | every Liverpool match |
| **England** | **Premier League** | `AnyListTeam`: every EPL match involving at least one England-list team |
| | **Champions League** | `AnyListTeam`: every UCL match involving at least one England-list team |
| | FA Cup, EFL Cup, Community Shield | `BothListTeams`, plus cup finals |
| **Europe** | **Champions League** | `AnyListTeam`: every UCL match involving at least one Europe-list team |
| | Europa League, Conference League, UEFA Super Cup | `BothListTeams`, plus cup finals |
| | **La Liga, Bundesliga, Serie A, Ligue 1** | `BothListTeams`: domestic league matches between two Europe-list clubs (e.g. Barcelona–Real Madrid, Bayern–Dortmund, Inter–AC Milan, Juventus–Napoli) |
| | Copa del Rey, DFB-Pokal, Coppa Italia, Coupe de France, and their super cups (Supercopa de España, DFL-Supercup, Supercoppa Italiana, Trophée des Champions) | `BothListTeams`, plus cup finals |
| **National** | World Cup, European Championship, Copa América, Nations League, AFCON, and their qualifiers | `BothListTeams`, plus finals |

- **TL1** `[ALWAYS]` exactly one TrackingList per kind; Favourite has exactly 1 team
- **TL2** `[ALWAYS]` **Friendlies are always ignored**, except Favourite-team matches. A match is a friendly when its competition kind is `Friendly` (club friendlies, pre-season tours, international friendlies).
- **TL3** `[ALWAYS]` England and Europe lists hold `Club` teams only; the National list holds `National` teams only. A team may be on both Favourite and England; the match is stored once (TL5).
- **TL4** `[ALWAYS]` no duplicate teams or competitions in a list
- **TL5** a match matched by several lists is stored **once**, with every list in `tracked_by`. The UI shows it under the highest one (Favourite > England > Europe > National).
- **TL6** The Champions League is in scope for **both** the England and Europe lists with `AnyListTeam`. A UCL match is added when either team is on either list; Man City vs Bayern is stored once, tracked by both.
- Domestic league and cup matches of Europe-list clubs count only between **two** Europe-list clubs; domestic cup finals are always added (Q-001). A domestic match between a Europe-list club and an England-list club cannot happen, so the lists never overlap there.
- **TL7** `[GUARD add_team]` **Teams can be added at any time, but only after the provider confirms they exist.** The app searches the provider by name, shows matches (name, country, club or national team), and you pick one. Its provider id is stored. The add is rejected if:
  - the provider returns no team;
  - the kind is wrong for the list (a national team on a club list, or the reverse);
  - the team is already on the list (TL4).
  Free text is never stored as a team.
- **TL8** `[GUARD add_competition]` competitions are verified in the same way before being added to a scope.
- Editing a list re-runs matching over stored fixtures immediately, then queues a `soccer.fixtures` sync for any new team or competition.
- Teams change league over time. A team on the England list that leaves the Premier League stays on the list (cup matches still count), and the UI flags it at the start of a season.

```rust
impl TrackingList {
    fn search_teams(&self, query: NonEmptyString) -> Result<Vec<TeamCandidate>, Error>; // provider lookup, logged in ApiCall
    fn try_add_team(self, candidate: TeamCandidate) -> Result<Self, Error>;             // TL3, TL4, TL7
    fn try_remove_team(self, team: ExternalTeamRef) -> Result<Self, Error>;             // Favourite: replace only, never empty
    fn try_set_favourite(self, candidate: TeamCandidate) -> Result<Self, Error>;        // Favourite list only
    fn search_competitions(&self, query: NonEmptyString) -> Result<Vec<CompetitionCandidate>, Error>;
    fn try_add_competition(self, c: CompetitionCandidate, rule: MatchRule) -> Result<Self, Error>; // TL8
    fn try_remove_competition(self, c: ExternalCompetitionRef) -> Result<Self, Error>;
    fn set_include_cup_finals(self, bool) -> Result<Self, Error>;
}
```

**Fetch jobs**
| Job | Trigger | Call | Notes |
|---|---|---|---|
| `soccer.fixtures` | Daily, plus on list edit | `/v1/matches` for the favourite team, the Premier League and the Champions League (filtered locally by the rules), and each other in-scope competition; next 30 days + last 3 days | adds, updates and drops matches; handles postponements |
| `soccer.lineups` | `Relative { to: Kickoff, offset: −70 min, repeat: 10 min, until: +15 min }` | match details | stops once both lineups are in; lineups are usually published about an hour before kickoff |
| `soccer.live` | while ≥ 1 tracked match is Live / HalfTime (from kickoff − 5 min): every **60 s** | **one** call to `/v1/matches/live`, filtered locally | one call covers all live matches at once; stops 10 min after the last FullTime |
| `soccer.results` | at kickoff + 3 h | match details | final score if the live poll missed it |

Budget check against the free tier (1,000 requests a day, 100 a minute): a match is about 2 h of polling, so about 120 calls a match window regardless of how many matches overlap, plus a few for lineups and fixtures. A busy weekend with three separate kick-off windows is about 400 calls. Live data over WebSocket needs the $299/month Pro plan, so polling is the right choice. BigBallsData's examples show both `Authorization: Bearer` and `x-api-key`; set whichever the docs confirm in `Integration.auth`.

#### 12.3 Films (watchlist and watched)
```rust
struct Film {                         // fetched metadata cache
    source: SourceRef,                // external_id = IMDb id
    imdb_id: NonEmptyString,          // "tt" + digits
    title: NonEmptyString,
    year: Option<u16>,
    runtime_mins: Option<u16>,
    genres: Vec<NonEmptyString>,
    poster: Option<Url>,
    imdb_rating: Option<Decimal>,     // snapshot at fetch time
}

enum FilmEntryStatus { Watchlist, Watched }

struct FilmEntry<S: FilmEntryState> { // user-curated
    meta: Meta,
    imdb_id: NonEmptyString,          // joins to Film
    status: FilmEntryStatus,
    added_at: Timestamp,
    viewings: Vec<Viewing>,           // rewatches allowed
    my_rating: Option<u8>,            // 1..=10, latest opinion
    notes: Option<Markdown>,
    tags: Vec<Ref<Tag>>,
}
struct Viewing { on: Date, rating: Option<u8> }
```
- **FE1** `[ALWAYS]` `imdb_id` matches `^tt\d{7,}$` and is UNIQUE among FilmEntries (one entry per film)
- **FE2** `[ALWAYS]` `status == Watched ⇔ !viewings.is_empty()`; viewings are sorted, with `on <= today`
- **FE3** `[ALWAYS]` ratings are `1..=10`

| Transition | From | Effect |
|---|---|---|
| `add_to_watchlist(imdb_id)` | — | creates the entry and fetches `Film` |
| `log_watched(on, rating)` | Watchlist | first `Viewing`; → Watched |
| `log_watched(on, rating)` | Watched | adds a rewatch |
| `log_watched_directly(imdb_id, on, rating)` | — | for films never on the watchlist |
| `remove_last_viewing()` | Watched | if none remain → Watchlist |

- **Jobs:** `film.lookup` on demand (search and add); `film.refresh` weekly for metadata of Watchlist films only.
- **Provider:** an **unofficial IMDb-data API** with an API key (`CredentialKind::ApiKey`). Records are keyed by IMDb id, so switching provider later only changes the `Integration` and `Credential`, not `Film`. Unofficial providers can change or disappear without notice; the usage log's error rate is the early warning.
- **Insights:** films per month, watchlist size and age, time from adding to watching, rating distribution, rewatches.

#### 12.4 Weather (Open-Meteo, no key)
Needs coordinates, so `Location` gains an optional `coordinates: Option<LatLon>`.
```rust
struct WeatherLocation {              // user-curated
    meta: Meta,
    location_id: Ref<Location>,       // must have coordinates
    is_primary: bool,
}

struct HourlyWeather {                // fetched
    source: SourceRef,
    weather_location_id: ID,
    hour: Timestamp,                  // start of the hour, UTC
    temperature_c: Decimal,
    precipitation_probability: Percent,
    precipitation_mm: Decimal,
    sky: Option<Sky>,                 // from the WMO weather code; None in rows from before it was stored
    apparent_c: Option<Decimal>,      // feels-like
    humidity: Option<Percent>,
    wind_kmh: Option<Decimal>,        // at 10 m
    issued_at: Timestamp,             // the fetch this value came from
}
// WMO code → Sky: 0 Clear · 1–2 PartlyCloudy · 3 Cloudy · 45/48 Fog · 51–55 Drizzle · 56/57/66/67 Sleet
// · 61–65, 80–82 Rain · 71–77, 85/86 Snow · 95–99 Thunderstorm. What falls (PrecipKind: Rain, Snow, Thunder)
// follows from the sky; a row without a sky but with precipitation counts as Rain.
enum Sky { Clear, PartlyCloudy, Cloudy, Fog, Drizzle, Rain, Sleet, Snow, Thunderstorm }
struct SunTimes { source: SourceRef, weather_location_id: ID, date: Date, sunrise: Timestamp, sunset: Timestamp }

enum Intensity { Light, Moderate, Heavy, Violent }   // < 2.5, 2.5–7.6, 7.6–50, > 50 mm/h
struct PrecipitationSpell {           // derived from 15-minute data
    weather_location_id: ID,
    starts_at: Timestamp,
    ends_at: Option<Timestamp>,       // None = continues past the forecast window
    peak_rate_mm_h: Decimal,
    peak_intensity: Intensity,
    forecast: bool,                   // true = predicted; false = the spell has passed
}
```
- **W1** `(weather_location_id, hour)` is UNIQUE; the newest `issued_at` wins on refresh, but values for past hours are **frozen** at the last forecast before the hour. That gives a usable history without a paid historical API.
- **W2** exactly one primary WeatherLocation; `location.coordinates.is_some()`
- **W3** spells don't overlap per location; `starts_at < ends_at`
- **Spell detection:** a spell starts at the first 15-minute step with precipitation above **0.1 mm** and ends at the first step back at or below it. Gaps of 30 minutes or less are merged into one spell. Intensity comes from the peak rate (the 15-minute amount × 4).
- **Jobs**
  - `weather.hourly`: every hour. `hourly=temperature_2m,precipitation_probability,precipitation,weather_code,apparent_temperature,relative_humidity_2m,wind_speed_10m`, `daily=sunrise,sunset`, 7 forecast days, plus 1 past day to fill gaps.
  - `weather.nowcast`: every 15 min. `minutely_15=precipitation` for the next 24 h, then spells are recalculated.
- Real 15-minute data exists only for **North America and Central Europe**; elsewhere Open-Meteo interpolates it from hourly data, so start and stop times are rougher. The UI shows which applies.
- Open-Meteo is free without a key for non-commercial use (`AuthScheme::None`); if you later buy their commercial plan, add an `ApiKey` credential.
- **Optional alerts** (later): "rain starting in ~30 min" or "stops at 15:45", from the next forecast spell.


---

### 13. Account, Authentication & Modes
*(Added with the UI design: the UI needs these records. See `01-ui.md` §9, §15.)*

#### 13.1 `AuthConfig` (singleton)
```rust
struct AuthConfig {
    meta: Meta,
    username: NonEmptyString,
    password_hash: NonEmptyString,          // Argon2id PHC string (m=64 MiB, t=3, p=1 minimum)
    kek_salt: [u8; 16],                     // salt for deriving the key-encryption key from the password
    wrapped_data_key: EncryptedSecret,      // the data key (11.2) wrapped by the password-derived KEK
    totp: Option<TotpConfig>,               // two-factor; None = disabled
    failed_attempts: u16,
    locked_until: Option<Timestamp>,
    password_changed_at: Timestamp,
    auto_lock_after: Option<Span>,          // lock the app after this much idle time; None = never
    recovery_key: KeyEscrow,                // AU8: data key wrapped under the 24-word recovery key
    recovery_key_created_at: Timestamp,
}
struct TotpConfig {
    secret: EncryptedSecret,                // RFC 6238 secret, encrypted with the data key
    digits: u8,                             // 6
    period_secs: u8,                        // 30
    algorithm: TotpAlgorithm,               // Sha1 (authenticator-app compatible)
    recovery_codes: Vec<RecoveryCode>,      // 10 one-time codes, stored as Argon2id hashes
    enabled_at: Timestamp,
    last_used_step: Option<u64>,            // rejects reuse of the same 30 s code
}
struct RecoveryCode { escrow: KeyEscrow, used_at: Option<Timestamp> }
struct KeyEscrow { hash: NonEmptyString /* Argon2id PHC of the recovery secret */, salt: [u8; 16], wrapped: EncryptedSecret /* the data key */ }
```
- **AU1** `[ALWAYS]` exactly one AuthConfig; it cannot be archived, trashed or purged.
- **AU2** `[GUARD unlock]` password verified with Argon2id; if `totp.is_some()`, a valid code for the current step ±1 (or an unused recovery code) is also required. A code whose step `<= last_used_step` is rejected.
- **AU3** `[ALWAYS]` after 5 consecutive failures `locked_until = now + 30 s`, doubling per further failure, up to 15 min. Success resets `failed_attempts`.
- **AU4** Changing the password re-wraps the data key with the new KEK; secrets are not re-encrypted.
- **AU5** Enabling TOTP requires entering one valid code from the authenticator app before it is saved (proves the QR was scanned). Disabling requires password + a code.
- **AU6** Using a recovery code marks it used; the UI warns when ≤ 3 remain.
- **AU7** `[GUARD reset_password]` A forgotten password can be reset two ways, and neither loses a secret: (1) an unused **recovery code** (only exists with 2FA on; marked used, AU6), or (2) the **recovery key**. Each recovery code and the recovery key hold their own copy of the data key, wrapped under `Argon2id(recovery secret, salt)`. Reset attempts count toward the AU3 lockout. A recovery code may also stand in for the authenticator code when changing the password (Q-007).
- **AU8** `[ALWAYS]` The account always has a **recovery key**: 24 BIP-39 words (256 bits) created at setup and shown once. It works with or without 2FA and is not used up. Replacing it (`regenerate_recovery_key`) needs the password plus, with 2FA on, an authenticator or recovery code; the old key stops working. New **recovery codes** can only be generated while logged in, with an authenticator code (not a recovery code).
- **Key hierarchy:** `password --Argon2id(kek_salt)--> KEK --wraps--> data key --encrypts--> credential secrets, TOTP secret`. The recovery key and each recovery code wrap the same data key (AU7). The OS keychain (11.2) becomes an **optional convenience** for remembering the unlocked data key between sessions; it is off by default because the app has a login.
- Local-only threat model: the login protects the app and all encrypted secrets. Non-secret data in the SQLite file is readable by anyone with file access unless full-database encryption (SQLCipher) is enabled — see `QUESTIONS.md` Q-003.

```rust
impl AuthConfig {
    fn setup(username, password: SecretString) -> Result<(Self, DataKey, SecretString /* recovery key, shown once */), Error>;
    fn unlock(&mut self, password: SecretString, code: Option<TotpCode>) -> Result<DataKey, Error>;
    fn change_password(&mut self, old: SecretString, new: SecretString, code: Option<TotpCode>) -> Result<(), Error>;
    fn begin_totp_enrollment(&self, key: &DataKey) -> Result<TotpEnrollment, Error>; // secret + otpauth:// URI for the QR
    fn confirm_totp(&mut self, e: TotpEnrollment, code: TotpCode) -> Result<Vec<SecretString>, Error>; // returns recovery codes once
    fn disable_totp(&mut self, password: SecretString, code: TotpCode) -> Result<(), Error>;
    fn regenerate_recovery_codes(&mut self, key: &DataKey, code: TotpCode) -> Result<Vec<SecretString>, Error>; // logged in + authenticator
    fn reset_password_with_recovery_code(&mut self, code, new: SecretString) -> Result<DataKey, Error>;  // AU7
    fn reset_password_with_recovery_key(&mut self, words: SecretString, new: SecretString) -> Result<DataKey, Error>; // AU7
    fn regenerate_recovery_key(&mut self, password: SecretString, code: Option<Code>) -> Result<SecretString, Error>; // AU8
}
```

#### 13.2 `Mode`
```rust
enum Module { Tasks, Events, Finance, Career, College, Nutrition, Wikis, Checklists, Inventory, Feeds, Account }

struct Mode {
    meta: Meta,
    name: NonEmptyString,                   // Work, Study, Personal, Entertainment, ...
    modules: Vec<Module>,                   // modules enabled in this mode
    pause_jobs_of_disabled: bool,           // default true: FetchJobs of disabled modules don't run
    is_active: bool,
    sort_order: u8,
}
```
- **MD1** `[ALWAYS]` exactly one Active, Live mode has `is_active = true`
- **MD2** `[ALWAYS]` `Account ∈ modules` for every mode (settings, trash and mode switching are always reachable)
- **MD3** `[ALWAYS]` `name.to_lowercase()` is UNIQUE; `modules` has no duplicates
- **MD4** a disabled module is dimmed in the rail and cannot be opened; its records still exist, still count in analytics, and can still be referenced (e.g. a Task linked to a Course while in Work mode).
- **MD5** with `pause_jobs_of_disabled`, FetchJobs whose module is disabled are skipped (logged as `skipped:mode`), which also saves API quota.
- Mode switches are change-log entries, so analytics can report time spent per mode.
- Default modes created on first run:

| Mode | Modules |
|---|---|
| Work | Tasks, Events, Finance, Career, Wikis, Checklists, Inventory, Account |
| Study | Tasks, Events, College, Wikis, Checklists, Account |
| Personal | Tasks, Events, Finance, Nutrition, Wikis, Checklists, Inventory, Feeds, Account |
| Entertainment | Feeds, Wikis, Checklists, Account |

```rust
impl Mode {
    fn try_new(name, modules) -> Result<Self, Error>;
    fn try_update(self, name, modules, pause_jobs_of_disabled) -> Result<Self, Error>;
    fn activate(id: Ref<Mode>) -> Result<(), Error>;   // deactivates the previous one in the same transaction
}
```

#### 13.3 `UiState` (singleton, not logged)
Remembered view state so the app reopens where you left it: active module, per-module sub-view, sort/filter, selected row, bottom/right pane sizes. Stored as JSON in the primary DB; excluded from the change log and analytics.


---

## Recurrence

Recurrence **materialises** records: a `Series` creates one ordinary record per occurrence. Each instance follows its module's normal constraints, transitions and metrics. Nothing reads the pattern at query time.

### What can recur
| Target | Instance | Notes |
|---|---|---|
| Task | `Task<Todo>` | schedule-based or completion-based |
| Event | `Event<Planned>` | |
| CourseSession | `CourseSession<Scheduled>` | instances only within course dates; one series per time slot (MWF lecture, Tuesday lab) |
| Assignment | `Assignment<Pending>` | e.g. weekly problem sets; instances only within course dates; AG5 (weights ≤ 100) is checked for the **whole** series at creation |
| FinanceTransaction | `FinanceTransaction<Planned>` | salary, rent, transfers; subscription billing |
| FinanceBudget | `FinanceBudget` | next period; `rolls_into` is linked automatically when `rollover_unused` |
| ChecklistRun | a Todo **Task** "Run <checklist>" linked to the checklist | the run itself starts when you do it |
| Account review | the next `review_date` | not a Series; `mark_reviewed()` computes the next date from an optional `review_pattern: Option<Repeat>` on the account |

### Types
```rust
enum Repeat {
    EveryNDays(u16),
    Weekly { every_n_weeks: u16, days: Vec<Weekday> },        // non-empty, no duplicates
    MonthlyOnDay { every_n_months: u16, day: u8 },             // 1..=31; clamps to the month's last day
    MonthlyOnWeekday { every_n_months: u16, nth: Nth, day: Weekday }, // Nth = First..Fourth | Last
    Yearly { month: u8, day: u8 },                             // Feb 29 → Feb 28 in other years
    Weekdays,                                                  // Mon–Fri
}
enum SeriesEnd  { Never, Until(Date), Count(u32) }
enum RepeatFrom { Schedule, Completion }        // Completion: Task only

struct Series {
    meta: Meta,
    target: SeriesTarget,       // Task | Event | CourseSession | Assignment | Transaction | Budget | ChecklistRun
    parent_id: Option<ID>,      // Course for sessions/assignments, Subscription for billing, Checklist for runs
    template: Json,             // field values copied into each instance (validated against the target)
    offsets: Offsets,           // per-target relative fields, see below
    pattern: Repeat,
    anchor: DateTime,           // the first occurrence
    tz: Tz,
    end: SeriesEnd,
    mode: RepeatFrom,
    horizon: Span,              // how far ahead to generate (default 3 months)
    generated_until: Date,      // high-water mark: nothing on or before it is ever generated again
    skipped: Vec<Date>,         // occurrences removed one by one (see Deleting a single occurrence)
    stopped_at: Option<Date>,
}

struct Offsets {                // all relative to the occurrence date-time
    duration: Option<Span>,     // Event / CourseSession: end = start + duration
    due: Option<Span>,          // Task: due_date; Assignment: due (opens_at = occurrence)
    available_from: Option<Span>, // Task: negative span, e.g. -2 days
    review: Option<Span>,       // Task: negative span
}

struct SeriesLink {             // embedded on every instance
    series_id: Ref<Series>,     // ON DELETE SET NULL: instances survive a purged series
    occurrence: Date,           // the date this instance was generated for
    detached: bool,             // true once the instance is edited on its own
}
```

### Constraints
- **SE1** `[ALWAYS]` `anchor` matches `pattern`; `Until(d) ⇒ d >= anchor.date()`; `Count(n) ⇒ n >= 1`; `every_n_* >= 1`
- **SE2** `[ALWAYS]` `mode == Completion ⇒ target == Task`
- **SE3** `[ALWAYS]` `(series_id, occurrence)` is UNIQUE across all instances, Live and Trashed
- **SE4** `[ALWAYS]` `skipped` holds only dates that match the pattern, with no duplicates. A date may be skipped ahead of generation (`skip_occurrence`, only for dates `> generated_until`); an already-generated occurrence is removed by trashing or purging its instance instead, and purging records its date here (Q-008).
- **SE5** `[ALWAYS]` `template` and `offsets` produce an instance that satisfies every `[ON_CREATE]` and `[ALWAYS]` rule of the target. This is checked when the series is created and on every `edit_future`.
- **SE6** `[ALWAYS]` CourseSession and Assignment series end on or before `course.end`, and start on or after `course.start`
- **SE7** `[ALWAYS]` Transaction and Budget series: currency, accounts and type are fixed in the template
- **SE8** `[ALWAYS]` `Count(n)` counts generated **and skipped** occurrences, so skipping one never adds an extra at the end

### Generation
```rust
impl Series {
    fn try_new(target, parent_id, template, offsets, pattern, anchor, end, mode, horizon) -> Result<Self, Error>;
    fn generate(&mut self) -> Result<Vec<ID>, Error>;          // creates instances in (generated_until, today + horizon]
    fn extend(&mut self, until: Date) -> Result<Vec<ID>, Error>;
    fn on_instance_finished(&mut self, instance: ID) -> Result<Option<ID>, Error>; // Completion mode: creates the next one
    fn edit_future(&mut self, from: Date, template, offsets, pattern) -> Result<Ref<Series>, Error>;
    fn stop(&mut self, from: Date) -> Result<(), Error>;
}
```
- **G1** Only dates **after** `generated_until` are generated, then `generated_until` moves forward. Dates in `skipped` are never generated.
- **G2** `generate()` runs on app start and after series changes. It is idempotent: running it twice creates nothing new. The app is assumed to be opened at least once every 24 hours, so start-up is the only scheduled run; with the default 3-month horizon, instances are created long before their date (Q-009). An instance generated after its due date (app closed longer than the horizon, or a past date unskipped) is still created, skipping only the `[ON_CREATE]` T3/T5 checks, and shows as overdue.
- **G3** Completion mode: exactly one open instance at a time. Completing or cancelling it generates the next one, at `completed_at.date() + pattern`.
- **G4** Each generated instance is logged as `generate` in the change log, with `series_id` and `occurrence`.

### Deleting a single occurrence (without touching the rest)
Instances are ordinary records, so trashing or purging one only affects that record. The series and every other instance stay as they are.

| Action on one instance | What happens to the instance | What happens to the series |
|---|---|---|
| `trash()` | normal trash; restorable | nothing. Its date is already `<= generated_until`, so G1 never regenerates it. |
| `restore()` | back in place | nothing |
| `purge()` | row deleted (normal **L7** rules) | its `occurrence` date is added to `skipped` in the same DB transaction, so later series edits don't recreate it |
| `skip_occurrence(date)` on the series | for a date **not yet generated** | date added to `skipped`; G1 never creates it |
| `unskip_occurrence(date)` | — | date removed from `skipped`; if `date <= generated_until`, the instance is created now |
| `detach()` (or any single-instance edit) | `detached = true` | future bulk edits leave it alone |

Why `skipped` matters: G1 already stops regeneration in normal use. But `edit_future` (below) re-plans dates, and without `skipped` it could recreate an occurrence the user deliberately deleted.

### Editing and stopping a series
- **`edit_future(from)`** ("this and following"):
  1. The current series ends with `end = Until(from − 1 day)`.
  2. A new series starts at the first matching date `>= from`, with the new template, offsets and pattern. It inherits the `skipped` dates `>= from`.
  3. Each **undetached, Live, untouched** instance on or after `from` (Todo / Planned / Scheduled / Pending, not started or attended) is updated in place if its date still matches the new pattern, or trashed if it doesn't. It moves to the new series, keeping its id and history.
  4. Detached, trashed and already-progressed instances are left exactly as they are.
- **`stop(from)`:** sets `stopped_at = from` and `end = Until(from − 1 day)`, and trashes untouched undetached instances on or after `from`. Earlier instances and all history stay.
- **Trash a series:** stops it from today, then trashes the series record. Restoring the series does **not** restore trashed instances automatically; the UI offers that as a separate step.
- **Purge a series:** instances keep existing as standalone records (`series` becomes `None`) with their history, because each one is a real record of what happened.

### Analytics added
| Insight | Signal / definition |
|---|---|
| Series adherence | done / attended / submitted instances ÷ due instances, per series |
| Streaks | consecutive instances completed on time |
| Skipping | skipped and trashed occurrences per series (deliberate skips vs dropped) |
| Drift | how late recurring tasks are completed, over time |
| Completion cadence | actual interval between completions for completion-based series |

---

## Primary Database (SQLite, Postgres-like)

SQLite is the source of truth, configured to behave as close to Postgres as SQLite allows.

**Connection pragmas (set on every connection):**
```sql
PRAGMA foreign_keys = ON;        -- real FK enforcement (off by default in SQLite)
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 5000;
PRAGMA trusted_schema = OFF;
```

**Table rules:**
- Every table is `STRICT`, so column types are enforced and nothing is silently coerced.
- Every column is `NOT NULL` unless the spec field is an `Option`.
- Every `Ref<T>` is a `FOREIGN KEY`. Required refs use `ON DELETE RESTRICT`, which enforces **L7** in the database. Optional refs use `ON DELETE SET NULL`. `Vec<Ref<T>>` is a join table with `ON DELETE CASCADE`.
- Every `[ALWAYS]` constraint that touches only one row is also written as a `CHECK`, so the database rejects bad rows even if app code has a bug. Constraints across several rows (uniqueness, chains, balances) use `UNIQUE` indexes where possible and are otherwise enforced in the domain layer.
- Uniqueness that includes trashed rows (**L8**) is a plain `UNIQUE` index. Case-insensitive uniqueness uses `UNIQUE (lower(name))`.

**Type mapping (SQLite has no native types for most of these):**

| Spec type | Column type | Encoding | CHECK |
|---|---|---|---|
| `ID` (UUIDv7) | `BLOB` | 16 bytes | `length(id) = 16` |
| `Timestamp` | `INTEGER` | Unix microseconds, UTC | — |
| `Date` | `TEXT` | `YYYY-MM-DD` | `date(x) = x` |
| `DateTime` (civil) | `TEXT` | `YYYY-MM-DDTHH:MM:SS` | `length(x) = 19` |
| `Tz` | `TEXT` | IANA name (`America/Chicago`) | — |
| `Span` | `TEXT` | ISO 8601 duration (jiff's format) | — |
| `Decimal` / `Money.amount` | `TEXT` | canonical decimal string (never `REAL`) | — |
| `CurrencyCode` | `TEXT` | ISO 4217 | `length(x) = 3` |
| enums | `TEXT` | variant name | `x IN ('Todo', 'InProgress', …)` |
| `bool` | `INTEGER` | 0 / 1 | `x IN (0, 1)` |
| `Markdown` / `NonEmptyString` | `TEXT` | trimmed | `length(trim(x)) > 0` |
| `Availability` | `TEXT` | opening-hours expression | — |
| JSON (change log) | `TEXT` | JSON | `json_valid(x)` |

Amounts are stored as `TEXT` decimals rather than integer minor units, so values stay exact and match `rust_decimal`. DuckDB casts them to `DECIMAL(38, 10)` for analytics.

---

## Analytics (DuckDB)

### Storage split
| Store | Role | Contents |
|---|---|---|
| **Primary DB** (SQLite, STRICT) | Source of truth; enforces every constraint in this spec | Current state of all records + the append-only change log |
| **DuckDB** | Read-only analytics | Columnar copy of the change log and record snapshots |

The app never writes to DuckDB directly. All writes go through the domain methods, then into the primary DB, then are synced to DuckDB.

### Change log (the source for history)
Every successful method call writes one row to `change_log` **in the same DB transaction** as the record change, so the log can never miss or invent a change.
```rust
struct ChangeLogEntry {
    seq: u64,                     // monotonically increasing
    at: Timestamp,                // when the app recorded it
    record_type: RecordType,      // Task, Event, FinanceTransaction, ...
    record_id: ID,
    action: NonEmptyString,       // method name: "start", "complete", "update_due_date", "trash", ...
    before: Option<Json>,         // changed fields only
    after: Option<Json>,
    session_id: Option<ID>,       // which app session the action happened in
    effective_tz: Tz,             // the tz in force at `at`, for local time-of-day analysis
}

struct AppSession {               // written to the primary DB, synced like everything else
    id: ID,
    started_at: Timestamp,
    ended_at: Option<Timestamp>,  // set on clean exit; otherwise closed by the last change-log entry
    surface: SessionSurface,      // Terminal | DesktopWindow
}
```
- **CH1** `[ALWAYS]` append-only: rows are never updated. Rows are deleted only by **CH3**.
- **CH2** `[ALWAYS]` `seq` and `at` never decrease.
- **CH3** `purge()` deletes the record's change-log rows in the same transaction. Delete means gone from the database entirely, including history and analytics after the next sync.
- **CH4** `trash()` and `archive()` are ordinary log entries. Trashed and archived records stay in analytics, and queries filter them per query.

### Sync to DuckDB
- **Incremental:** copy `change_log` rows with `seq > last_synced_seq`, plus a fresh snapshot of the records they touched. Run on app start, after writes (debounced), or on demand before a query.
- **Purges:** sync a `purged(record_type, record_id)` tombstone list. DuckDB deletes those rows, then the tombstone is dropped.
- **Simplest alternative:** DuckDB's `sqlite` extension can `ATTACH` the primary SQLite file read-only and query it directly, with no copy. Start with this and switch to incremental copies only if queries get slow.

### What the log makes possible
Because every action is logged, any metric below can be computed for **any window** since `app_started_at`, as the data stood **at that time**.

### Tracked signals and insights catalogue

Each row is something a person could use later to understand and improve how they work. Every signal comes from the change log, record snapshots, or `AppSession`. No signal needs extra input beyond the actions the user already takes.

#### Tasks: planning, execution, follow-through
| Insight | Signal / definition |
|---|---|
| On-time completion | `completion_rate(...)` (see Tasks) |
| Lead time | `completed_at − created_at` |
| Cycle time | `completed_at − started_at` |
| Start delay (procrastination) | `started_at − created_at`; share of the allotted time (`created_at` → `due_at`) used before starting |
| Last-minute finishing | share of tasks completed in the final 10% / 24h before `due_at` |
| Overdue | count and duration past `due_at` of open tasks; how late Done tasks were |
| Due-date slipping | number of due-date changes per task, total slip (`due_date − original_due_date`), share of tasks ever moved |
| Estimation accuracy | `cycle_time / estimate` per task, average and trend; tags that are under- and over-estimated |
| Blocked time | time spent in Waiting, by `waiting_on` reason; time spent waiting on unfinished `depends_on` |
| Work in progress | number of InProgress + Waiting tasks over time (high WIP vs completion rate) |
| Abandonment | cancel rate; cancels after starting vs before; time from creation to cancel |
| Rework | reopen chains (`reopened_from`) and their length; tags with the most reopening |
| Review discipline | reviews done by `review_date` vs late vs skipped |
| Planning horizon | `due_at − created_at` distribution (how far ahead you plan) |
| Overplanning | tasks created vs completed per week (backlog growth) |
| Churn | edits per task after creation (title, description, dates) |
| When you work | completions and starts by local hour and weekday; share inside vs outside `active_hours` |
| Throughput | Done per day / week / month, by tag |

#### Events: time commitments and reliability
| Insight | Signal / definition |
|---|---|
| Attendance | attended / (attended + missed), by tag |
| Last-minute cancelling | `start_at − cancelled_at` distribution |
| Rescheduling | reschedules per event, and total shift |
| Time committed | hours in attended events per week; share of `active_hours` used by events |
| Fragmentation | number of gaps under 1h between events per day (little room for deep work) |
| Events vs tasks | task completion rate on days with heavy vs light event load |

#### Finance: planning accuracy and habits
| Insight | Signal / definition |
|---|---|
| Spending | by tag, budget, account and period; month-over-month change |
| Budget adherence | `spent / money` per budget; share of budgets overspent; how early in the period they were exceeded |
| Plan accuracy | planned transactions completed vs cancelled; lateness `completed_at − planned_for` |
| Logging lag | `meta.created_at − completed_at` for completed transactions (how quickly spending gets recorded) |
| Mistakes | reversal rate |
| Subscriptions | total monthly cost over time; trials converted vs cancelled; time a subscription stays Paused before cancelling |
| Review discipline | accounts reviewed by `review_date` |
| Net worth | sum of balances on any date |

#### Career: funnel and pace
| Insight | Signal / definition |
|---|---|
| Funnel conversion | share of applications reaching each stage |
| Stage durations | time between each pair of stages (from `status_log`) |
| Research to apply | `ReadyToApply` → `Applied` time; applications sent after `apply_by` |
| Application pace | applications per week; abandoned prospects |
| Response times | employer: applied → first next stage; you: offer → decision vs `response_required_by` |
| What works | conversion by tag, work mode, and compensation band |
| Career timeline | positions and compensation changes over time; gaps between positions |

#### Checklists, nutrition, inventory, wikis
| Insight | Signal / definition |
|---|---|
| Routine completion | runs completed vs abandoned per checklist; which step runs are abandoned at |
| Routine pace | per-step lateness vs `duration_to_next_step`; total run time trend |
| Cooking habit | `log_cooked` frequency; recipes most and least cooked |
| Lending reliability | returns late vs on time, by direction and contact |
| Document hygiene | documents that expired with no follow-up; lead time between expiry and the next document of that kind |
| Knowledge upkeep | wiki edits per month; wikis untouched for N months |

#### College: study habits
| Insight | Signal / definition |
|---|---|
| Class attendance | attended / (attended + missed) sessions, per course and per session kind |
| Assignment start delay | first course task started (or `started_at`) − `opens_at`; share of the open window used before starting |
| Submission timing | `due_at − submitted_at` (how early); late-submission rate; missed rate |
| Due-date slipping | extensions per assignment (`due != original_due`) |
| Workload | hours of sessions + open assignments per week, per course; weeks with clashing due dates |
| Effort vs result | time spent on course tasks vs grade, per assignment and course |
| Preparedness | required materials acquired before the course start vs after |

#### Available-from dates
| Insight | Signal / definition |
|---|---|
| Pickup delay | tasks: `started_at − available_from`; prospects: `applied_at − available_from` |
| Window used | share of the time between `available_from` and the due date / `apply_by` that passed before starting or applying |
| Missed openings | prospects whose `apply_by` passed after they became available without an application |

#### Feeds & integrations
| Insight | Signal / definition |
|---|---|
| Films | watched per month; time from watchlist to watched; watchlist growth vs watching rate |
| Match time | tracked matches per week, by list (how much time football claims) |
| Integration value | see 11.3 usage insights: calls, waste, errors, cost, unused |

#### App usage (meta-productivity)
| Insight | Signal / definition |
|---|---|
| Time in app | session count and length per day; time in app vs tasks completed (is the app helping or just used for planning?) |
| Module focus | share of actions per module over time |
| Planning vs doing | ratio of create/edit actions to start/complete actions per week |
| Consistency | streaks of days with at least one completion; longest gap |

### Implementation notes
- **Raw facts only in SQLite.** Every metric above is a DuckDB view or macro over `change_log`, snapshots and `AppSession`. A new insight is just a new SQL query, with no schema change, and it works on all past data.
- **Daily rollups** (optional, for speed): a DuckDB table such as `daily_task_state(date, open, in_progress, waiting, done, overdue)`, rebuilt incrementally from the log.
- All times are bucketed in `effective_tz`, so "hour of day" means local time even after you move or travel.
- Task metrics are always reported with and without trashed tasks (see Tasks → Trashed tasks). For other modules, trashed and archived records are included by default and can be excluded per query. Purged records disappear entirely (**CH3**).

Queries live in the app as named, parameterised SQL (e.g. `completion_rate(window, baseline, due, within_pct, cancelled_policy)`). The UI only passes parameters.

---

## Changes from v1

| Area | Change |
|---|---|
| Lifecycle | `active` / `deleted_at` → `trashed_at` + purge on every record; `archived_at` is a stash on every record; `updated_at` is no longer optional |
| References | Location, Tag, Contact, Resource have ids; every use is `Ref<T>` |
| Tag | `Tag(Option<String>)` → `Tag { name }`; "no tag" = empty vec |
| Range | `min < max` → `min <= max` |
| Task | `depends_on` is a `Vec`; added `waiting_on`, `original_due_date`, `tz`, `reopened_from`; action times are `Timestamp`; Done/Cancelled are terminal |
| Event | `missed: DateTime` → `attended: bool`; `planned_at` removed; added `tz` |
| Account | added `account_type` (was missing), `opening_transaction_ids`; `institute_id` is an `Option` (Cash) |
| Transaction | `reverses` is an `Option`; added `Cancelled` status, `money_to`, `subscription_id`, `tz`; `planned_at` → `planned_for` |
| Budget | `planned_at` removed; added `rolls_into` |
| Subscription | `active` / `paused_at` → status enum; `budget_id` is an `Option`; added `started_on` |
| Career | strict prospect → application → position chain; prospect statuses `Applied` / `Abandoned`; application status `Declined`; status logs with no skipped stages; `apply_by` is an `Option`; position's `job_application_id` is required and `company_name` is derived; compensation is `Money` with a period; `weekly_hours` is a `Decimal` |
| Checklists | `SequentialList` → `ChecklistStep`; added `ChecklistRun` |
| Inventory | `LentItem` direction; `Document.received` is a `Date`; optional `asset_id` links |
| Settings | `app_started_at`; `temporary_diff_user_settings` interpreted as time-boxed overrides |
| Recurrence | materialised instances from a custom `Series`; `series: Option<SeriesLink>` on every recurring record |
| New | Integrations & Credentials (encrypted), ApiCall usage log, FetchJob scheduler, Feeds (F1, soccer lists, films, weather); `Location.coordinates`; `available_from` on Task and JobProspect; `course_id` / `assignment_id` on Task; College module |

## Decided
- Archive is a `git stash` only: available on every record, no business meaning, archived records still count in history.
- Done and Cancelled tasks are final. "Reopen" creates a new task via `reopen_as_new()` with a new due date.
- Career is a strict chain: prospect → application → position, with no skipped stages.

- `application_form` is a Markdown record of the questions and answers submitted.
- Analytics run on DuckDB, fed from an append-only change log. Purge removes a record's history too.

- Primary DB is SQLite with STRICT tables and Postgres-like settings.
- Analytics track the full signal catalogue; the only new inputs are `estimate`, review actions and `log_cooked`.

- Task metrics are reported with and without trashed tasks. Only tasks trashed while Todo/InProgress/Waiting count, as misses.
- Tasks and job prospects have an optional `available_from` date. A task can't be started, and a prospect can't be applied to, before it.
- Course instructors are always Contact records.
- Assignment grades are an optional percentage.
- College module: courses, sessions, assignments, requirements, syllabus; course work uses linked Tasks.

- Defaults chosen where a question was left open:
  - Assignment grades may go above 100% (extra credit). The course grade is worked out outside the app, so `Course` has no grade field.
  - If a company skips a hiring stage, the stage is still logged, on the same date as the next one, so the chain stays intact.
  - A task trashed after Done or Cancelled counts as a normal task in metrics; only tasks trashed while open count as misses.
  - Restoring a trashed series does not restore its trashed instances automatically; the UI offers it as a separate step.
  - Default recurrence horizon is 3 months; series default to `RepeatFrom::Schedule`.

- External data is a cache with a `SourceRef`; only user-curated feed records get the full lifecycle.
- Secrets: XChaCha20-Poly1305, data key wrapped by a key derived from the login password (Argon2id), plus recovery escrows; never in logs or analytics.
- Every external call is logged in `ApiCall` (metadata only) for usage review and as the source of truth.

- Films use an unofficial IMDb-data API with an API key.
- Champions League matches involving any England-list or Europe-list club are tracked.
- Soccer lists are set (Liverpool favourite; England, Europe and National lists). Friendlies are ignored except Liverpool's. Teams are added only after the provider confirms they exist.

## Open decisions
- Tracked in `QUESTIONS.md`.