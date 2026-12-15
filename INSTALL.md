# Installing and uninstalling Idazmahai

> **Status (2026-12-15):** every module has screens: Tasks, Events, Money, Career, School,
> Food, Wikis, Lists, Items, Feeds and Me (account, security, modes, library, trash), plus
> `idazmahai doctor` and `idazmahai backup`. Feeds sync soccer and F1 (BigBallsData), weather
> (Open-Meteo) and film details (OMDb); see "Data providers" below. The app was called TermOS
> up to v0.2: if you installed that, see "Upgrading from TermOS". There are no release packages yet, so you
> install from source (part 1 builds it, part 2 installs and runs it).

## Part 1 — Building from source (works today)

### What you need

| | Fedora (and other Linux) | Windows 10/11 |
|---|---|---|
| Rust | `rustup` with the **stable** toolchain (the repo pins `channel = "stable"` plus `rustfmt` and `clippy`; `rustup` installs them on first build) | same |
| C compiler | `gcc` (SQLite is compiled from source into the build) | **Visual Studio Build Tools** with the *Desktop development with C++* workload |
| Git | `git` | Git for Windows |
| Database server | none: SQLite is bundled | none |

Rust edition 2024 needs Rust 1.85 or newer; `rustup update stable` keeps you current.

### Fedora

```sh
sudo dnf install git gcc rustup
rustup-init -y                      # installs rustup + stable Rust into ~/.cargo and ~/.rustup
source "$HOME/.cargo/env"           # or open a new terminal

git clone https://github.com/KuolReechMony/Tool.git idazmahai
cd idazmahai
cargo build --workspace
cargo test --workspace              # unit, integration and doc tests (a few minutes the first time)
cargo run --release -p idazmahai-app   # try the app without installing it
```

The repository is private: cloning needs a GitHub account with access, signed in through
`gh auth login`, an SSH key (`git clone git@github.com:KuolReechMony/Tool.git`) or a
personal access token.

### Windows (PowerShell)

```powershell
winget install --id Rustlang.Rustup
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install --id Git.Git
# open a new terminal so PATH picks up cargo and git

git clone https://github.com/KuolReechMony/Tool.git idazmahai
cd idazmahai
cargo build --workspace
cargo test --workspace
cargo run --release -p idazmahai-app
```

### Checking the build

```sh
cargo clippy --all-targets -- -D warnings   # what CI runs
cargo xtask rule-coverage                   # which spec rules have tests
cargo doc --workspace --no-deps --open      # API docs in the browser
```

### What the build touches

Everything stays inside the clone and your Rust installation:

- `target/` in the clone: build output, including the scratch SQLite database that the
  store's build script creates so SQL is checked at compile time. It grows to a few GB.
- `~/.cargo/registry` and `~/.cargo/git` (Windows: `%USERPROFILE%\.cargo\…`): downloaded
  crates, shared with any other Rust project.
- Tests create their databases in the system temp folder and delete them when they finish.

The build and tests write nothing to the app's data or config folders, and no keychain
entries are made. (`cargo run -p idazmahai-app` *does* use the real data folder; add
`-- --data-dir /tmp/idazmahai-try` to keep a trial run separate.)

### Uninstalling the source build

```sh
cd idazmahai && cargo clean        # removes target/ (the bulk of the space)
cd .. && rm -rf idazmahai          # removes the clone
```

Windows: `cargo clean`, then delete the `idazmahai` folder.

If Rust was installed only for this project:

```sh
rustup self uninstall           # removes ~/.cargo and ~/.rustup, including the crate cache
sudo dnf remove rustup gcc      # Fedora: only if nothing else needs them
```

Windows: `rustup self uninstall`, then remove *Rustup*, *Visual Studio Build Tools* and *Git*
in **Settings → Apps** if nothing else needs them.

## Part 2 — Installing and running the app

### Install

| Method | Command |
|---|---|
| From source (works today) | `cargo install --path crates/idazmahai-app --locked` (puts `idazmahai` in `~/.cargo/bin`, Windows `%USERPROFILE%\.cargo\bin`) |
| Fedora package | planned: `sudo dnf install ./idazmahai-<version>.x86_64.rpm` |
| Linux tarball / Windows zip | planned: put `idazmahai` / `idazmahai.exe` on your `PATH` |

### First run

```sh
idazmahai                 # creates your account, then opens the app
idazmahai doctor          # where files live, database integrity, record counts
idazmahai backup          # snapshot of the database into the backups folder
idazmahai --help
```

1. Choose a username and a password (8+ characters).
2. The **24-word recovery key is shown once**. Press `y` to copy it, or `s` to save it to a
   file you choose, and keep it somewhere safe; then `Enter`. If you forget the password,
   press `Tab` on the login screen and enter the key to set a new password. (With
   two-factor on, Me → Security, recovery codes are a second way back in.)
3. Press `?` for keys, `:q` to quit, `L` to lock.

