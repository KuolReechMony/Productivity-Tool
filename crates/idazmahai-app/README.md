# idazmahai-app

The `idazmahai` binary: everything between the domain/store crates and the terminal.
Install and first-run instructions are in [`INSTALL.md`](../../INSTALL.md).

```sh
cargo run --release -p idazmahai-app                       # open the app
cargo run --release -p idazmahai-app -- --data-dir /tmp/t  # a throwaway data folder
cargo run --release -p idazmahai-app -- doctor             # paths + database checks
cargo run --release -p idazmahai-app -- backup             # VACUUM INTO backups/
```

## Module map

| Module | What it does |
|---|---|
| [`paths`](src/paths.rs) | Data and config folders; `--data-dir` > `IDAZMAHAI_DATA_DIR` > `[data] dir` > platform default; moves an install from before the rename (D26) |
| [`config`](src/config.rs) | `config.toml` (`[ui]`, `[security]`, `[data]`), all keys optional, unknown keys rejected |
| [`clock`](src/clock.rs) | `SystemClock`: system time, system time zone, UUID v7 ids |
| [`input`](src/input.rs) | What users type: `tomorrow 9`, `fri 17:00`, `+2h`, `12-22`, `1h30m`, … |
| [`account`](src/account.rs) | Setup, unlock, password reset and change, two-factor; **always saves the account record, even on failure** (P-01) |
| [`secure`](src/secure.rs) | Getting a recovery secret out: clipboard (+ OSC 52 over SSH), system Save dialog, owner-only file |
| [`data`](src/data.rs) | `Db`: the store plus a current-thread runtime; `read`, `peek`, `write(async \|tx\| …)` (commits on success) |
| [`cli`](src/cli.rs) | `doctor` and `backup` |
| [`feeds`](src/feeds/mod.rs) | Provider clients and sync: `http` (the `Http` trait, `Ureq` with rustls/ring, the `Recorded` test double), `call` (key reveal, auth, `ApiCall` logging — never the key or query), `json` (lenient readers), `bbs` / `openmeteo` / `omdb` (parsing), `jobs` (seeding integrations, lists and jobs; each job; `:feeds check`), `worker` (the `sync` thread) |
| [`tui::app`](src/tui/app.rs) | The UI state machine: screens, keys, prompts, pickers, generic list actions (search, filter, sort, trash, archive, history). No terminal I/O |
| [`tui::screen`](src/tui/screen.rs) | What a module provides: the `View` trait (columns, rows, details, forms, actions) and `ModuleDef` (rail entry) |
| [`tui::form`](src/tui/form.rs) | The form engine: typed fields, the dry-run `plan`, per-field problems in plain words, `save_steps!` |
| [`tui::picker`](src/tui/picker.rs) | Calendar (ratatui `Monthly`) and list / multi-select pickers |
| [`tui::records`](src/tui/records.rs) | Trash / restore / purge / archive by record-type name; typed store methods where a module needs them |
| [`tui::modules`](src/tui/modules/) | One file per window: `tasks`, `events`, `finance` (Money), `career`, `college` (School), `nutrition` (Food), `wikis`, `checklists` (Lists), `inventory` (Items), `feeds` (+ `following`, `weather`), `account` (Me, + `integrations`) |
| [`tui::weather_chart`](src/tui/weather_chart.rs), [`tui::icons`](src/tui/icons.rs) | The weather day graph (a `Canvas` drawn straight into the buffer) and the weather glyphs (Nerd Font or one-cell Unicode) |
| [`tui::view`](src/tui/view.rs), [`tui::style`](src/tui/style.rs) | Rendering with ratatui (layout and colours from `design/01-ui.md`; keys as green `[key]`) |
| [`tui`](src/tui/mod.rs) | The run loop: raw mode, `$EDITOR` suspension, clipboard and Save dialog, auto-lock |

## Adding a screen

Implement `View` for each sub-view (see `modules/wikis.rs` for the smallest example):
`columns`, `load` (records → `Item`s with cells, status and details), optionally `new_form` /
`edit_form` (fields + a `plan` that calls the core methods), `keys` + `act` for transitions and
`answer` for the questions an action asks. Module keys must not reuse global ones
(`j k g G z [ ] : / ? L m o O f e n d u y`, digits).

## How an edit is saved

1. `e`/`n` opens a `Form` holding the loaded record (or nothing, for a new one).
2. Every staged value re-runs the form's `plan`: fields are parsed through `Vals`, then the
   same core methods the save will use (`try_update_due_date`, `try_reschedule`, …) run in
   memory. Parse errors and rule violations are attached to the field they concern (the
   violation's field name, or the form's rule → field table) and shown as ✓/✗ per field in
   plain words; any ✗ blocks `w`.
3. `w` runs the plan again with the current time and executes the returned save function in
   one `Db::write` transaction: one `save_*` call, and so one change-log row, per method.

Transitions (`s`, `c`, `W`, …) are not edits: they load, call one core method and save.

## Tests

`tests/app.rs` (setup, login, recovery, two-factor, pickers, search/sort, trash, modes) and
`tests/modules.rs` (one flow per module: Money balances and reversals, Career prospect →
position, School, Food scaling, Lists runs, Items lending, Feeds films, and every sub-view
rendering) and `tests/feeds.rs` (keys in Integrations never stored in clear, following teams,
soccer / F1 / weather / film sync against recorded provider replies) drive the state machine with key events against a temp database, a `FakeClock`
and the cheap test KDF, rendering with ratatui's `TestBackend`. `src/input.rs` and
`src/tui/picker.rs` have unit tests.
