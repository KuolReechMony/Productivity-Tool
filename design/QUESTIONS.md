# Open questions

Questions about the design go here — from people or from coding agents. **Do not guess on anything that changes data, rules, security or UX; add a question instead**, implement around it if possible, and leave a `// QUESTION(Q-NNN)` comment at the affected code.

## How to add one
Append a new entry at the end of **Open** using the next free number:

```markdown
### Q-NNN — <short title>
- **Raised by:** <name or agent>, <YYYY-MM-DD>
- **Docs:** <file and section or rule IDs, e.g. 00-core-spec.md T4>
- **Question:** <what is unclear or conflicting>
- **Options:** <A / B / …, with trade-offs>
- **Suggested default:** <what you would do if no answer comes>
- **Blocking:** yes | no
```
When answered, move the entry to **Answered**, add `- **Answer:** … (<who>, <date>)`, and update the design doc in the same commit.

## Open

_None._

## Answered

### Q-010 — Which known problems to fix, and in what order
- **Raised by:** Claude, 2026-12-12
- **Docs:** [`PROBLEMS.md`](PROBLEMS.md) (P-01 … P-14); 03-architecture.md §1, §3, §4, §10; 04-testing.md §9, §11
- **Question:** Documenting the code turned up 14 problems: API sharp edges (P-01 vault callers must save `AuthConfig` even on failure, P-02 fixed-offset time zones stored as UTC, P-03 generic `create`/`save` skip module rules), CI gaps (P-08 rule coverage isn't enforced) and design docs that no longer match the code (P-12 … P-14). For each: fix it, accept it (and update the design docs), or defer it to a milestone?
- **Options:** A) fix the high/medium ones now (P-01 … P-04, P-08) and update the design docs for P-12 … P-14, defer the rest; B) fix everything now; C) accept the current behaviour and only update the docs.
- **Suggested default:** A. Nothing has been changed yet; the code works as documented in `docs/`.
- **Blocking:** no
- **Answer:** A, extended: P-01 … P-10 and P-12 … P-14 fixed or accepted, P-11 deferred with a recorded decision; details in [`PROBLEMS.md`](PROBLEMS.md) → Resolved. P-01 is fixed in the app's account service (`idazmahai-app/src/account.rs`), which saves the account record after every attempt, success or failure. (owner delegated to Claude, 2026-12-14)

### Q-006 — Opening balance of a debt account
- **Raised by:** Claude (finance module), 2026-12-11
- **Docs:** 00-core-spec.md 3.2 `try_record_opening_balance`
- **Question:** The spec says the opening balance of a Loan/CreditCard is "a Transfer", but a Transfer needs two accounts (FT2) and there is no source account for an existing debt.
- **Options:** A) an Expense out of the debt account (balance shows the debt as negative); B) a Transfer from a system "Opening balances" equity account; C) allow an opening Transfer with one side empty.
- **Suggested default:** A (implemented).
- **Blocking:** no
- **Answer:** Default A: an Expense out of the debt account, so the balance shows the amount owed as negative. Spec 3.2 updated. (owner, 2026-12-12)

### Q-005 — Keychain vs login password
- **Raised by:** design, 2026-12-11
- **Docs:** 00-core-spec.md 11.2 (Encryption at rest) and 13.1 (Key hierarchy)
- **Question:** 11.2 puts the master key in the OS keychain; 13.1 (added with login) derives it from the password and makes the keychain optional. Confirm 13.1 replaces 11.2's default.
- **Suggested default:** yes, 13.1 wins; keychain off by default.
- **Blocking:** no
- **Answer:** 13.1 wins: the data key is unlocked by the login password; keychain optional and off by default. 11.2 updated. (owner, 2026-12-12)

### Q-004 — Migration tool
- **Raised by:** design, 2026-12-11
- **Docs:** 02-db-schema.md §5
- **Question:** `refinery` vs a small in-house runner.
- **Suggested default:** in-house runner (≈100 lines; full control over the FK-off/check/on sequence and pre-migration backups).
- **Blocking:** no
- **Answer:** Use sqlx's migrator (already in place for compile-time checked queries); add the FK-off/check/on sequence and pre-migration backups when first needed. (owner, 2026-12-12)

### Q-003 — Full-database encryption (SQLCipher)
- **Raised by:** design, 2026-12-11
- **Docs:** 00-core-spec.md 13.1; 03-architecture.md §6
- **Question:** Secrets are encrypted, but task titles, finances, etc. in `idazmahai.db` are readable by anyone with file access. Use SQLCipher (whole-file encryption, key from the login) or rely on disk encryption (LUKS / BitLocker)?
- **Options:** A) SQLCipher (stronger; DuckDB can no longer attach the file directly, so analytics needs a decrypted copy or an export step); B) rely on OS disk encryption (simpler; recommended on Fedora with LUKS).
- **Suggested default:** B for v1, revisit later.
- **Blocking:** no
- **Answer:** Default B: rely on OS disk encryption (LUKS/BitLocker) for v1; revisit SQLCipher later. (owner, 2026-12-12)

