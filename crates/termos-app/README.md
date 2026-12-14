# termos-app

The `termos` binary: everything between the domain/store crates and the terminal.
Install and first-run instructions are in [`INSTALL.md`](../../INSTALL.md).

```sh
cargo run --release -p termos-app                       # open the app
cargo run --release -p termos-app -- --data-dir /tmp/t  # a throwaway data folder
cargo run --release -p termos-app -- doctor             # paths + database checks
cargo run --release -p termos-app -- backup             # VACUUM INTO backups/
```

## Module map

| Module | What it does |
|---|---|
| [`paths`](src/paths.rs) | Data and config folders; `--data-dir` > `TERMOS_DATA_DIR` > `[data] dir` > platform default |
| [`config`](src/config.rs) | `config.toml` (`[ui]`, `[security]`, `[data]`), all keys optional, unknown keys rejected |
| [`clock`](src/clock.rs) | `SystemClock`: system time, system time zone, UUID v7 ids |
| [`input`](src/input.rs) | What users type: `tomorrow 9`, `fri 17:00`, `+2h`, `12-22`, `1h30m`, … |
| [`account`](src/account.rs) | Setup, unlock, password reset and change; **always saves the account record, even on failure** (P-01) |
| [`data`](src/data.rs) | `Db`: the store plus a current-thread runtime; `write(async \|tx\| …)` commits on success |
| [`cli`](src/cli.rs) | `doctor` and `backup` |
| [`tui::app`](src/tui/app.rs) | The UI state machine: screens, keys, prompts, list actions, commands. No terminal I/O |
| [`tui::forms`](src/tui/forms.rs) | Edit sessions: staged field values, dry run through the core `try_*` methods, the save plan |
| [`tui::view`](src/tui/view.rs) | Rendering with ratatui (layout and colours from `design/01-ui.md`) |
| [`tui`](src/tui/mod.rs) | The run loop: raw mode, `$EDITOR` suspension, auto-lock |

## How an edit is saved

1. `e`/`n` opens an `EditSession` holding the loaded record (or nothing, for a new one).
2. Every staged value re-runs `EditSession::plan`: fields are parsed, then the same core
   methods the save will use (`try_update_due_date`, `try_reschedule`, …) run in memory. Parse
   errors and rule violations (with rule IDs) become ✗ checks and block `w`.
3. `w` builds the plan again with the current time and applies it in one `Db::write`
   transaction: one `save_*` call, and so one change-log row, per method.

Transitions (`s`, `c`, `W`, …) are not edits: they load, call one core method and save.

## Tests

`tests/app.rs` drives the state machine with key events against a temp database, a
`FakeClock` and the cheap test KDF, and renders every screen with ratatui's `TestBackend`.
`src/input.rs` has unit tests for the parsers.
