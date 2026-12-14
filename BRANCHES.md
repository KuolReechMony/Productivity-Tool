# Branches: `main` and `experimental`

The repository has exactly two long-lived branches. Everything else (the old `module/*`,
`design/*` and `docs/*` branches) has been merged into `main` and deleted.

| | `main` | `experimental` |
|---|---|---|
| Purpose | The version you use every day | Trying ideas, risky changes, half-finished features |
| Rule | Always builds, all checks pass | Anything goes; may be broken |
| CI | Runs on every push (must be green) | Runs on every push (red is fine) |
| Data folder | The default one (`termos doctor` shows it) | **A separate one**, see below |
| Started from | — | The same commit as `main` (2026-12-14) |

## 1. Use `main` (the stable app)

```sh
git switch main
git pull
cargo install --path crates/termos-app --locked   # installs `termos` into ~/.cargo/bin
termos
```

Update later with the same `git pull` + `cargo install …` (your data stays where it is;
database migrations run automatically when the new version opens it). Make a snapshot
first if you like: `termos backup`.

## 2. Use `experimental` (without touching your real data)

A newer build can migrate the database to a schema that the `main` build can't open, so
**always give experimental its own data folder**:

```sh
git switch experimental
git pull
cargo run --release -p termos-app -- --data-dir ~/termos-experimental
```

Or set it once per shell: `export TERMOS_DATA_DIR=~/termos-experimental` (PowerShell:
`$env:TERMOS_DATA_DIR="$HOME\termos-experimental"`). Don't `cargo install` from
experimental unless you mean to replace your daily `termos`.

### Both side by side (recommended)

A git *worktree* gives each branch its own folder, so you never have to switch back and forth:

```sh
# in your clone (on main)
git worktree add ../termos-experimental experimental
cd ../termos-experimental
cargo run --release -p termos-app -- --data-dir ~/termos-experimental
```

`main` stays in the original folder, `experimental` in `../termos-experimental`. Remove the
second folder later with `git worktree remove ../termos-experimental`.

## 3. Moving work between them

| You want to… | Do |
|---|---|
| Keep an experiment | On `main`: `git merge experimental` (or `git cherry-pick <commit>` for one change), run the checks below, push |
| Bring `experimental` up to date with `main` | On `experimental`: `git merge main` |
| Throw the experiments away and start fresh | `git switch experimental && git reset --hard main && git push --force-with-lease` |

Checks before anything lands on `main` (the same as CI):

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo xtask rule-coverage --strict
```

## 4. Feedback and coding agents

- When you test v0 and give feedback, say which branch (and `termos --version`) you used.
- Agents (Claude, Codex, …) work on `experimental` or on a short-lived feature branch, and
  only merge into `main` when the checks pass; see [`CLAUDE.md`](CLAUDE.md).
