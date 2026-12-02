# Review P4-2c fix round 1 (code + security) — APPROVED

Scope: `git -C .claude/worktrees/p4-2c show HEAD` (c2a4086). Notes "## Fix round 1", qa-artifacts/P4-2c r1a–r4r5, related-r1, remote_guard-r1, guard-r1; D136, D137.

## Earlier findings
| # | Result | Evidence |
|---|---|---|
| 1 major i18n | fixed | `notice` uses `app.tf("ai.plugin_install_unchecked", who/file/reason/command)`; `Reason` enum (7 variants incl. `TooMany`) maps one-to-one in `reason_text` to `ai.plugin_install_reason_*`; `[ai]` is a new section in both tomls (no earlier `[ai]` table, so no duplicate table); vi texts read correctly; placeholder sets pinned in both languages |
| 2 minor exact install | fixed | `Problem.key` is set only for `Marketplace` and `TooMany`, never a turned-off key; filter `len <= 200 && !is_control` in `Found::fail`; `command` quotes with `shell_quote`; unknown subject → bare `ai-dev-team` |
| 3 minor config dir | fixed | `claude_config_env` = home known && absolute && `!points_into_accounts` — the same filter `dirs`/`shared_dir` apply, so the prefix is exactly the scanned default folder and never inside `<state>/accounts` (test covers stray and relative) |
| 4 low cap | fixed | `MAX_KEYS = 64`, dedup before the cap, 65th → `TooMany` with that key; 64 exactly → no problem |
| 5 low open | fixed | `std::fs::metadata` (follows links) must be `is_file` before `open`; fd `fstat` kept; no O_NOFOLLOW; inotify test proves the FIFO is never opened |
| 6 minor notes | fixed | Files changed lists history.rs and both tomls; Out-of-scope and BASE-1 corrected; matches `git diff --stat 1d5d8ec HEAD` |

## Shell quoting (brief point 2)
`shell_quote` = `'…'` with `'` → `'\''`. Inside single quotes `$`, backticks, `\` and `"` are literal in bash/zsh/sh, so a key or path with `'`, `$`, backticks cannot run anything. Keys with a newline never reach the command (control filter). A config path is not filtered, but it comes from vr-ide's own env or state dir; a newline inside single quotes stays a literal newline in bash/zsh when pasted. Safe.

## Red proofs (brief point 3)
r1a, r1b, r2a, r2b, r3, r4r5 each show the named tests FAILED/panicked under the mutation; related-r1 295 passed, remote_guard-r1 13 passed, guard exit 0. `git show HEAD | grep -nE '\|\| true|&& false'` → empty (exit 1).

## Non-blocking notes
1. [minor, test gap] plugin_installs.rs `Found::fail` — the `k.len() <= MAX_SHOWN_KEY` half of the filter has no test: deleting it leaves all tests green. Add a case with `ai-dev-team@` + 200 bytes of an unusable marketplace → `key: None`. The code itself is correct.
2. [low] same filter — `char::is_control` covers Cc only, not format characters (U+202E bidi override, U+200B). A key with them is shown; quoting keeps the paste safe, only the displayed text can look reordered. Optional: also drop `\u{200B}-\u{200F}`, `\u{202A}-\u{202E}`, `\u{2066}-\u{2069}`.
3. [low] `command`: a non-UTF-8 config path makes `Path::to_str` fail and drops the prefix silently, so the command would act on `~/.claude`. Realistic only for a non-UTF-8 `CLAUDE_CONFIG_DIR` or state dir. Optional: when a config is given but is not UTF-8, print no command (the notice already names the account and file) rather than an unprefixed one.

## Rule check P4-2c (fix 1)
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | code picks the subject key, the prefix, the cap and the language; nothing asked of the model or user beyond running a printed command |
| USER-4 | pass | only `metadata` + read-only open on account files; settings written only to vr-ide's session file |
| D125 | pass | I read no real account, credential or state store |
| D136/D137 | pass | only the 9 `[ai]` keys added, in a block of their own |
| BASE-1 | pass | notes match the diff |
| BASE-51 | pass | red logs above (note 1 is a gap, not a false proof) |
| i18n | pass | every notice text from the catalog |
| SEC input at boundary | pass | cap, shown-key filter, pre-open type check, fd re-check |

## Files read
- crates/vr-ide/src/ai/plugin_installs.rs — read
- crates/vr-ide/src/ai/plugin_installs_tests.rs — read (added lines)
- crates/vr-ide/src/ai/mod.rs — read
- crates/vr-ide/src/ai/history.rs — read (hunk + `shared_dir`, `dirs`, `points_into_accounts`)
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/ai/usage.rs `shell_quote` — read (callee)

---

# Re-check of the quick pass d003c4c — APPROVED

Scope: `git show d003c4c` (on top of merge d8721a3). Notes "## QC adoption and merge check", qa-artifacts/P4-2c/merge/.

## Notes 1-3
| # | Result | Evidence |
|---|---|---|
| 1 length test | fixed | `a_key_over_the_shown_limit_is_not_named`: 200 bytes shown, 201 → `None`; red.log FAILED with the check removed |
| 2 format chars | fixed | `hides_text` = `is_control` or U+200B–200F, U+202A–202E, U+2066–2069; test checks each range edge and its neighbours stay shown; red.log FAILED |
| 3 non-UTF-8 path | fixed | `command` → `Option`; `Some(None)` (config given, not UTF-8) → `None`; `None` config → unprefixed command as before. `notice` then uses `ai.plugin_install_unchecked_no_command` (en + vi, placeholders who/file/reason, no command). Test pins the exact en text; red.log FAILED |

## Adopted QC tests
`plugin_installs_extra_tests.rs` (4) and `remote_ai_install_tests.rs` (1), wired with `#[path] mod`. They use tempdirs only (D125). The hostile cases (FIFO, `/dev/zero` link, link loop, sparse 300 MB, folder link) match the pre-open `metadata` path. The account-tree comparison covers bytes, link targets and mtime (USER-4). The workers test greps the orch production source for the scan and checks that `--setting-sources=` is kept.

## Proofs
- red.log: the 3 named tests FAILED. 7 more session tests failed there with "the start never answered" while the mutated build was under load. On restored code green.log has 27/0, and lib.log has 2439/0, so I take those 7 as load, not a hidden regression.
- remote_guard 13/0, no_vr_team 2/0, fmt and clippy exit 0.
- `git show d003c4c | grep -nE '\|\| true|&& false'` → empty.

## Minor (notes only, no code)
- merge/changed.txt (`git diff master...HEAD --name-only`) lists 10 files. It was taken before the commit, so it misses the 2 new test files. The adoption section does name both, so this is only for the record.

## Rule check (quick pass)
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | code decides what to hide and when there is no command |
| USER-4 | pass | scan still read-only; the hostile and two-account tests compare the account trees |
| D125 | pass | tempdirs only; I read no real stores |
| D137 | pass | 1 new key in both tomls, in the `[ai]` block |
| BASE-46 | pass | 5 QC tests adopted and green |
| BASE-51 | pass | red.log/green.log |

## Files read
- crates/vr-ide/src/ai/plugin_installs.rs: read (diff)
- crates/vr-ide/src/ai/plugin_installs_tests.rs: read (diff)
- crates/vr-ide/src/ai/plugin_installs_extra_tests.rs: read
- crates/vr-ide/src/remote_ai_install_tests.rs: read
- crates/vr-ide/src/remote_ai_tests.rs: read (diff)
- crates/vr-ide/src/i18n/en.toml, vi.toml: read (diff)
