# Idazmahai

A keyboard-driven terminal app for tasks, events, money, job search, school, recipes, wikis,
checklists, belongings and live feeds (soccer, F1, films, weather), for Linux and Windows,
written in Rust. Everything is stored locally; secrets are encrypted.

[`DESIGN.md`](DESIGN.md) describes what the app does and how the code is organised. The exact
rules live in the code: `idazmahai_core::rules::RULES` lists them, and the tests named
`rule_<id>_…` check them.

## Install

### What you need

| | Fedora (and other Linux) | Windows 10/11 |
|---|---|---|
| Rust | `rustup` (the repo pins the stable toolchain; edition 2024) | same |
| C compiler | `gcc` (SQLite is compiled into the app) | Visual Studio Build Tools, *Desktop development with C++* |
| Git | `git` | Git for Windows |

No database server is needed.

### Fedora

```sh
sudo dnf install git gcc rustup
rustup-init -y && source "$HOME/.cargo/env"
git clone https://github.com/KuolReechMony/Tool.git idazmahai && cd idazmahai
cargo install --path crates/idazmahai-app --locked     # puts `idazmahai` in ~/.cargo/bin
```

### Windows (PowerShell)

```powershell
winget install --id Rustlang.Rustup
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install --id Git.Git
# open a new terminal, then:
git clone https://github.com/KuolReechMony/Tool.git idazmahai; cd idazmahai
cargo install --path crates/idazmahai-app --locked
```

The repository is private: cloning needs access, through `gh auth login`, an SSH key
(`git@github.com:KuolReechMony/Tool.git`) or a personal access token.

### Update

```sh
git pull && cargo install --path crates/idazmahai-app --locked
```

Your data stays where it is, and database migrations run when the new version opens it.
`idazmahai backup` first if you want a snapshot.

## First run

```sh
idazmahai             # creates your account, then opens the app
idazmahai doctor      # where files live, database checks, record counts
idazmahai backup      # snapshot of the database into backups/
```

1. Choose a username and a password (8+ characters).
2. The **24-word recovery key is shown once**: `y` copies it, `s` saves it to a file. Keep it
   safe. If you forget the password, press `Tab` on the login screen and enter it.
3. `?` lists every key. `gn` (Notifications, where the app opens), `g1` … `g0`, `ga` open the
   windows, `[` / `]` switch sub-views (the last one in each window is Stats), `n` new, `e` edit,
   `w` save, `L` locks, `:q` quits.

### Feeds

Feeds are window `g0`; each feed works on its own. Keys go in **Me → Integrations**
(`ga`, `]` to Integrations, `K` on the provider):

| Provider | For | Key |
|---|---|---|
| BigBallsData Soccer | soccer | a BigBallsData key for football (`bbs_…`) |
| BigBallsData F1 | F1 | a BigBallsData key for Formula 1 (`bbs_…`) |
| OMDb | film details, title search | free, from omdbapi.com (activate it from the e-mail) |
| Open-Meteo | weather | none |

- **Soccer:** the teams are built in (see Feeds → Following); `r` syncs, `v` switches between
  all matches, the favourite's and the others'. Enter on a finished favourite match shows
  its goals, statistics, lineups and missing players, also offline.
- **F1:** `r` syncs the calendar; each weekend's details show its session results.
- **Weather:** Me → Places: add a place with coordinates (`52.52, 13.405`), press `W` on it,
  then `r` in Feeds → Weather. `h` / `l` change the day, `t` switches °C/°F.
- **Films:** Watchlist → `n`: an IMDb id or imdb.com link works without a key; a title needs OMDb.
- **Calendar:** every upcoming tracked match and F1 session, by day.

If a feed looks empty or wrong, run `:feeds check`. It saves the raw provider replies, without
your key, to `feeds-check/` in the data folder.

## Configuration

`config.toml` in the config folder; every key is optional:

```toml
[ui]
line_numbers = "relative"   # relative | absolute | off
editor = ""                 # default: $VISUAL, $EDITOR, nvim, then vi (notepad on Windows)
nerd_font = "auto"          # auto (on except the Linux console) | true | false

[security]
auto_lock_after = "15m"     # "0" = never

[data]
dir = ""                    # move the data folder
backups_keep = 14
```

The data folder is, in order: `--data-dir DIR`, `IDAZMAHAI_DATA_DIR`, `[data] dir`, the default.

| What | Linux | Windows |
|---|---|---|
| Database `idazmahai.db`, `backups/` | `~/.local/share/idazmahai/` | `%APPDATA%\idazmahai\data\` |
| `config.toml` | `~/.config/idazmahai/` | `%APPDATA%\idazmahai\config\` |
| `$EDITOR` scratch files (deleted after use) | `$XDG_RUNTIME_DIR/idazmahai/` | `%TEMP%\idazmahai\` |

Task titles, notes and amounts are not encrypted (only secrets are): keep your home folder on
an encrypted disk.

## Uninstall

```sh
idazmahai backup                                   # optional: then copy the newest backup elsewhere
cargo uninstall idazmahai-app
rm -rf ~/.local/share/idazmahai ~/.config/idazmahai # permanent: your data and stored keys
```

Windows: `cargo uninstall idazmahai-app`, then `Remove-Item -Recurse -Force "$env:APPDATA\idazmahai"`.
Remove the source with `cargo clean` and by deleting the clone.

## Development

```sh
cargo build --workspace
cargo run --release -p idazmahai-app -- --data-dir /tmp/idazmahai-try   # keeps your real data out of it
cargo doc --workspace --no-deps --open                                  # API reference
```

Checks (CI runs the same on Linux and Windows; all must pass before anything lands on `main`):

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo xtask rule-coverage --strict        # every rule in RULES has a rule_<id>_… test
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo deny check                          # licences and advisories
```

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
- All writes go through `Store::write`, which writes the change log in the same transaction.
- Secrets never reach logs, the change log or the API call log.
- Every public item has a `///` comment (missing docs fail the build).

### Branches

| | `main` | `experimental` |
|---|---|---|
| For | the version you use every day | trying things |
| Rule | builds and passes every check | may be broken |

Run `experimental` with its own data folder, since a newer build may migrate the database
beyond what `main` can open:

```sh
git worktree add ../idazmahai-experimental experimental     # both branches side by side
cd ../idazmahai-experimental
cargo run --release -p idazmahai-app -- --data-dir ~/idazmahai-experimental
```

Keep an experiment: on `main`, `git merge experimental` (or `git cherry-pick <commit>`), run
the checks, push. Catch up: on `experimental`, `git merge main`. Start over:
`git switch experimental && git reset --hard main && git push --force-with-lease`.

License: MIT.