### Q-002 — Task productivity baseline when a task is started after its due date
- **Raised by:** design, 2026-12-11
- **Docs:** 00-core-spec.md Tasks → Productivity queries (Ratio)
- **Question:** With `Baseline::StartedAt`, a task started after its due date has `due_at <= base`; the spec counts any completion as a miss. Confirm that's intended (vs falling back to `CreatedAt`).
- **Suggested default:** keep "miss".
- **Blocking:** no
- **Answer:** Keep it a miss in `completion_rate`. New report: late completions (how many Done tasks were late, how late: mean/median/p90/max and buckets, and how many were only started after the due date). Core `analytics::lateness_report` and DuckDB `task_lateness` macro added. (owner, 2026-12-12)

### Q-001 — Feeds: domestic-league matches of Europe-list clubs
- **Raised by:** design, 2026-12-11
- **Docs:** 00-core-spec.md 12.2 (Rules per list); 01-ui.md §15 item 2
- **Question:** The Stitch mocks show Bayern–Dortmund (Bundesliga), Barcelona–Real Sociedad (La Liga) and Inter–AC Milan (Serie A) under EUROPE. The spec only tracks UEFA competitions for the Europe list. Should domestic leagues of Europe-list clubs be tracked too (e.g. `BothListTeams` in Bundesliga/La Liga/Serie A/Ligue 1, which would add derbies such as Bayern–Dortmund or Inter–Milan)?
- **Options:** A) keep UEFA only (current spec); B) add the top-5 leagues with `BothListTeams` (only matches between two list clubs); C) `AnyListTeam` in those leagues (many more matches and API calls).
- **Suggested default:** A.
- **Blocking:** no
- **Answer:** Keep UEFA as is and add, for the Europe list, domestic league matches between two Europe-list clubs in La Liga, Bundesliga, Serie A and Ligue 1 (`BothListTeams`), plus their domestic cups and super cups with `BothListTeams` and every cup final. Spec 12.2 updated. (owner, 2026-12-12)

### Q-009 — Generating task instances whose due date has already passed
- **Raised by:** Claude, 2026-12-11
- **Docs:** 00-core-spec.md T3, T5 (`[ON_CREATE]` review/due in the future); Recurrence G1, G2
- **Question:** G2 runs on app start. If the app was closed for a while, some occurrences of a task series are already past due when they're generated, which T5 forbids for new tasks.
- **Options:** A) generate them anyway (skip T3/T5 for generated instances only; they show up as overdue, and adherence analytics stay honest); B) don't generate them, and add their dates to `skipped`; C) generate them already Cancelled.
- **Suggested default:** A (implemented in `Task::try_new_generated`). Series creation itself still runs the full T3/T5 checks on the first instance (SE5).
- **Blocking:** no
- **Answer:** Assume the app is opened at least once every 24 hours. Start-up generation (G2) is enough, and with the 3-month horizon instances are created well ahead; the rare late instance is still generated (A) and shows as overdue. (owner, 2026-12-12)

### Q-008 — SE4 vs. skipping a date that isn't generated yet
- **Raised by:** Claude, 2026-12-11
- **Docs:** 00-core-spec.md Recurrence (SE4; "Deleting a single occurrence" table, `skip_occurrence`)
- **Question:** SE4 says `skipped` holds only dates `<= generated_until`, but `skip_occurrence(date)` is defined for a date **not yet generated**, which is always `> generated_until`. Both can't hold.
- **Options:** A) drop the `<= generated_until` part of SE4: skipped dates must match the pattern and not repeat, past or future; B) only allow skipping already-generated dates (then skipping ahead isn't possible).
- **Suggested default:** A (implemented; `skip_occurrence` on an already-generated date is rejected with SE4, since that instance should be trashed or purged instead).
- **Blocking:** no
- **Answer:** Do the reasonable thing: A. SE4 now only requires matching, non-duplicate dates; future dates can be skipped ahead, generated ones are trashed or purged instead. (owner, 2026-12-12)

### Q-007 — Can a recovery code authorise a password change or new recovery codes?
- **Raised by:** Claude, 2026-12-12
- **Docs:** 00-core-spec.md 13.1 (AU2, AU5, AU6; `change_password`, `regenerate_recovery_codes`)
- **Question:** AU2 allows a recovery code instead of a TOTP code to unlock. The spec doesn't say whether a recovery code may also authorise `change_password` or `regenerate_recovery_codes`.
- **Options:** A) unlock and `disable_totp` accept recovery codes; `change_password` and `regenerate_recovery_codes` need a live authenticator code (a leaked code sheet can't take over the account, and someone who lost the phone can still get in and disable TOTP); B) recovery codes are accepted everywhere a code is (simpler, weaker).
- **Suggested default:** A.
- **Blocking:** no
- **Answer:** Recovery codes may authorise a password change too. New recovery codes need a logged-in session plus an authenticator code. A forgotten password gets two recovery methods: an unused recovery code, or a 24-word recovery key created at setup (AU7, AU8). (owner, 2026-12-11)

_None yet._
