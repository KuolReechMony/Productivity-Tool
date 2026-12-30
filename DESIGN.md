# Idazmahai — design

What the app does and how it is put together. The exact rules each record follows are not
repeated here: they live in the code, listed in `idazmahai_core::rules::RULES` (one entry per
rule, with its id), enforced where they are named, and pinned down by tests named
`rule_<id>_…`. `cargo doc --workspace --no-deps --open` gives the API reference.

## 1. What it is

An app for the things a person keeps track of: tasks, events, money, job search, school,
recipes, notes, checklists, belongings, and a few live feeds (soccer, F1, films, weather). Everything is stored locally in one SQLite file, every change is
recorded in an append-only history, and secrets (API keys, the two-factor secret) are encrypted with a key
that only exists while the app is unlocked. It runs on Linux (Fedora is the main target) and
Windows.

The interface is a desktop app built with gpui. What follows describes behaviour any interface
gets from the engine; keys and layout are the interface's own (`crates/idazmahai-app/README.md`).

## 2. Ideas that apply everywhere

### Records and their life
Every stored thing is a **record** with an id (UUIDv7, time-ordered), created and updated
times, and a lifecycle state:

```text
          archive              trash
Active ───────────► Archived ─────────► Trashed ──purge──► gone (only a tombstone remains)
  ▲   ◄───────────     │                   │
  │     unarchive      └────── restore ◄───┘   (back to Active or Archived)
  └──────────── trash / restore ──────────────┘
```

- **Archived** records are stashed: hidden from lists unless asked for, unchanged.
- **Trashed** records can be restored from Me → Trash, or by undo for 30 s.
- **Purge** (in Trash, after a confirmation) deletes the record and its history. A record that another
  record still needs can't be trashed or purged; optional links to a purged record are cleared.
