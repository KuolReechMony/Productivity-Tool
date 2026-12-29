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
`fri 17:00`, `+2h`, `2026-12-22 17:00`, `12-22`, `+3d`. A short date like `12-22` or `fri`
means the next one for a due date; for the start of a from/to pair (a budget's period, an
event's time) it means the nearest one, and for the end it counts from the start (`12-31`,
`+30d`, `20:00`). A whole range can be typed into the start: `dec`, `this month`,
`12-01..12-31`, `fri 18:00..20:30`. Until you type an end yourself, moving the start moves the
end with it.

### Access
Every window is always available. To keep someone out, lock the app (`L`, or it locks itself
after `auto_lock_after` idle); nothing can be seen until the password is entered again.

### Recurrence
A **series** makes ordinary tasks or events on a pattern (`every 2w mon,wed`, `monthly 1st`,
`weekdays`, …), up to a horizon (3 months by default), each when the app starts. A task series
can instead make the next task when the current one is finished. Editing one occurrence
detaches it from later bulk edits. Skipping or deleting an occurrence keeps it from coming
back. Changing the pattern from a date onwards splits the series in two. The rules and the
generator are built and tested; there is no screen for editing series yet.

## 3. The windows

Windows have fixed keys, like tmux windows: `gn`, `g1` … `g9`, `g0`, `ga`. `[` / `]` switch
between a window's sub-views. Each window's own keys are shown on the status line, and the
window you are in is green in the rail on the right. Every window except Notifications ends
with a **Stats** sub-view (section 3.2). The app opens on Notifications.

| | Window | Sub-views | What it keeps |
|---|---|---|---|
| `gn` | **Notify** | All · Tasks · Events · Money · Career · School · Lists · Items | Section 3.1: everything that needs handling. |
| `g1` | **Tasks** | Open · Today · Done · Cancelled · All | Tasks with a due date, optional available-from and review dates, estimate, tags, places, links, dependencies on other tasks, and a status: Todo → In progress ⇄ Waiting → Done, or Cancelled. A task isn't available before its available-from date, can't start while a dependency is unfinished, and a finished task can be reopened as a new one. Keys: `s` start, `W` wait, `r` resume, `c` complete, `C` cancel, `R` reviewed, `O` reopen, `p` duplicate. |
| `g2` | **Events** | Upcoming · Today · Past · Cancelled | Things at a time and place. Attendance is marked after the end; past events not attended show as missed. `a` attended, `A` unmark, `C` cancel, `r` reinstate, `R` reschedule. |
| `g3` | **Money** | Transactions · Accounts · Budgets · Subscriptions · Institutes | Accounts (checking, savings, credit card, HYSA, HSA, loan, cash) at institutes, with balances computed from completed transactions. Transactions are income, expense or transfer, planned → completed or cancelled. A completed one is corrected by reversing it, not by editing. Budgets for date ranges track spent and remaining. Subscriptions go trial → active ⇄ paused → cancelled, and record payments. Keys: transactions `c` complete, `C` cancel, `r` reinstate, `X` reverse; accounts `R` reviewed, `B` opening balance; subscriptions `$` record payment, `P` pause, `r` resume, `C` cancel, `v` trial → paid. |
| `g4` | **Career** | Prospects · Applications · Positions | A job search: a prospect is researched, made ready, then applied to. That makes an application, which moves through screening, interviewing and offer to accepted (which makes a position), declined, rejected or withdrawn. The full status history is kept. Keys: prospects `R` ready, `b` back to research, `p` apply, `x` abandon, `v` revive; applications `>` next stage, `$` offer, `a` accept, `D` decline, `x` rejected, `W` withdraw, `F` feedback; positions `E` end. |
| `g5` | **School** | Courses · Sessions · Assignments · Requirements | Courses with their sessions (lectures, labs, exams; attendance), assignments (open, overdue, submitted, excused, grades and weights) and requirements (books, software; needed → acquired). An assignment can create a linked task. Keys: sessions `a`/`A`/`C`/`r`; assignments `S` submit, `U` unsubmit, `x`/`X` excuse/unexcuse, `+` extend, `%` grade, `t` make task; requirements `A` acquired, `N` not needed, `b` back to needed. |
| `g6` | **Food** | Recipes | Ingredients (`200 g flour`, `salt (optional)`) and steps. `+` / `-` scale servings in Details, `c` logs that you cooked it. |
| `g7` | **Wikis** | Pages | Markdown pages, edited in `$EDITOR`, rendered with light styling in Details. |
| `g8` | **Lists** | Templates · Runs | Checklist templates (steps written as `Pack bag \| 10m`, the time until the next step is due) and runs of them. `S` start a run, `Space` check the next step, `U` uncheck, `x` abandon, `r` resume. |
| `g9` | **Items** | Assets · Documents · Lent | Belongings, documents with expiry dates (expiring first), and things lent out or borrowed. `R` returned, `U` undo return. |
| `g0` | **Feeds** | Soccer · Following · F1 · Calendar · Watchlist · Watched · Weather | Section 4. |
| `ga` | **Me** | Profile · Security · Tags · Places · Contacts · Links · Integrations · Trash | Your profile and settings; password, two-factor and recovery (section 5); the shared library of tags, places (with coordinates), contacts and links that every form picks from; data-provider keys; and the trash across all windows. |

