# Idazmahai — design

What the app does and how it is put together. The exact rules each record follows are not
repeated here: they live in the code, listed in `idazmahai_core::rules::RULES` (one entry per
rule, with its id), enforced where they are named, and pinned down by tests named
`rule_<id>_…`. `cargo doc --workspace --no-deps --open` gives the API reference.

## 1. What it is

A keyboard-driven terminal app for the things a person keeps track of: tasks, events, money,
job search, school, recipes, notes, checklists, belongings, and a few live feeds (soccer, F1,
films, weather). Everything is stored locally in one SQLite file, every change is recorded in an
append-only history, and secrets (API keys, the two-factor secret) are encrypted with a key
that only exists while the app is unlocked. It runs on Linux (Fedora is the main target) and
Windows.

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

- **Archived** records are stashed: hidden from lists (shown dimmed with `zA`), unchanged.
- **Trashed** records can be restored from Me → Trash. `d` trashes, and `u` undoes it for 30 s.
- **Purge** (`D` twice in Trash) deletes the record and its history. A record that another
  record still needs can't be trashed or purged; optional links to a purged record are cleared.
- Records link to each other by reference (a task's tags and places, a transaction's account,
  a session's course). New links can only point at Active records.

### Statuses move by actions, not edits
Records with a status (tasks, events, transactions, subscriptions, applications, assignments,
checklist runs, …) change it only through named actions such as *start*, *complete*,
*cancel* or *reverse*, each on its own key. An action is only offered from the states it makes
sense in. In the code each state is its own type, so an action that isn't allowed from a
state doesn't compile. Editing a record (`e`) changes its fields, never its status.

### History
Every successful change writes one row to the **change log** in the same transaction: what
changed (only the changed fields, before and after), when, and in which time zone. The log
is append-only. It never contains secrets (secret fields serialise as `<redacted>`). Purging
a record deletes its rows. The Details pane shows a record's history. The log is the source
for productivity reports such as tasks finished late and how late.

### Time
User-entered times (a due date, an event start) are stored as local date-times with the
record's time zone, so a 9:00 task stays at 9:00 local time across travel and DST changes.
System times (created, completed) are instants. Dates can be typed loosely: `tomorrow 9`,
`fri 17:00`, `+2h`, `2026-12-22 17:00`, `12-22`, `+3d`.

### Modes
A **mode** is a named set of windows. Three are created on first run, and Work is active:

| Mode | Windows |
|---|---|
| Work | Tasks, Events, Money, Career, Wikis, Lists, Items, Me |
| Study | Tasks, Events, School, Wikis, Lists, Me |
| Personal | Tasks, Events, Money, Food, Wikis, Lists, Items, Feeds, Me |

`m` switches mode. Windows outside the active mode are dimmed and can't be opened. Feeds sync
on their own only while the active mode includes Feeds.

### Recurrence
A **series** makes ordinary tasks or events on a pattern (`every 2w mon,wed`, `monthly 1st`,
`weekdays`, …), up to a horizon (3 months by default), each when the app starts. A task series
can instead make the next task when the current one is finished. Editing one occurrence
detaches it from later bulk edits. Skipping or deleting an occurrence keeps it from coming
back. Changing the pattern from a date onwards splits the series in two. The rules and the
generator are built and tested; there is no screen for editing series yet.

## 3. The windows

Windows have fixed numbers, like tmux windows: `g1` … `g9`, `g0`, `ga`. `[` / `]` switch
between a window's sub-views. Each window's own keys are shown on the status line.

| | Window | Sub-views | What it keeps |
|---|---|---|---|
| `g1` | **Tasks** | Open · Today · Done · Cancelled · All | Tasks with a due date, optional available-from and review dates, estimate, tags, places, links, dependencies on other tasks, and a status: Todo → In progress ⇄ Waiting → Done, or Cancelled. A task isn't available before its available-from date, can't start while a dependency is unfinished, and a finished task can be reopened as a new one. Keys: `s` start, `W` wait, `r` resume, `c` complete, `C` cancel, `R` reviewed, `O` reopen, `p` duplicate. |
| `g2` | **Events** | Upcoming · Today · Past · Cancelled | Things at a time and place. Attendance is marked after the end; past events not attended show as missed. `a` attended, `A` unmark, `C` cancel, `r` reinstate, `R` reschedule. |
| `g3` | **Money** | Transactions · Accounts · Budgets · Subscriptions · Institutes | Accounts (checking, savings, credit card, HYSA, HSA, loan, cash) at institutes, with balances computed from completed transactions. Transactions are income, expense or transfer, planned → completed or cancelled. A completed one is corrected by reversing it, not by editing. Budgets for date ranges track spent and remaining. Subscriptions go trial → active ⇄ paused → cancelled, and record payments. Keys: transactions `c` complete, `C` cancel, `r` reinstate, `X` reverse; accounts `R` reviewed, `B` opening balance; subscriptions `$` record payment, `P` pause, `r` resume, `C` cancel, `v` trial → paid. |
| `g4` | **Career** | Prospects · Applications · Positions | A job search: a prospect is researched, made ready, then applied to. That makes an application, which moves through screening, interviewing and offer to accepted (which makes a position), declined, rejected or withdrawn. The full status history is kept. Keys: prospects `R` ready, `b` back to research, `p` apply, `x` abandon, `v` revive; applications `>` next stage, `$` offer, `a` accept, `D` decline, `x` rejected, `W` withdraw, `F` feedback; positions `E` end. |
| `g5` | **School** | Courses · Sessions · Assignments · Requirements | Courses with their sessions (lectures, labs, exams; attendance), assignments (open, overdue, submitted, excused, grades and weights) and requirements (books, software; needed → acquired). An assignment can create a linked task. Keys: sessions `a`/`A`/`C`/`r`; assignments `S` submit, `U` unsubmit, `x`/`X` excuse/unexcuse, `+` extend, `%` grade, `t` make task; requirements `A` acquired, `N` not needed, `b` back to needed. |
| `g6` | **Food** | Recipes | Ingredients (`200 g flour`, `salt (optional)`) and steps. `+` / `-` scale servings in Details, `c` logs that you cooked it. |
| `g7` | **Wikis** | Pages | Markdown pages, edited in `$EDITOR`, rendered with light styling in Details. |
| `g8` | **Lists** | Templates · Runs | Checklist templates (steps written as `Pack bag \| 10m`, the time until the next step is due) and runs of them. `S` start a run, `Space` check the next step, `U` uncheck, `x` abandon, `r` resume. |
| `g9` | **Items** | Assets · Documents · Lent | Belongings, documents with expiry dates (expiring first), and things lent out or borrowed. `R` returned, `U` undo return. |
| `g0` | **Feeds** | Soccer · Following · F1 · Watchlist · Watched · Weather | Section 4. |
| `ga` | **Me** | Profile · Security · Modes · Tags · Places · Contacts · Links · Integrations · Trash | Your profile and settings; password, two-factor and recovery (section 5); modes; the shared library of tags, places (with coordinates), contacts and links that every form picks from; data-provider keys; and the trash across all windows. |

## 4. Feeds

Feeds are data fetched from outside. They are cached in the database and refreshed by jobs.

| Provider | Feeds | Key |
|---|---|---|
| BigBallsData Soccer | soccer matches, teams, competitions | a BigBallsData key for football |
| BigBallsData F1 | the Formula 1 calendar | a BigBallsData key for Formula 1 (keys are per sport) |
| OMDb | film details and title search | free key from omdbapi.com |
| Open-Meteo | weather | none |

Keys are entered in **Me → Integrations** (`K`). They are typed hidden, encrypted with the
data key, tested at once, and shown afterwards only as a fingerprint (`••••a1b2`). Only the
path of each request is logged, never the URL with its key or query.

**Jobs.** Soccer fixtures every 6 h, live scores every 5 min (only while a tracked match is
on or about to start), the F1 calendar daily at 06:00, the weather every hour plus a
15-minute nowcast, missing film details every 6 h. A background thread with its own database
connection runs due jobs every 30 s. `r` (or `:sync`) runs them all at once; `:messages`
shows what each did. `:feeds check` saves one raw reply per endpoint (never the key) into
`feeds-check/` in the data folder, for when a provider's replies don't parse.

**Soccer.** You follow teams and competitions on four lists, in priority order: Favourite,
England, Europe, National. **Following** manages them: `n` add a team, `c` add a
competition with its rule (a match counts if *any* or *both* teams are on the list), `D`
add the default competitions, `x` remove. **Soccer** shows the tracked matches grouped by
list (each match once, under its highest list): live minute, score, competition.

**F1.** The season calendar, one weekend per row with its sessions in local time.

**Films.** A watchlist and a watched list. `n` adds a film by IMDb id, imdb.com link or
(with the OMDb key) title search. `l` logs a viewing with a rating, `-` removes the last one.

**Weather.** For the place marked with `W` in Me → Places (it needs coordinates). One day per
page, today and the next six: `h` / `l` (or `←` / `→`) change the day, `t` switches °C/°F for
the view. The main pane is a graph over the day's hours:

```text
 ━ temp °C   ● max 5.0°   ○ min -1.0°   █ rain mm   ┊ now
   7°                      ⣀⡤⠴⠒⠒●5.0°⣀              ← temperature line, max ● and min ○
                       ⢀⣠⠖⠋⠁         ⠈⠙⠲⣄            (night darker, daylight lighter)
   2°    ⣀⡴⠋⠁   ┊                      ⠙⢦⡀
  5mm           ┊           ▃▃
    0           ┊        ╎  █ϟ █ϟ ╎                 ← rain bars with rain / snow / thunder glyphs
      00   02   04   06   08   10   12   14   16   18   20   22
```

The Details pane stays open. Today's page shows the current temperature in large digits
with the condition and feels-like, the chance and amount of rain this hour, wind, humidity,
high and low, sunrise and sunset, and the next rain spell. Every page says when the forecast
was last updated, and turns yellow when it is more than 3 h old.

## 5. Security

```text
password ──Argon2id──► key-encryption key ──XChaCha20-Poly1305──► wraps the data key
data key ──XChaCha20-Poly1305──► API keys, the two-factor secret
24-word recovery key, recovery codes ──Argon2id──► each wraps its own copy of the data key
```

- **First run** creates the account: a username, a password (8+ characters), and a
  **24-word recovery key** shown once (`y` copies it, `s` saves it to a file you choose).
- **Login** checks the password and, if two-factor is on, a 6-digit authenticator code. After 5
  failures the login locks for 30 s, doubling up to 15 min.
- **Forgot password:** `Tab` on the login screen, then the recovery key, or a recovery code
  when two-factor is on. A reset keeps every stored secret readable.
- **Two-factor** (Me → Security): shown as a QR code drawn in the terminal plus the text secret,
  confirmed with one code, followed by 10 one-time recovery codes.
- Changing the password only re-wraps the data key. New recovery codes need you to be logged in
  and to give an authenticator code.
- The app locks itself after `auto_lock_after` idle (15 min by default), and `L` locks it
  now. Decrypted keys are wiped from memory on lock.
- Records other than secrets (task titles, notes, amounts) are **not** encrypted. Keep the
  home folder on an encrypted disk (LUKS on Linux, BitLocker on Windows).

## 6. Using it

### Screen
```text
 IDAZMAHAI  [WORK]                                                     3:MONEY · BUDGETS
┌ list (or graph) ─────────────────────────────────┐┌ Details / Changes ─┐┌ rail ─┐
│ rows with relative line numbers                   ││ the selected record ││ 1 ✓   │
│ ── edit form (while editing) ──                   ││ or the pending      ││ Tasks │
│ ── calendar / list picker (while picking) ──      ││ changes and checks  ││ …     │
└───────────────────────────────────────────────────┘└─────────────────────┘└───────┘
 › command line (all typing happens here)
 NORMAL  [n] new  [e] edit  …  key hints and messages
```

Keys are always shown as a green `[key]` next to what they do. `?` shows them all.

### Moving around
`j` / `k` (with counts: `5j`), `gg` / `G`, `Ctrl-d` / `Ctrl-u`; `/` search; `f` filter; `o`
sort (again: flip), `O` unsort; `zA` show archived; `Enter` details; `y` copy the title;
`m` mode; `L` lock; `:q` quit.

### Editing
`n` new, `e` edit. In the form, `j` / `k` choose a field and `Enter` types a value in the
command line; dates, lists and choices also open a picker (arrow keys, `Space` to toggle,
`PgUp`/`PgDn` month, `Shift`+arrows for the time). `E` opens long text in `$EDITOR`, `x`
clears a field, `u` / `U` undo, `w` saves, `q` discards. Every field shows ✓ or ✗ with what is
wrong in plain words, checked by running the real save as a dry run, and nothing is
saved while any ✗ remains.

### Confirming
Only purging and throwing away unsaved changes ask, by **pressing the same key again**:
`D` `D` purges, `q` `q` discards. `Esc` or any other key cancels. Everything else can be undone.

### Commands
`:w`, `:wq`, `:q`, `:q!`, `:new <module>`, `:trash`, `:archive`, `:unarchive`, `:restore`,
`:mode <name>`, `:passwd`, `:lock`, `:sync`, `:feeds check`, `:messages`, `:help`,
`:set nu|rnu|nonu`.

### Outside the TUI
`idazmahai doctor` prints where files are, checks the database (integrity, foreign keys,
migrations) and counts records. `idazmahai backup` writes a consistent snapshot to
`backups/`, keeping the newest `backups_keep`.

## 7. How the code is built

### Crates
```text
idazmahai-core    records, verified values (Money, Email, Percent, …), status types, every rule
                  that needs only one record, recurrence maths, reports. No I/O, no clock.
idazmahai-store   SQLite: migrations, repositories, rules that need other records, the change
                  log, archive/trash/purge, series generation, list queries.
idazmahai-vault   password and two-factor login, recovery, the key hierarchy, secret encryption.
idazmahai-app     the `idazmahai` binary: paths, config, account service, doctor/backup, feed
                  clients and the sync worker (`feeds/`), and the terminal UI (`tui/`).
xtask             `cargo xtask rule-coverage`.
```
`core` depends on nothing in the workspace; `store` and `vault` depend only on `core`; `app`
puts them together.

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
The UI calls the store through a small synchronous wrapper (`data::Db`).

### Database
One SQLite file in WAL mode, with foreign keys, `secure_delete` and STRICT tables. Migrations
in `crates/idazmahai-store/migrations/` run when the database opens; never edit one that has
been released, add a new one. The store's `build.rs` builds a scratch database from them, so
every `sqlx::query!` is checked against the schema at compile time. Lifecycle (trash, restore,
purge) works for any table from its foreign keys: `RESTRICT` is a required link, `SET NULL`
an optional one, `CASCADE` a list entry.

### The UI
`tui/app.rs` holds the state and handles keys; `tui/view.rs` draws a frame from it and
nothing else. Each sub-view is a `View` (`tui/modules/*.rs`): its columns, how it loads
rows, its keys and actions, and its forms. A form (`tui/form.rs`) is a list of fields plus a
plan that replays the edit as domain calls; the same plan is run as a dry run for the ✓/✗
checks and for real on save. A paged view (weather) draws its own picture through `View::canvas`.

### Feeds
`feeds/http.rs` is the HTTP client (rustls, no C toolchain needed on Windows) behind a trait
with a recorded double for tests; `feeds/call.rs` adds the key and logs the call;
`bbs.rs`, `omdb.rs`, `openmeteo.rs` read the providers' JSON leniently; `jobs.rs` sets up the
integrations, tracking lists and jobs and runs them; `worker.rs` is the background thread.

### Tests
Core tests run the rules with a fake clock; store tests open a fresh database per test and
also insert bad rows with raw SQL to prove the database refuses them; vault tests cover
login, two-factor, recovery and lockout; app tests drive the whole TUI with key presses
against recorded provider replies. Every rule in `RULES` has a test named `rule_<id>_…`, and
`cargo xtask rule-coverage --strict` fails if one is missing or a test names an unknown id.