- Records link to each other by reference (a task's tags and places, a transaction's account,
  a session's course). New links can only point at Active records.

### Statuses move by actions, not edits
Records with a status (tasks, events, transactions, subscriptions, applications, assignments,
checklist runs, …) change it only through named actions such as *start*, *complete*,
*cancel* or *reverse*. An action is only offered from the states it makes
sense in. In the code each state is its own type, so an action that isn't allowed from a
state doesn't compile. Editing a record changes its fields, never its status.

### History
Every successful change writes one row to the **change log** in the same transaction: what
changed (only the changed fields, before and after), when, and in which time zone. The log
is append-only. It never contains secrets (secret fields serialise as `<redacted>`). Purging
a record deletes its rows. Each record shows its history. The log is the source
for productivity reports such as tasks finished late and how late.

### Time
User-entered times (a due date, an event start) are stored as local date-times with the
record's time zone, so a 9:00 task stays at 9:00 local time across travel and DST changes.
System times (created, completed) are instants. Dates can be typed loosely: `tomorrow 9`,
`fri 17:00`, `+2h`, `2026-12-22 17:00`, `12-22`, `+3d`. A short date like `12-22` or `fri`
means the next one for a due date; for the start of a from/to pair (a budget's period, an
event's time) it means the nearest one, and for the end it counts from the start (`12-31`,
`+30d`, `20:00`). A whole range can be typed into the start: `dec`, `this month`,
`12-01..12-31`, `fri 18:00..20:30`. Until you type an end yourself, moving the start moves the
end with it.

### Access
Every module is always available. To keep someone out, lock the app (or let it lock itself
after `auto_lock_after` idle); an interface shows nothing until the password is entered again.

### Recurrence
A **series** makes ordinary tasks, events, course sessions or assignments on a pattern (`every 2w
mon,wed`, `monthly 1st`, `weekdays`, …), up to a horizon, each when the app is unlocked: tasks a
month ahead, events a year ahead, sessions and assignments up to the end of the course. A task series
can instead make the next task when the current one is finished. Editing one occurrence
detaches it from later bulk edits. Skipping or deleting an occurrence keeps it from coming
back. Changing a series goes for its coming occurrences: a new series takes over from there, untouched
occurrences move with it, and those begun, finished or changed on their own stay.

Tasks and Events each have a **Recurring** sub-view to make, change and stop series and to skip a
date. A course's sessions are set up in the course form, as a weekly schedule; an assignment has a
**Repeats** field.

## 3. The modules

Each module has a few sub-views. Every module except Notifications ends with a **Stats** sub-view
(section 3.2). The app opens on Notifications.

| Module | Sub-views | What it keeps |
|---|---|---|
| **Notify** | All · Tasks · Events · Money · Career · School · Food · Lists · Items | Section 3.1: everything that needs handling. |
| **Tasks** | Open · Today · Done · Cancelled · All · Recurring | Tasks with a due date, optional available-from and review dates, estimate, tags, places, links, dependencies on other tasks, and a status: Todo → In progress ⇄ Waiting → Done, or Cancelled. A task isn't available before its available-from date, can't start while a dependency is unfinished, and a finished task can be reopened as a new one. Actions: start, wait, resume, complete, cancel, reviewed, reopen, duplicate. |
| **Events** | Upcoming · Today · Past · Cancelled · Calendar · Recurring | Things at a time and place. Attendance is marked after the end; past events not attended show as missed. Actions: attended, unmark, cancel, reinstate, reschedule. |
| **Money** | Transactions · Accounts · Budgets · Subscriptions · Institutes | Accounts (checking, savings, credit card, HYSA, HSA, loan, cash) at institutes, with balances computed from completed transactions. Transactions are income, expense or transfer, planned → completed or cancelled. A completed one is corrected by reversing it, not by editing. Budgets for date ranges track spent and remaining. Subscriptions go trial → active ⇄ paused → cancelled, and record payments. Actions: transactions complete, cancel, reinstate, reverse; accounts reviewed, opening balance; subscriptions record payment, pause, resume, cancel, trial → paid. |
| **Career** | Prospects · Applications · Positions | A job search: a prospect is researched, made ready, then applied to. That makes an application, which moves through screening, interviewing and offer to accepted (which makes a position), declined, rejected or withdrawn. The full status history is kept. Actions: prospects ready, back to research, apply, abandon, revive; applications next stage, offer, accept, decline, rejected, withdraw, feedback; positions end. |
| **School** | Courses · Sessions · Assignments · Requirements | Courses with their weekly schedule and its sessions (lectures, discussions, recitations, labs, exams; attendance), assignments (open, overdue, submitted, excused, grades and weights) and requirements (books, software; needed → acquired). An assignment can create a linked task. Actions: sessions attended, unmark, cancel, reinstate; assignments submit, unsubmit, excuse, unexcuse, extend, grade, make task, stop repeating; requirements acquired, not needed, back to needed. |
| **Food** | Recipes · Groceries | Recipes: ingredients (`200 g flour`, `salt (optional)`) and steps. Actions: scale the servings shown, log that you cooked it. Groceries: food you buy ready-made, such as bread, with how much you buy at a time and how many servings that is. Buy records a purchase and asks when it expires; each purchase is at home until it is used up, and what expires first is used first. Actions: buy, used up, undo last purchase, undo used up. |
| **Wikis** | Pages | Markdown pages. |
| **Lists** | Templates · Runs | Checklist templates (steps written as `Pack bag \| 10m`, the time until the next step is due) and runs of them. Actions: start a run, check the next step, uncheck, abandon, resume. |
| **Items** | Assets · Documents · Lent | Belongings, documents with expiry dates (expiring first), and things lent out or borrowed. Actions: returned, undo return. |
| **Feeds** | Soccer · Following · F1 · Calendar · Films · Weather | Section 4. |
| **Me** | Profile · Security · Tags · Places · Contacts · Links · Integrations · Trash | Your profile and settings; password, two-factor and recovery (section 5); the shared library of tags, places (with coordinates), contacts and links that every form picks from; data-provider keys; and the trash across all modules. |

### 3.1 Notifications
One list of everything that needs handling, from every module: anything overdue (however
old) and anything due within the next 30 days. Open tasks by due date and review date;
planned events by start (and, for a week after they end, a reminder to mark attendance);
planned transactions, subscription bills and trial ends, account reviews; prospects' apply-by
dates and offers' reply-by dates; pending assignments and upcoming exams; checklist runs'
next steps; groceries at home that expire; expiring documents and lent or borrowed things due back. Overdue items come
first. A whole-day item (a review date, a bill) is "today" all day and overdue from the next.

Nothing is stored: the list is worked out from the records each time, so handling an item
(completing the task, paying the bill) takes it off, and a change that makes it due again
brings it back. Each row is the module's own row, so that module's actions work on it right
there (complete a task, record a subscription's payment, …), and it can be edited or opened in
its module. The sub-views filter by module. `Workspace::left` is how many items are left in all.

### 3.2 Statistics
The last sub-view of every other module lists the module's statistics: for example, tasks created, completed, completed on
time and late, average days late; events attended and missed; income, expenses and net per
currency; applications, interviews and offers; sessions attended, assignments on time,
average grade; runs completed; films watched, rain and temperature extremes; changes made and
sessions. The selected statistic, or every one picked, is compared over two periods, A and B,
as numbers with a size for bars. The two may differ in length (each then shows its number of
days) and overlap, but can't be the same days. A period is a word or any two dates: `this month`,
`last 30d`, `2025`, `2026-03`, `jan..jun`, `2026-01-01..2026-06-30`.

Both have to suit the statistic: a period can't start before the first record the statistic
counts, or end after today; only Events and Exams also count what is scheduled. A period word is
cut to the days that count, so `this month` stops today. Dates are taken literally: days that
don't suit are blocked in the calendar and refused with the reason. If several statistics are
picked and a period doesn't suit one, that one says why and shows no number. Statistics are computed from the records and
the change history when the view opens.

## 4. Feeds

Feeds are data fetched from outside. They are cached in the database and refreshed by jobs.

| Provider | Feeds | Key |
|---|---|---|
| BigBallsData Soccer | soccer matches and their details | a BigBallsData key for football |
| BigBallsData F1 | the Formula 1 calendar and session results | a BigBallsData key for Formula 1 (keys are per sport) |
| OMDb | film details and title search | free key from omdbapi.com |
| Open-Meteo | weather | none |

Keys are entered in **Me → Integrations**. They are typed hidden, encrypted with the
data key, tested at once, and shown afterwards only as a fingerprint (`••••a1b2`). Only the
path of each request is logged, never the URL with its key or query.

**Each feed stands alone.** Weather needs no key and nothing from the other feeds; soccer and
F1 each need only their own key. One feed can be synced, or every
feed that is set up (the rest are skipped). Each provider is set up on its own, so trouble with one
never keeps another from working.

**Jobs.** Soccer fixtures per team (the favourite hourly, clubs every 12 h, national teams
daily), live scores every 5 min (only while a tracked match is on or about to start; a match
that leaves the live list is read once more for its final score), favourite match details
(below), the F1 calendar daily at 06:00, F1 results (below), the weather every hour plus a
15-minute nowcast, missing film details every 6 h. Jobs that wait for something make no call
until it is due, so the free BigBallsData plan goes a long way; such a run that makes no call
and finds the same as last time isn't written to the job's history, and the job looks again at
the next tick. While the app is unlocked, a background
thread with its own database connection runs due jobs every 30 s. Its results go to
the message history without interrupting you; Me → Integrations shows each job's last outcome.
`Workspace::check_feeds` saves one raw reply per endpoint (never the key) into
`feeds-check/` in the data folder, for when a provider's replies don't parse.

**Soccer.** The teams are built in, on eight lists in priority order: Favourite (Liverpool),
England (Arsenal, Manchester City, Manchester United, Chelsea, Tottenham, Brighton, Newcastle,
Aston Villa, Brentford), Germany (Bayern Munich, Dortmund), Spain (Barcelona, Real Madrid,
Atlético Madrid), Italy (Juventus, Inter, AC Milan, Roma, Napoli, Lazio, Como), France (PSG),
Europe (every club on the lists above) and National (33 national teams). They can't be edited.
Each name is matched to the provider's team by its name or a known other name (`PSG`,
`Man Utd`, `USA`, `Türkiye`), never to a youth, reserve or women's side; a name the provider
doesn't know yet shows as *not found yet* in **Following** and is tried again at the next sync.

A match is kept when:

- the favourite plays it, whatever it is, friendlies included;
- both clubs are on the club lists and it is a league match or a domestic cup final (it goes
  under the country lists of its clubs), or a Champions League match, the final included
  (under Europe);
- both national teams are on the National list and it is an official tournament or a
  qualifier (no friendlies).

Each match is stored once and shown under its highest list. **Soccer** lists this season's
matches: live and coming ones first, then the finished ones, latest first. It can show all
matches, the favourite's, or the others'.

For the favourite's finished matches the details are fetched 30 minutes after full time (when
the statistics are posted), and again after 2 and 6 hours while the statistics are missing:
the events, team statistics, lineups and missing players. They are stored, so they read the
same offline. The details show the events in one flow, each led by its team's three-letter
code, with the two teams told apart by tone:
`45+2'  ARS  Penalty goal  Saka  1–1`. The free plan gives the goals only; cards and
substitutions need a paid plan, and once refused, the app stops asking for them. Other matches
keep their score only.