### 3.1 Notifications
One list of everything that needs handling, from every window: anything overdue (however
old) and anything due within the next 30 days. Open tasks by due date and review date;
planned events by start (and, for a week after they end, a reminder to mark attendance);
planned transactions, subscription bills and trial ends, account reviews; prospects' apply-by
dates and offers' reply-by dates; pending assignments and upcoming exams; checklist runs'
next steps; expiring documents and lent or borrowed things due back. Overdue items come
first. A whole-day item (a review date, a bill) is "today" all day and overdue from the next.

Nothing is stored: the list is worked out from the records each time, so handling an item
(completing the task, paying the bill) takes it off, and a change that makes it due again
brings it back. Each row is the module's own row, so that module's keys work on it right
there (`s` / `c` on a task, `$` on a subscription, …), `e` edits it and `J` opens it in its
window. The sub-views filter by module. The title shows how many items are left in all, and
the rail shows the same number next to Notify from any window.

### 3.2 Statistics
The last sub-view of every other window. The right pane lists the window's statistics
(scroll with `j` / `k` or the arrows): for example, tasks created, completed, completed on
time and late, average days late; events attended and missed; income, expenses and net per
currency; applications, interviews and offers; sessions attended, assignments on time,
average grade; runs completed; films watched, rain and temperature extremes; changes made and
sessions. The main pane compares the highlighted statistic, or every one picked with
`Space`, across up to three periods set with `p`, as numbers and bars. A period can be
written in any of these forms, and they can be mixed:
`this month; last month`, `jan..jun; jan..today`, `2025; last year`, `last 30d`,
`2026-03`, `2026-01-01..2026-06-30`, `jan..now`. Statistics are computed from the records and
the change history when the view opens.

## 4. Feeds

Feeds are data fetched from outside. They are cached in the database and refreshed by jobs.

| Provider | Feeds | Key |
|---|---|---|
| BigBallsData Soccer | soccer matches and their details | a BigBallsData key for football |
| BigBallsData F1 | the Formula 1 calendar and session results | a BigBallsData key for Formula 1 (keys are per sport) |
| OMDb | film details and title search | free key from omdbapi.com |
| Open-Meteo | weather | none |

Keys are entered in **Me → Integrations** (`K`). They are typed hidden, encrypted with the
data key, tested at once, and shown afterwards only as a fingerprint (`••••a1b2`). Only the
path of each request is logged, never the URL with its key or query.

**Each feed stands alone.** Weather needs no key and nothing from the other feeds; soccer and
F1 each need only their own key. `r` syncs the feed you are looking at; `:sync` syncs every
feed that is set up and skips the rest. Each provider is set up on its own, so trouble with one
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
`:messages` without interrupting you; Me → Integrations shows each job's last outcome. `:feeds check` saves one raw reply per endpoint (never the key) into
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
matches: live and coming ones first, then the finished ones, latest first. `v` cycles all
matches, the favourite's, and the others'.