Quick tour: windows have fixed numbers like tmux: `g1` Tasks, `g2` Events, `g3` Money,
`g4` Career, `g5` School, `g6` Food, `g7` Wikis, `g8` Lists, `g9` Items, `g0` Feeds, `ga` Me
(account). Modes hide some windows: `m` switches mode (Work, Study, Personal). `n` new, `e`
edit, `Enter` details, `]`/`[` sub-views, `/` search, `d` trash (`u` undoes for 30 s). Keys
are shown as green `[key]` hints at the bottom. In an edit form: `j`/`k` choose a field,
`Enter` type a value (dates like `tomorrow 9`, `fri 17:00`, `+2h`, `2026-12-22 17:00`, or pick
in the calendar with the arrow keys), `E` opens `$EDITOR` for long text, `w` saves, `q`
discards (with pending changes, press `q` again to confirm; `Esc` keeps editing). Each field
shows ✓ or ✗ with what is wrong. Purging from the trash works the same way: `D`, then `D` again.

### Data providers (Feeds)

Feeds are in the Personal mode (`m`, then Personal; `g0`). Keys go in **Me → Integrations**
(`ga`, then `]` to *Integrations*): select the provider and press `K`. You type the key
masked; it is encrypted with your data key, tested at once, and never shown, logged or
written to the change log again (only a fingerprint like `••••a1b2`).

| Provider | For | Key | Where to get it |
|---|---|---|---|
| BigBallsData Soccer | soccer | yes (`bbs_…`, football) | bigballsdata.com dashboard: a key for the football sport |
| BigBallsData F1 | F1 | yes (`bbs_…`, Formula 1) | bigballsdata.com dashboard: a key for the F1 sport |
| OMDb | film details, title search | yes (free) | omdbapi.com → *API Key* (sent by e-mail, activate it from the link) |
| Open-Meteo | weather | no | on by default |

Then:
- **Soccer** (needs the BigBallsData Soccer key): Feeds → `]` *Following*: `n` adds a team (pick the list, type a name, choose),
  `D` adds the default competitions, `r` syncs. Matches appear under *Soccer*.
- **F1:** the season calendar syncs daily once the BigBallsData F1 key is set.
- **Weather** (one day per page: `h`/`l` change day, `t` switches °C/°F): Me → *Places*: add a place with *Coordinates* (e.g. `52.52, 13.405`), then press
  `W` on it. The forecast syncs every hour.
- **Films:** *Watchlist* → `n`: an IMDb id or imdb.com link always works; a title needs the
  OMDb key.

While the app is unlocked in Personal mode it syncs in the background; `r` (or `:sync`) syncs
now. `:messages` shows what each job did. If something looks wrong or empty, run
`:feeds check`: it saves the raw provider replies (never your key) to `feeds-check/` in the
data folder; sending those files makes parsing problems easy to fix.

### Upgrading from TermOS

The first start of `idazmahai` moves `~/.local/share/termos` and `~/.config/termos` (Windows:
`%APPDATA%\termos\…`) to the new folders and renames `termos.db`, if the new folders don't
exist yet. Then remove the old program with `cargo uninstall termos-app`. Your authenticator
entry still works (it may keep showing the old name).

Recommended on Linux: keep your home folder on an encrypted disk (LUKS). The app encrypts
API keys, tokens and passwords itself, but task titles and other records in the database are
not encrypted (decision Q-003).

### Configuration (optional)

`config.toml` in the config folder below; every key is optional:

```toml
[ui]
line_numbers = "relative"   # relative | absolute | off
editor = ""                 # default: $VISUAL, $EDITOR, nvim, then vi (notepad on Windows)

[security]
auto_lock_after = "15m"     # "0" = never

[data]
dir = ""                    # move the data folder
backups_keep = 14           # idazmahai backup keeps this many snapshots
```

The data folder is chosen in this order: `--data-dir DIR`, then `IDAZMAHAI_DATA_DIR`, then
`[data] dir`, then the default below.

### Where the app keeps its files

| What | Linux | Windows |
|---|---|---|
| Database (`idazmahai.db`) and `backups/` | `~/.local/share/idazmahai/` (`$XDG_DATA_HOME/idazmahai`) | `%APPDATA%\idazmahai\data\` |
| Config (`config.toml`) | `~/.config/idazmahai/` (`$XDG_CONFIG_HOME/idazmahai`) | `%APPDATA%\idazmahai\config\` |
| `$EDITOR` scratch files (deleted after use) | `$XDG_RUNTIME_DIR/idazmahai/` | `%TEMP%\idazmahai\` |

`idazmahai doctor` prints the exact paths on your machine.

### Uninstall

1. **Keep a copy if you might want the data later:** `idazmahai backup`, then copy the newest
   file from the backups folder somewhere outside the data folder.
2. **Remove the program:** `cargo uninstall idazmahai-app` (or delete the binary you put on
   your `PATH`).
3. **Remove your data** (permanent; stored secrets cannot be recovered afterwards):

   ```sh
   rm -rf ~/.local/share/idazmahai ~/.config/idazmahai
   ```

   Windows (PowerShell):

   ```powershell
   Remove-Item -Recurse -Force "$env:APPDATA\idazmahai"
   ```

4. **Keychain:** not used in v0 (`use_keychain` is reserved for later).

Removing the program alone leaves your data in place, so reinstalling picks up where you
left off.