**F1.** This season's weekends, with the winner of each race. A weekend's details show its
sessions in local time and every result stored for it. Results are fetched once a session is
over and then read from the database: practice, sprint qualifying, sprint and qualifying 10
minutes after they end (again each hour while the reply is empty, up to 4 tries). The race has
two results: the finish order, polled every minute from 1 to 10 minutes after the race, and
the final classification after the stewards, fetched 6 hours after the race and again 3 hours
later in case it changed. A session without an end time is taken to end 1 hour after its start
(2 hours for the race).

**Calendar.** Every upcoming tracked match and F1 session together, by day (`Today`,
`Tomorrow`, `Sat 19 Dec`), with what the provider has confirmed: kickoff or session time (the
live minute and score while a match is on), competition and round, venue or circuit, and
whether it was postponed. It can be filtered to soccer or F1.

**Films.** One list, with a status: *To watch*, or *Watched* once there is a viewing. Films are
added in either status by IMDb id, imdb.com link or (with the OMDb key) title search. A viewing
is logged with a rating, and the last one can be removed; without any the film is to watch again.
The database has always kept both kinds in one table (stored as `Watchlist` and `Watched`), so
films saved by the terminal app need no conversion.

**Weather.** For the place chosen in Me → Places (it needs coordinates). One day per
page, today and the next six, in °C or °F. A page's chart (`charts::DayChart`) has each hour's
temperature, rain and its kind (rain, snow, thunder), the sunrise and sunset, and the time now.
Its details have, for today, the current temperature with the condition and feels-like, the chance
and amount of rain this hour, wind, humidity, high and low, sunrise and sunset, and the next rain
spell. Every page says when the forecast was last updated, with a warning when it is more than
3 h old.