For the favourite's finished matches the details are fetched 30 minutes after full time (when
the statistics are posted), and again after 2 and 6 hours while the statistics are missing:
the events, team statistics, lineups and missing players. They are stored, so they read the
same offline. The details pane shows the events in one flow, each led by its team's three-letter
code, the home team in the accent colour and the away team in pink:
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
whether it was postponed. `f` shows soccer or F1 only.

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
 IDAZMAHAI                                                             3:MONEY · BUDGETS
┌ list (graph, comparison) ────────────────────────┐┌ Details / Changes ─┐┌ rail ──┐
│ rows with relative line numbers                   ││ the selected record ││ n ! 5  │ ← items left
│ ── edit form (while editing) ──                   ││ or the pending      ││ Notify │
│ ── calendar / list picker (while picking) ──      ││ changes and checks  ││ …      │
│                                                   ││ (Stats: the list)   ││▌3 $    │ ← you are here
└───────────────────────────────────────────────────┘└─────────────────────┘└────────┘
 › command line (all typing happens here)
 NORMAL  [n] new  [e] edit  …  key hints and messages
```

Keys are always shown as a green `[key]` next to what they do. `?` shows them all.

### Moving around
`j` / `k` (with counts: `5j`), `gg` / `G`, `Ctrl-d` / `Ctrl-u`; `/` search; `f` filter; `o`
sort (again: flip), `O` unsort; `zA` show archived; `Enter` details; `y` copy the title;
`L` lock; `:q` quit.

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
`:passwd`, `:lock`, `:sync`, `:feeds check`, `:messages`, `:help`,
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
idazmahai-engine  everything an interface needs and no interface: the workspace (login, lists,
                  search, actions, forms), every module's views, statistics and notifications,
                  paths, config, doctor/backup, feed clients and the sync worker (`feeds/`).
idazmahai-app     the `idazmahai` binary: the terminal UI, only keys and drawing (`tui/`).
xtask             `cargo xtask rule-coverage`.
```
`core` depends on nothing in the workspace; `store` and `vault` depend only on `core`;
`engine` puts them together and knows no key, colour, terminal or window; `app` depends on
`engine`. Another interface is another crate beside `app`; removing the terminal UI is
removing `app`.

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
Stats comparison (`stats.rs`, a side-list view). Icons are names (`icon.rs`) with a plain
character each. Notifications (`modules/notifications.rs`) borrows each module's own rows and
passes actions to that module's view (`View::actions_for`). Each module's statistics are in
`modules/stat_defs.rs`.

Workspace calls run to the end before they return. The slow ones (logging in and anything else
with a password; a film search, a key test, `sync_now` without the worker, `check_feeds`) should
not run on a window's drawing thread.

### The terminal UI
`tui/keymap.rs` is the one place that gives actions keys. `tui/app.rs` wraps a `Workspace`, turns
keys into its calls and collects typed answers; `tui/view.rs` draws a frame from it and nothing
else.

### Feeds
`feeds/http.rs` is the HTTP client (rustls, no C toolchain needed on Windows) behind a trait
with a recorded double for tests; `feeds/call.rs` adds the key and logs the call;
`bbs.rs`, `omdb.rs`, `openmeteo.rs` read the providers' JSON leniently; `jobs.rs` sets up the
integrations, tracking lists and jobs and runs them; `worker.rs` is the background thread.

### Tests
Core tests run the rules with a fake clock; store tests open a fresh database per test and
also insert bad rows with raw SQL to prove the database refuses them; vault tests cover
login, two-factor, recovery and lockout; engine tests drive every module through the workspace,
with actions and values, against recorded provider replies; app tests drive the terminal UI with
key presses. Every rule in `RULES` has a test named `rule_<id>_…`, and
`cargo xtask rule-coverage --strict` fails if one is missing or a test names an unknown id.
