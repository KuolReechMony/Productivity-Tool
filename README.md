# Idazmahai

A keyboard-driven terminal productivity app for Linux and Windows, written in Rust: tasks,
events, finance, career, college, checklists, inventory, recipes, wikis and feeds, with an
append-only history of every change for analytics.

**Status: v0.2.** The domain model, the SQLite store and the security layer are complete
and tested for every module, and the `idazmahai` app has screens for all of them (windows
`g1`…`g0`, `ga`). Not built yet: the provider clients that fetch soccer, F1, weather and film
details, the series (recurrence) editor, and analytics export. See
[`docs/architecture.md`](docs/architecture.md) §1 for exactly what exists.

```sh
cargo run --release -p idazmahai-app      # or: cargo install --path crates/idazmahai-app --locked
```

Branches: `main` is stable, `experimental` is for trying things. See [`BRANCHES.md`](BRANCHES.md).

## Repository map

```text
crates/
  idazmahai-core/     domain model: records, verified types, typestates, rules (no I/O)
  idazmahai-store/    SQLite: migrations, repositories, cross-record rules, change log, lifecycle, recurrence
  idazmahai-vault/    login, 2FA, recovery, key hierarchy, secret encryption
  idazmahai-app/      the `idazmahai` binary: config, account service, doctor/backup, terminal UI
xtask/             developer tasks (cargo xtask rule-coverage)
design/            the specification (what the app must do); source of truth for rules
docs/              how the code is built and why
```

## Documentation

| Document | What it covers |
|---|---|
| [`docs/architecture.md`](docs/architecture.md) | System architecture as built: layers, write path, rule enforcement, lifecycle, recurrence, security, database, testing, and how to make common changes |
| [`INSTALL.md`](INSTALL.md) | Install, first run, configuration, where files live, uninstall |
| [`docs/decisions.md`](docs/decisions.md) | Design decisions with their reasons and costs, open questions, sharp edges |
| [`crates/idazmahai-core/README.md`](crates/idazmahai-core/README.md) | Domain crate: module map, how a record is built, conventions |
| [`crates/idazmahai-store/README.md`](crates/idazmahai-store/README.md) | Store crate: usage, module map, migrations, adding a repository |
| [`crates/idazmahai-vault/README.md`](crates/idazmahai-vault/README.md) | Vault crate: key hierarchy, auth API, caller obligations |
| [`crates/idazmahai-app/README.md`](crates/idazmahai-app/README.md) | App crate: module map, how an edit is saved, tests |
| [`BRANCHES.md`](BRANCHES.md) | How to use `main` and `experimental` |
| [`xtask/README.md`](xtask/README.md) | The rule-coverage tool |
| [`design/README.md`](design/README.md) | The specification: core spec, UI, DB schema, planned architecture, testing |
| API reference | `cargo doc --workspace --no-deps --open` (every public item is documented) |

## Installing and uninstalling

See [`INSTALL.md`](INSTALL.md): building from source on Fedora and Windows, installing and
running `idazmahai`, where it keeps its files, and how to remove the build, the app and its data.

## Building and testing

Requires the stable Rust toolchain (pinned in `rust-toolchain.toml`, edition 2024). No
database server is needed: SQLite is bundled, and the store's build script creates a
scratch database so that SQL queries are checked at compile time.

```sh
cargo build --workspace
cargo test --workspace                          # unit, integration and doc tests
cargo clippy --all-targets -- -D warnings       # what CI runs
cargo fmt --all
cargo xtask rule-coverage --strict              # every spec rule has a test (CI gate)
cargo deny check                                # licences and advisories (CI)
cargo doc --workspace --no-deps --open          # API docs
```

## Contributing

Read [`CLAUDE.md`](CLAUDE.md) (the same rules apply to people): every rule ID needs a test
named `rule_<id>_…`, `idazmahai-core` never does I/O or reads the clock, all writes go through
`Store::write`, secrets never reach logs or the change log, and design changes update
`design/` in the same commit.

License: MIT.
