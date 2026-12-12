# xtask

Developer tasks, run through the cargo alias in `.cargo/config.toml`:

```sh
cargo xtask rule-coverage                       # table of every spec rule and its test count
cargo xtask rule-coverage --strict              # exit 1 if any rule has no test
cargo xtask rule-coverage --only T,FT,SE        # only rules with these letter prefixes
```

## rule-coverage

Implements the gate from [`design/04-testing.md` §9](../design/04-testing.md):

1. **Rules** are read from `design/00-core-spec.md`: every bullet that starts with a bold ID,
   like ``- **T4** `[ALWAYS]` …``. An ID is letters followed by digits and dashes (`T4`, `FT10`, `F1-1`).
2. **Tests** are found by scanning every `.rs` file under `crates/` for `fn rule_<id>_…`. Leading
   ID-shaped tokens all count, so `fn rule_l1_l2_db_backstop` covers both L1 and L2.
3. It prints each rule with its number of tests, then `N / M rules covered` and the missing IDs.

CI runs it **without** `--strict`, so missing coverage is reported but doesn't fail the build.
Today 32 rules are uncovered, mostly in modules that aren't built yet (integrations, feeds).
To enforce coverage for the built modules, run it with `--strict --only <prefixes>` in CI.

The design also asks for reporting tests that name an ID the spec no longer has; that isn't
implemented yet.
