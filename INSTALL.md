# Installing and uninstalling TermOS

> **Status (2026-12-15):** every module has screens: Tasks, Events, Money, Career, School,
> Food, Wikis, Lists, Items, Feeds and Me (account, security, modes, library, trash), plus
> `termos doctor` and `termos backup`. Feeds can't fetch soccer, F1 or weather data yet (no
> provider clients); its film lists work offline. There are no release packages yet, so you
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

git clone https://github.com/KuolReechMony/Tool.git termos
cd termos
cargo build --workspace
cargo test --workspace              # unit, integration and doc tests (a few minutes the first time)
cargo run --release -p termos-app   # try the app without installing it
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

git clone https://github.com/KuolReechMony/Tool.git termos
cd termos
cargo build --workspace
cargo test --workspace
cargo run --release -p termos-app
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
entries are made. (`cargo run -p termos-app` *does* use the real data folder; add
`-- --data-dir /tmp/termos-try` to keep a trial run separate.)

### Uninstalling the source build

```sh
cd termos && cargo clean        # removes target/ (the bulk of the space)
cd .. && rm -rf termos          # removes the clone
```

Windows: `cargo clean`, then delete the `termos` folder.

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
| From source (works today) | `cargo install --path crates/termos-app --locked` (puts `termos` in `~/.cargo/bin`, Windows `%USERPROFILE%\.cargo\bin`) |
| Fedora package | planned: `sudo dnf install ./termos-<version>.x86_64.rpm` |
| Linux tarball / Windows zip | planned: put `termos` / `termos.exe` on your `PATH` |

### First run

```sh
termos                 # creates your account, then opens the app
termos doctor          # where files live, database integrity, record counts
termos backup          # snapshot of the database into the backups folder
termos --help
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
discards. Each field shows ✓ or ✗ with what is wrong.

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
backups_keep = 14           # termos backup keeps this many snapshots
```

The data folder is chosen in this order: `--data-dir DIR`, then `TERMOS_DATA_DIR`, then
`[data] dir`, then the default below.

### Where the app keeps its files

| What | Linux | Windows |
|---|---|---|
| Database (`termos.db`) and `backups/` | `~/.local/share/termos/` (`$XDG_DATA_HOME/termos`) | `%APPDATA%\termos\data\` |
| Config (`config.toml`) | `~/.config/termos/` (`$XDG_CONFIG_HOME/termos`) | `%APPDATA%\termos\config\` |
| `$EDITOR` scratch files (deleted after use) | `$XDG_RUNTIME_DIR/termos/` | `%TEMP%\termos\` |

`termos doctor` prints the exact paths on your machine.

### Uninstall

1. **Keep a copy if you might want the data later:** `termos backup`, then copy the newest
   file from the backups folder somewhere outside the data folder.
2. **Remove the program:** `cargo uninstall termos-app` (or delete the binary you put on
   your `PATH`).
3. **Remove your data** (permanent; stored secrets cannot be recovered afterwards):

   ```sh
   rm -rf ~/.local/share/termos ~/.config/termos
   ```

   Windows (PowerShell):

   ```powershell
   Remove-Item -Recurse -Force "$env:APPDATA\termos"
   ```

4. **Keychain:** not used in v0 (`use_keychain` is reserved for later).

Removing the program alone leaves your data in place, so reinstalling picks up where you
left off.