## 5. Security

```text
password ──Argon2id──► key-encryption key ──XChaCha20-Poly1305──► wraps the data key
data key ──XChaCha20-Poly1305──► API keys, the two-factor secret
24-word recovery key, recovery codes ──Argon2id──► each wraps its own copy of the data key
```

- **First run** creates the account: a username, a password (8+ characters), and a
  **24-word recovery key** shown once, to be copied or saved to a file.
- **Login** checks the password and, if two-factor is on, a 6-digit authenticator code. After 5
  failures the login locks for 30 s, doubling up to 15 min.
- **Forgot password:** the recovery key resets it, or a recovery code when two-factor is on. A reset keeps every stored secret readable.
- **Two-factor** (Me → Security): shown as a QR code plus the text secret,
  confirmed with one code, followed by 10 one-time recovery codes.
- **Security** lists only four names: Password, Two-factor, Recovery codes, Recovery key. Opening
  one shows its state and what can be done with it, and closes any other. It closes after 15 s
  without input, on leaving the list and on lock. Nothing there shows a secret.
- The recovery key and codes are never shown again, but can be replaced: the old ones stop working
  at once, and the new ones are shown once. A new key needs the password and, with two-factor on, a
  code.
- Changing the password only re-wraps the data key. New recovery codes need you to be logged in
  and to give an authenticator code.
