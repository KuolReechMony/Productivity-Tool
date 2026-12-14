# TermOS

A keyboard-driven terminal productivity app for Linux and Windows, written in Rust: tasks,
events, finance, career, college, checklists, inventory, recipes, wikis and feeds, with an
append-only history of every change for analytics.

**Status:** the domain model, the SQLite store and the security layer are built and tested.
The terminal UI, the binary, analytics, integrations and feeds are not started yet. See
[`docs/architecture.md`](docs/architecture.md) §1 for exactly what exists.

## Repository map

```text
crates/
  termos-core/     domain model: records, verified types, typestates, rules (no I/O)
  termos-store/    SQLite: migrations, repositories, cross-record rules, change log, lifecycle, recurrence
  termos-vault/    login, 2FA, recovery, key hierarchy, secret encryption
xtask/             developer tasks (cargo xtask rule-coverage)
design/            the specification (what the app must do); source of truth for rules
docs/              how the code is built and why
```

## Documentation

| Document | What it covers |
|---|---|
| [`docs/architecture.md`](docs/architecture.md) | System architecture as built: layers, write path, rule enforcement, lifecycle, recurrence, security, database, testing, and how to make common changes |
| [`INSTALL.md`](INSTALL.md) | Install and uninstall: source build today, the app and its data later |
| [`docs/decisions.md`](docs/decisions.md) | Design decisions with their reasons and costs, open questions, sharp edges |
| [`crates/termos-core/README.md`](crates/termos-core/README.md) | Domain crate: module map, how a record is built, conventions |
| [`crates/termos-store/README.md`](crates/termos-store/README.md) | Store crate: usage, module map, migrations, adding a repository |
| [`crates/termos-vault/README.md`](crates/termos-vault/README.md) | Vault crate: key hierarchy, auth API, caller obligations |
| [`xtask/README.md`](xtask/README.md) | The rule-coverage tool |
| [`design/README.md`](design/README.md) | The specification: core spec, UI, DB schema, planned architecture, testing |
| API reference | `cargo doc --workspace --no-deps --open` (every public item is documented) |

## Installing and uninstalling

See [`INSTALL.md`](INSTALL.md): building from source on Fedora and Windows (what works
today), how the finished app is meant to be installed, where it keeps its files, and how to
remove the build, the app and its data.

## Building and testing

Requires the stable Rust toolchain (pinned in `rust-toolchain.toml`, edition 2024). No
database server is needed: SQLite is bundled, and the store's build script creates a
scratch database so that SQL queries are checked at compile time.

```sh
cargo build --workspace
cargo test --workspace                          # unit, integration and doc tests
cargo clippy --all-targets -- -D warnings       # what CI runs
cargo fmt --all
cargo xtask rule-coverage                       # which spec rules have tests
cargo doc --workspace --no-deps --open          # API docs
```

## Contributing

Read [`CLAUDE.md`](CLAUDE.md) (the same rules apply to people): every rule ID needs a test
named `rule_<id>_…`, `termos-core` never does I/O or reads the clock, all writes go through
`Store::write`, secrets never reach logs or the change log, and design changes update
`design/` in the same commit.

License: MIT.
