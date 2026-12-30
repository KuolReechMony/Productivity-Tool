# The desktop app

Draws `idazmahai-engine` with [gpui](https://www.gpui.rs) (through `gpui-kit`) and passes on what
is typed. It decides nothing: what a list shows, which actions a row offers, what a form asks,
which days can be picked and what is wrong with an answer all come from the engine.

```sh
cargo run -p idazmahai-app -- --data-dir /tmp/try     # a throwaway account
cargo test -p idazmahai-app                           # drives the app by keys, no screen needed
```

`config.toml` stays shared even with `--data-dir`; set `XDG_CONFIG_HOME` too to keep it apart.

## What every module already has

The shared layout works for all twelve modules without a line in this crate: tabs, table, search,
sorting, the form with live problems and a calendar that blocks impossible days, saved values,
attachment counts that open a list, history, actions with their keys, and a Settings tab with the
column switches. Open the module in the app first and compare it with the design; often only the
engine side needs a change.

## Changing a module

| To change | Edit |
|---|---|
| Columns, their widths, which can be hidden and what the settings say about them | the view's `columns()` in `crates/idazmahai-engine/src/modules/<module>.rs` |
| Saved values and their order, attached lists | the same file, where it builds each row's `Detail`s |
| Fields, checks, options, days that can't be picked | the same file's forms |
| Which actions a row offers | the same file's `actions_for` |
| Anything drawn differently | `src/modules/<module>.rs` here |

Columns say how they behave:

```rust
Col::always("Name", W::Fill)                                // no switch
Col::on("Due", W::Len(12)).number().about("When it is due") // shown until switched off
Col::off("Created", W::Len(12)).number()                    // hidden until switched on
```

`Cell::share(0.4)` draws a thin bar under a cell's text, 40 % full, in the cell's tone.

A form field that depends on another is shown with `Form::show_if(i, |p| p.choice(0) == Some("Transfer"))`:
while hidden it isn't drawn, Tab skips it and the plan reads it as empty. `Form::save_label("Record payment")`
names the button of a short form that does one thing.

Attachments (tags, links, locations, contacts, …) are `Detail::Attached(kind, Vec<Linked>)`, never
text in the saved values: the app shows the count, and pressing it lists them. Use
`Names::attached` and `ref_details` in `modules/common.rs`.

In a form, `Field::thirds(n)` sets how much of a row a field takes (Code, Title and Term on one
row), and a choice between two or three fixed answers shows them side by side. A question takes
the text of its button and a line under its input: `Ask::button("Save grade")`,
`Ask::hint("empty clears it")`. Headings after the first in the saved values are drawn small, with
a line above.

For the drawing, each module has a type that implements `ModuleUi` (`src/modules/mod.rs`). Every
method has a default that means "as usual":

| Method | For |
|---|---|
| `main` | something other than a table: a week, a reader, a forecast |
| `toolbar` | a bar between the tabs and the table |
| `extra` | a block under the saved values, such as figures or steps |
| `details` | a right panel of its own |
| `bottom`, `bottom_key`, `locked` | a panel of its own under the table, and its keys |
| `run` | an action the module does itself, from any key, button or command |
| `details_share` | a wider right panel, for reading |
| `input` | an input of its own for a field of a form (`OwnInput`): rows, an editor, a search |
| `form_body`, `form_share` | the fields in another arrangement, or a taller form |
| `key` | keys that only this module has |
| `side` | the whole right panel, also when no row is selected |
| `hints` | keys to show in the status bar and the list of keys |
| `status` | what the left of the status bar says |
| `settings`, `press_setting` | rows of the Settings tab that aren't columns or options (a saved place) |

`src/inputs.rs` has inputs to give to `input`: `Rows` (ingredients, steps) and `Stepper` (a number with
− and +).

Check `shell.view_name()` to do it in one tab only. `src/modules/tasks.rs` is the worked example.
A module that needs more room becomes a folder (`src/modules/events/mod.rs`, …).

## Settings of a module

The Settings tab lists the columns of the module's tables, then its options. Every module has
"Default tab" and "Default sort". To add one, write an `options()` in the engine's module file and
add it to `of` in `crates/idazmahai-engine/src/options.rs`:

```rust
Choice::new("currency", "Default currency", "For amounts typed without one.", Allowed::Typed(Kind::Currency))
```

A view reads what was chosen with `cx.options.get(Module::Finance, "currency")`, `None` being the
default. `Choice::under("Heading")` puts options in a list of their own. A module with several
tables gets a section for each, which folds.

## Rules

- Three spaces: list on the upper left, input on the lower left, saved values on the right. What is
  being typed and what is wrong with it never appears on the right.
- Everything can be done with the keyboard. An action's key is in `keys.rs`; no view may use one
  twice or take a table key, and a test checks both.
- Change what is shown through `Workspace`, and call `cx.notify()` after. Something slow (a
  password check) goes through `Shell::slowly`; the network is never used while drawing.
- Colours and sizes come from `theme.rs`, parts from `widgets.rs`. An icon is an SVG in
  `assets/icons` ([Material Symbols](https://fonts.google.com/icons)) plus its name in `assets.rs`.
- Secrets never reach a log or an error message. A recovery key or code is shown once, through
  `Gate::show_secret`.

## Working on several modules at once

Stay in `src/modules/<module>.rs` here and `src/modules/<module>.rs` in the engine. The shared
files (`shell.rs`, `table.rs`, `details.rs`, `form.rs`, `keys.rs`, `modules/common.rs`) belong to
everyone, as do `states.rs`, `palette.rs` and `column_settings.rs`: keep a change there small, and general rather than for one module. Add tests of a
module's screens as `tests/all/<module>.rs`, not to `tests/all/ui.rs`; `tests/all/common` drives the app by keys.
