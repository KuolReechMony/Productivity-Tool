# Design docs

Idazmahai: a keyboard-driven terminal productivity app (Rust, ratatui, SQLite, DuckDB) for Linux and Windows.

| # | Doc | What it defines | Read when |
|---|---|---|---|
| 00 | [`00-core-spec.md`](00-core-spec.md) | Domain model: every record, field, constraint (rule IDs), state transition and method; recurrence; analytics catalogue | **Always first.** Source of truth. |
| 01 | [`01-ui.md`](01-ui.md) | Terminal UI: sizes, layout, regions, modes, keymap, edit sessions, Changes pane, pickers, per-module screens, theme | Working on `idazmahai-tui` or anything user-facing |
| 02 | [`02-db-schema.md`](02-db-schema.md) | SQLite DDL (STRICT, CHECKs, triggers, indexes), migrations, DuckDB views and macros | Working on `idazmahai-store`, `idazmahai-analytics`, or adding fields |
| 03 | [`03-architecture.md`](03-architecture.md) | Crates, dependency rules, runtime/threads, security, config, logging, CLI, CI, milestones | Starting any new code or crate |
| 04 | [`04-testing.md`](04-testing.md) | Test layers, naming, fixtures, rule-coverage gate, e2e scenarios, CI gates | Writing or reviewing any code |
| — | [`QUESTIONS.md`](QUESTIONS.md) | Open and answered design questions | Whenever something is unclear or docs disagree |
| — | [`PROBLEMS.md`](PROBLEMS.md) | Known problems found in the code: design drift, CI gaps, API sharp edges (Q-010) | Before fixing a bug or changing the area it names |

## Precedence
`00-core-spec.md` > `02-db-schema.md` > `01-ui.md` > `03-architecture.md` > `04-testing.md`.
If two docs disagree, follow the higher one, and record the conflict in `QUESTIONS.md`.

## Changing the design
- Change the docs **in the same PR** as the code that needs the change.
- New or changed rules get a new rule ID (never reuse a retired ID) and at least one test (`04-testing.md` §9).
- Add the change to the "Changes" / "Decided" sections of the core spec when it changes behaviour.

## Visual references
Stitch renders (Tasks list, edit due date, edit tags, Feeds at 106×52, 170×46, 213×52) are the visual reference; `01-ui.md` §15 lists where implementations must deviate from them.
