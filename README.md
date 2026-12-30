# Idazmahai

An app for tasks, events, money, job search, school, recipes, wikis, checklists,
belongings and live feeds (soccer, F1, films, weather), for Linux and Windows, written in Rust.
Everything is stored locally; secrets are encrypted.

| | |
|---|---|
| `crates/idazmahai-app` | the desktop app, for Linux and Windows |
| `crates/idazmahai-server` | an optional server for a computer of your own: fetches the feeds once for all devices and sends alerts |
| `android` | the phone app and its widgets: notifications, the calendar, sport, weather and films |

[`docs/SERVER.md`](docs/SERVER.md) says how to set up the server and the phone.

The desktop app, `crates/idazmahai-app`, is built with [gpui](https://www.gpui.rs) on top of
`idazmahai-engine` and is **still in progress**: every module can be used, but some screens
(statistics, security, app settings) aren't finished. It opens the database and `config.toml` of
the terminal app it replaces, whose source is in the history: `git show f339a12^`.

[`DESIGN.md`](DESIGN.md) describes what the app does and how the code is organised. The exact
rules live in the code: `idazmahai_core::rules::RULES` lists them, and the tests named
`rule_<id>_…` check them.

## Configuration

`config.toml` in the config folder; every key is optional:

```toml
[security]
auto_lock_after = "15m"     # "0" = never

[data]
dir = ""                    # move the data folder
backups_keep = 14

[columns]                   # what each table shows; the app writes this from a module's Settings
```

A `[ui]` section left by the terminal app is ignored.

`Paths::resolve` picks the data folder: one given at start, else `IDAZMAHAI_DATA_DIR`, else
`[data] dir`, else the default.

| What | Linux | Windows |
|---|---|---|
| Database `idazmahai.db`, `backups/` | `~/.local/share/idazmahai/` | `%APPDATA%\idazmahai\data\` |
| `config.toml` | `~/.config/idazmahai/` | `%APPDATA%\idazmahai\config\` |

Task titles, notes and amounts are not encrypted (only secrets are): keep your home folder on
an encrypted disk.

## Uninstalling

Close the app, then run `idazmahai uninstall` on Linux (`~/.local/bin/idazmahai uninstall` if that
folder isn't in your `PATH`) or `uninstall.cmd` in the app's folder on Windows. It asks whether to
keep or delete your settings and your data (backups included), each on its own; Enter keeps them,
and nothing is removed until you confirm. Only files the app made are deleted, so anything else in
those folders stays. The server and the phone app are separate and aren't touched.

## Development

| | Fedora (and other Linux) | Windows 10/11 |
|---|---|---|
| Rust | `rustup` (the repo pins the stable toolchain; edition 2024) | same |
| Libraries for the window | see `.github/workflows/ci.yml` for the Debian and Ubuntu names | none |
| C compiler | `gcc` (SQLite is compiled in) | Visual Studio Build Tools, *Desktop development with C++* |

No database server is needed.

```sh
cargo run -p idazmahai-app -- --data-dir /tmp/try   # with a throwaway database
cargo doc --workspace --no-deps --open     # API reference; start at idazmahai_engine::workspace
```

Checks. To save minutes, CI runs all of them on Linux for `main` and `experimental`, and only the
tests on Windows, for `main`. So run them here before a push:

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo xtask rule-coverage --strict        # every rule in RULES has a rule_<id>_… test
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo deny check                          # licences and advisories
cd android && ./gradlew testDebugUnitTest lintDebug      # the phone app
```

When a push to `main` passes all of them, GitHub publishes builds for Linux,
Windows and Android: the `rolling`
pre-release always holds the newest one, and a new `version` in `Cargo.toml` (after 0.3.0, the
terminal app's last) also gets a release of its own. To try the release builds of another branch,
start the `ci` workflow by hand on it: nothing is published.

Conventions the checks rely on:

- A new rule gets an entry in `RULES` (never reuse a retired id), is enforced in the lowest
  layer that can see what it needs, names its id in the error, and gets an accepting and a
  rejecting test named `rule_<id>_…`. Where SQL can express it, add a CHECK, unique index or
  trigger named after the id.
- Schema changes are new files in `crates/idazmahai-store/migrations/`; released migrations are
  never edited, not even a comment (a database refuses to open if one changes). Each one's
  checksum is pinned in `crates/idazmahai-store/tests/migrations.rs`: a new migration adds its
  line there (`PRINT_CHECKSUMS=1 cargo test -p idazmahai-store --test migrations -- --nocapture`).
  `sqlx::query!` won't compile until queries match the schema.
- `idazmahai-core` does no I/O and never reads the system clock (use `Clock`).
- Checks, lists, forms and messages belong in `idazmahai-engine`, which never mentions a key or a
  screen; an interface crate only draws and passes on input.
- [`crates/idazmahai-app/README.md`](crates/idazmahai-app/README.md) says how to change a module's
  screens.
- All writes go through `Store::write`, which writes the change log in the same transaction.
- Secrets never reach logs, the change log or the API call log.
- Every public item has a `///` comment (missing docs fail the build).

### Branches

| | `main` | `experimental` |
|---|---|---|
| For | what is ready | trying things |
| Rule | builds and passes every check | may be broken |

Give anything built from `experimental` its own data folder, since a newer build may migrate the
database beyond what `main` can open.

Keep an experiment: on `main`, `git merge experimental` (or `git cherry-pick <commit>`), run
the checks, push. Catch up: on `experimental`, `git merge main`. Start over:
`git switch experimental && git reset --hard main && git push --force-with-lease`.

License: MIT.