- The app locks itself after `auto_lock_after` idle (15 min by default), or when
  you lock it. Decrypted keys are wiped from memory on lock.
- Records other than secrets (task titles, notes, amounts) are **not** encrypted. Keep the
  home folder on an encrypted disk (LUKS on Linux, BitLocker on Windows).

## 6. Forms

Every field of a form shows whether it is right and, if not, what is wrong in plain words, checked
by running the real save as a dry run. Nothing is saved while anything is wrong. Fields can be
cleared and undone one by one or all together. Pickers (`picker.rs`: a calendar, and a list that
filters and can create the missing tag, place or contact) stay in step with what is typed.

Date fields know which days they can hold, and the limits move as other fields change: a due date
is ahead, an end is after its start, a completed payment isn't in the future and is inside its
budget's dates. Calendars grey out the other days, and typing one shows the reason.

Only purging and throwing away unsaved changes need a confirmation. Everything else can be undone.

## 7. How the code is built

### Crates
```text
idazmahai-core    records, verified values (Money, Email, Percent, …), status types, every rule
                  that needs only one record, recurrence maths, reports. No I/O, no clock.
idazmahai-store   SQLite: migrations, repositories, rules that need other records, the change
                  log, archive/trash/purge, series generation, list queries.
idazmahai-vault   password and two-factor login, recovery, the key hierarchy, secret encryption.
idazmahai-engine  everything an interface needs and no interface: the workspace (login, lists,
                  search, actions, forms), every module's views, statistics and notifications,
                  paths, config, doctor/backup/uninstall, feed clients and the sync worker (`feeds/`).
idazmahai-app     the desktop app: draws the engine with gpui and passes on what is typed.
idazmahai-server  the server: runs the engine's feeds and alerts on a database of its own and serves
                  them over HTTP (axum) to the desktop app and the phone.
xtask             `cargo xtask rule-coverage`.
```
`core` depends on nothing in the workspace; `store` and `vault` depend only on `core`;
`engine` puts them together and knows no key, colour or window. `app` depends on `engine`
and holds no rule of its own.

