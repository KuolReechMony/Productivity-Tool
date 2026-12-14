# Installing and uninstalling TermOS

> **Status (2026-12-14):** there is no `termos` program to run yet. The domain model, the
> SQLite store and the security layer are libraries with tests; the terminal UI and the
> binary (`termos-app`) are not built. So today, "installing" means building and testing
> the code from source (part 1). Part 2 describes how the finished app is meant to be
> installed and removed, so it can be checked against the design as that work lands.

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

Nothing is written to the app's data or config folders, and no keychain entries are made.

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

## Part 2 — Installing the app (planned, not available yet)

This follows `design/03-architecture.md` §7–§10. Commands and paths here become real when the
`termos-app` binary and release packaging exist; until then, they describe the target.

### Install

| Method | Command |
|---|---|
| From source | `cargo install --path crates/termos-app --locked` (puts `termos` in `~/.cargo/bin`) |
| Fedora package | `sudo dnf install ./termos-<version>.x86_64.rpm` (from the GitHub release) |
| Linux tarball | unpack `termos-<version>-x86_64-linux.tar.gz` and put `termos` on your `PATH` (e.g. `~/.local/bin`) |
| Windows | unzip `termos-<version>-x86_64-windows.zip` and put `termos.exe` on your `PATH` |

First run: `termos` asks for a username and password, then shows the **24-word recovery
key once**. Write it down: it is one of the two ways back in if the password is forgotten
(the other is a recovery code, once two-factor is on). `termos doctor` checks the terminal,
the database and integrations.

Recommended on Linux: keep your home folder on an encrypted disk (LUKS). The app encrypts
API keys, tokens and passwords itself, but task titles, finances and other records in the
database are not encrypted (decision Q-003).

### Where the app keeps its files

| What | Linux | Windows |
|---|---|---|
| Database, analytics file, backups | `~/.local/share/termos/` (`$XDG_DATA_HOME/termos`) | `%APPDATA%\termos\` |
| Config (`config.toml`) | `~/.config/termos/` (`$XDG_CONFIG_HOME/termos`) | `%APPDATA%\termos\` |
| Logs | `~/.local/state/termos/logs/` (`$XDG_STATE_HOME/termos`) | `%APPDATA%\termos\` |

The design fixes the Windows config path only; the Windows data and log folders above are the
expected default and will be confirmed when the binary exists (`termos doctor` prints them).
`[data] dir` in `config.toml` can move the data folder; check there first if you changed it.

### Uninstall

1. **Keep a copy if you might want the data later:** `termos backup` (a snapshot in the
   backups folder) or `termos export --format json <module>`. Copy it somewhere outside the
   data folder.
2. **Remove the program:**
   - from source: `cargo uninstall termos`
   - Fedora package: `sudo dnf remove termos`
   - tarball / zip: delete the `termos` binary you put on your `PATH`
3. **Remove your data** (permanent; stored secrets cannot be recovered afterwards):

   ```sh
   rm -rf ~/.local/share/termos ~/.config/termos ~/.local/state/termos
   ```

   Windows (PowerShell):

   ```powershell
   Remove-Item -Recurse -Force "$env:APPDATA\termos"
   ```

4. **Keychain:** off by default (`use_keychain = false`). If you turned it on, also delete the
   `termos` entry in *Passwords and Keys* (Seahorse) on Linux or *Credential Manager* on Windows.

Removing the program alone leaves your data in place, so reinstalling picks up where you
left off.
