# Idazmahai

An app for tasks, events, money, job search, school, recipes, wikis, checklists,
belongings and live feeds (soccer, F1, films, weather), for Linux and Windows, written in Rust.
Everything is stored locally; secrets are encrypted.

| | |
|---|---|
| `crates/idazmahai-app` | the desktop app, for Linux and Windows |
| `crates/idazmahai-server` | an optional server for a computer of your own: fetches the feeds once for all devices and sends alerts |
| `android` | the phone app and its widgets: notifications, the calendar, sport, weather and films |

- [`docs/INSTALL.md`](docs/INSTALL.md): install the desktop and phone apps, back up before an update,
  update, go back to a backup, uninstall.
- [`docs/SERVER.md`](docs/SERVER.md): host the server, connect the desktop app and the phone, and back
  up, update, move or remove the server.
- [Releases](https://github.com/KuolReechMony/Productivity-Tool/releases): the downloads, with the same
  instructions.

The desktop app, `crates/idazmahai-app`, is built with [gpui](https://www.gpui.rs) on top of
`idazmahai-engine`. It opens the database and `config.toml` of the terminal app it replaces, whose
source is in the history: `git show f339a12^`.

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

`idazmahai uninstall` on Linux, `uninstall.cmd` on Windows: see
[`docs/INSTALL.md`](docs/INSTALL.md#uninstall-the-desktop-app).

## Development

| | Fedora (and other Linux) | Windows 10/11 |
|---|---|---|
| Rust | `rustup` (the repo pins the stable toolchain; edition 2024) | same |
| Libraries for the window | see `.github/workflows/ci.yml` for the Debian and Ubuntu names | none |
| C compiler | `gcc` (SQLite is compiled in) | Visual Studio Build Tools, *Desktop development with C++* |

No database server is needed.

```sh
cargo run -p idazmahai-app -- --data-dir /tmp/try   # with a throwaway database
cargo run -p idazmahai-server -- --data /tmp/server # a throwaway server
cargo doc --workspace --no-deps --open     # API reference; start at idazmahai_engine::workspace
```

The phone app needs JDK 17 or newer and the Android SDK (`ANDROID_HOME`):
`cd android && ./gradlew assembleRelease` makes `android/app/build/outputs/apk/release/app-release.apk`.
Its tests draw every screen and widget to `android/app/build/screens`, and read
`android/app/src/test/resources/state.json`, which is what the server sends. After changing that, renew
it with `UPDATE_PHONE_STATE=1 cargo test -p idazmahai-server --test server`.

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

When a push to `main` passes all of them, GitHub publishes builds for Linux, Windows and Android: the
`rolling` pre-release always holds the newest one, and a new `version` in `Cargo.toml` also gets a
release of its own. To try the release builds of another branch, start the `ci` workflow by hand on
it: nothing is published.

A release page is `.github/release-notes.md` (what is new, so rewrite it for each version), then
`docs/INSTALL.md` and `docs/SERVER.md`. Release pages keep line breaks and can't follow relative links,
so those three files have one line per paragraph and whole addresses.

Conventions the checks rely on:

- A new rule gets an entry in `RULES` (never reuse a retired id), is enforced in the lowest
  layer that can see what it needs, names its id in the error, and gets an accepting and a
  rejecting test named `rule_<id>_…`. Where SQL can express it, add a CHECK, unique index or
  trigger named after the id.
- Schema changes are new files in `crates/idazmahai-store/migrations/`; released migrations are
  never edited, not even a comment (a database refuses to open if one changes). Each one's
  checksum is pinned in `crates/idazmahai-store/tests/all/migrations.rs`: a new migration adds its
  line there (`PRINT_CHECKSUMS=1 cargo test -p idazmahai-store --test all migrations -- --nocapture`).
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