### Where a rule is enforced
In the lowest layer that can see everything it needs: in `core` if one record is enough
(checked by the record's constructor and methods); in `store`, inside the write transaction,
if it needs other records; and as a named SQL `CHECK`, unique index or trigger where SQL can
express it, as a backstop. Database errors are mapped back to the rule id by the
constraint's name, so a violation reads the same from every layer.

### The write path
`Store::write()` opens a transaction on the single writer connection. The caller loads the
record, calls the domain method (pure; returns the new value or the rules it broke), and
passes before and after to a `create_*` / `save_*` method. That runs the cross-record rules,
writes the row and one change-log row, and the caller commits. Dropping the transaction
without committing rolls everything back. Reads use a separate pool of read-only connections.
The engine calls the store through a small synchronous wrapper (`data::Db`).

### Database
One SQLite file in WAL mode, with foreign keys, `secure_delete` and STRICT tables. Migrations
in `crates/idazmahai-store/migrations/` run when the database opens; never edit one that has
been released (a test pins their checksums), add a new one. The store's `build.rs` builds a scratch database from them, so
every `sqlx::query!` is checked against the schema at compile time. Lifecycle (trash, restore,
purge) works for any table from its foreign keys: `RESTRICT` is a required link, `SET NULL`
an optional one, `CASCADE` a list entry.

### The engine
`workspace.rs` is the state behind the screens, and the only thing an interface talks to. It
opens locked (`Workspace::access`): `setup`, `unlock`, `recover`, `lock` and the two-factor and
password methods check what was typed and answer in plain words. Unlocked, it holds the current
list (`rows`, `cursor`, `search`, `sort`) and the open `form`. `Workspace::actions` says what the
selected row offers as `Action`s with labels, never keys; `Workspace::run` does one and returns
what it still needs: nothing, an answer to a question (`Next::Ask`, passed to `answer`), or a
guided flow (`Next::Flow`: a password change, two-factor, a confirmed purge). Results and
refusals are in `toast` and `messages`.

Each sub-view is a `View` (`modules/*.rs`): its columns, how it loads rows, its actions and its
forms. A form (`form.rs`) is a list of fields plus a plan that replays the edit as domain calls;
the same plan is run as a dry run for the ✓/✗ checks and for real on save.
`Form::preview(field, text)` runs those checks on text that is still being typed and returns
every broken rule, with its field, without staging anything; `Ask::check` does the same for a
single question. Fields can be made a from/to pair (`Form::range`), which is what
lets the end count from the start and a whole range be typed into the start. A
picture is data (`charts.rs`, from `View::chart`): the weather's day chart (a paged view) and the
Stats comparison (`stats.rs`, a side-list view; `Workspace::set_period`, `check_period` and
`period_day_problem` choose the periods). `Form::limit` and `Ask::limits` say which dates are allowed
(`limits.rs`), and `Form::day_problem` / `Ask::day_problem` answer for one day of a calendar.
`Workspace::peek` opens a row of Security and `peeked` is what to show. Icons are names (`icon.rs`) with a plain
character each. Notifications (`modules/notifications.rs`) borrows each module's own rows and
passes actions to that module's view (`View::actions_for`). Each module's statistics are in
`modules/stat_defs.rs`.

Workspace calls run to the end before they return. The slow ones (logging in and anything else
with a password; a film search, a key test, `sync_now` without the worker, `check_feeds`) should
not run on a window's drawing thread.

### Feeds
`feeds/http.rs` is the HTTP client (rustls, no C toolchain needed on Windows) behind a trait
with a recorded double for tests; `feeds/call.rs` adds the key and logs the call;
`bbs.rs`, `omdb.rs`, `openmeteo.rs` read the providers' JSON leniently; `jobs.rs` sets up the
integrations, tracking lists and jobs and runs them; `worker.rs` is the background thread.

### Server and phone
Everything both sides must agree on is in the engine's `remote/`: `mod.rs` has what the desktop
sends (`Snapshot`: what is due, everything dated, tracked films, places, options) and gets back
(`News`: film changes made on the phone, and alerts), `client.rs` the desktop's side, `phone.rs` what
the phone gets, and `alerts.rs` what is worth an alert. The desktop owns every record; the server keeps
the last snapshot and changes nothing in it but films, which the desktop then does itself.

While connected, the desktop's feed requests go through the server (`client::Through`), which
answers from what it has or asks the provider. If the server can't answer, the desktop asks the
provider itself. The phone keeps a connection open (server-sent events) while it is on screen and is
otherwise woken through Firebase or looks every 15 minutes. `docs/SERVER.md` says how to set it all up.

### Tests
Core tests run the rules with a fake clock; store tests open a fresh database per test and
also insert bad rows with raw SQL to prove the database refuses them; vault tests cover
login, two-factor, recovery and lockout; engine tests drive every module through the workspace,
with actions and values, against recorded provider replies. Every rule in `RULES` has a test named `rule_<id>_…`, and
`cargo xtask rule-coverage --strict` fails if one is missing or a test names an unknown id.
