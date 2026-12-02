# M3 — Detectors and digest (developer notes)

Worktree: .claude/worktrees/m3 (branch team/m3). Target dir: target-m3 (inside the worktree, removed with `cargo clean --target-dir target-m3` at the end).

## Progress
- 2026-11-30 08:24 read: plan-p3 rev 5 (M3 row, Architecture mon_detect/mon_digest, AC-M3, Order), threat model p3 (SEC-M2, SEC-M11, SEC-M13), D114, USER-13, USER-8, BASE §3 incl. BASE-55, M1 code (mon_model.rs, mon_store.rs), monitor-scan.py FLAGS + entries.
- 08:30 tests first: mon_detect.rs (API + 17 tests, `detect` returns no leads), mon_digest.rs (API + 15 tests, bodies stubbed: redact = identity, number_lines/render empty, write/folder_name Err, cleanup/sweep nothing).
- red: `cargo test -p vr-ide --lib -- orch::mon_detect orch::mon_digest` → `test result: FAILED. 4 passed; 28 failed`. The 4 that passed red are negative cases the stubs satisfy by doing nothing (`ordinary_text_is_not_redacted`, `bad_run_dirs_and_copy_paths_are_refused`, `hostile_lines_stay_leads_of_their_own_kind`, `nothing_found_is_no_lead`); each guards against over-matching once the code exists.
- 08:40 code: mon_detect (9 FLAGS + 8 native detectors), mon_digest (redaction set, fold/sanitize, caps, render, fd-based 0700/0600 folder, copies, cleanup, sweep). place_audit_tests.rs: one LOCAL_STATE line for `orch/mon_digest.rs` (added line only; outside the row's files, same as M1 did for mon_store).
- first green run: 50 passed, 1 failed — a test slice bug (`lines[..11]` still held the L11 command; meant `..10`), test fixed, code unchanged.
- green: `-- orch::mon_detect orch::mon_digest place_audit` → `test result: ok. 51 passed; 0 failed`.
- fmt: `cargo fmt --check` showed diffs only in mon_detect.rs / mon_digest.rs; `rustfmt --edition 2024` on those two files only (BASE-38); recheck clean (no output).
- clippy: first run `type_complexity` on the token rule table → `type TokenRule`; rerun `cargo clippy -p vr-ide --all-targets -- -D warnings` exit 0.
- lib: `run-heavy.sh cargo test -p vr-ide --lib` → `test result: ok. 2178 passed; 0 failed; 13 ignored`.
- remote_guard: `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed` (218.11s).
- cleanup: `cargo clean --target-dir target-m3` → `Removed 9047 files, 6.0GiB total`. `git status`: only the 3 files below changed.

## Fix round 1 (review CHANGES_REQUESTED)
- F2 whole-digest cap: `DIGEST_MAX` 256 KiB chars; leads ≤ `LEADS_TOTAL_MAX` (later ones counted "- N more leads omitted"), rejections ≤ `REJECTIONS_TOTAL_MAX` (oldest counted "- N older rejections omitted"), lines held to 60k in render too (count in the "older lines dropped" header), target texts get what is left, each whole or counted "- N target texts omitted". Tests `the_whole_digest_is_capped_and_omissions_counted`, `lines_handed_in_beyond_the_cap_are_dropped_oldest_first`.
- F3 `RunFacts::rule_counts` + `pub fn count_rule_ids(file)` (M6a fills it from the whole rule-violations.md); a tail id whose whole-file count is ≥ 2 is a lead. Test `a_rule_logged_in_an_earlier_scan_and_again_now_is_a_gap_candidate`.
- F4 `named_values` replaces the upper-case env rule: any name (any case, `_`/`-`/`.` parts) with a part holding secret/password/passwd, `pwd`, or ending in token/key, in `=`, `:` and JSON forms (`aws_secret_access_key`, `--token=`, `apiKey`, `x-api-key`; not `max_tokens`). `redact`/`has_secret` remove control/ESC/BIDI first. 8 new redaction cases + `has_secret_sees_through_control_characters`.
- F5 tests: `recorded_fixture_lines_give_their_leads` (lines as M2's `tool_line` renders its leader/subagent fixtures; M2's testdata is not in this branch, so the lines are inline), `the_workaround_window_is_exactly_ten_lines` (10 → lead, 11 → none), `every_detector_has_its_severity` (all 17), KIND_DENIAL permission case.
- F6 commands matched by basename and inside backticks, `$(…)`, `bash -c "…"`, `/usr/bin/python3 - <<`, `python3.12`; table cases added per detector.
- red: not re-run for this round (the first-round code was not kept aside); each new case asserts behaviour the round-1 code lacked (no `rule_counts`, no name parts, no basename/quote splitting, no whole cap).
- verify: `-- orch::mon_detect orch::mon_digest place_audit` → `ok. 58 passed; 0 failed`; `cargo fmt --check` clean after `rustfmt --edition 2024` on my two files; clippy `-D warnings` exit 0 (after a `manual_range_contains` fix in a test); `--lib` → `2182 passed; 3 failed` — `blame_column_tests::a_file_over_the_cap_says_too_large_once`, `orch::watchdog::tests::stall_tick_kills_only_the_silent_child_and_leaves_others`, `remote_ai_tests::remote_ai_server_session_reads_no_local_account_state` (not mine: no mon_* code, run took 287s vs 61s under load from parallel builds; rerun of the three: the first two pass, remote_ai still times out on its 10 s "FAKE ready" wait; it passed in round 1's full run with the same code outside mon_*); remote_guard → `ok. 11 passed` (504s); `cargo clean --target-dir target-m3` → removed 6.0GiB.

## Files
- `crates/vr-ide/src/orch/mon_detect.rs` (detectors + 17 tests)
- `crates/vr-ide/src/orch/mon_digest.rs` (redaction, lines, render, folder, cleanup + 16 tests)
- `crates/vr-ide/src/place_audit_tests.rs`: one LOCAL_STATE entry `orch/mon_digest.rs` (scope deviation, lines added only: the audit refuses every unmarked `rustix::fs`/`std::fs` line; the digest folder is vr-ide's own run-dir state)

## Design notes for later rows (M2, M4, M6a)
- Line contract (M2/M6a must map events to it): tool call → kind `tool` (`mon_detect::KIND_TOOL`), text `<Tool>: <body>`, an Agent spawn as `Agent[vr-team:<role> model=<m>]: …`; failed tool result → `error`; refusal → `denial`; ok result → `result`; team-file lines carry the file name as actor (`rule-violations.md`).
- `mon_detect::detect(&[DigestLine], &RunFacts)`: run on the numbered lines from `mon_digest::number_lines`, so lead line ids are digest ids. Board/heavy/ask detectors read typed `RunFacts` (RowFact, HeavyFact, AskFact) the runtime fills; each fact may name its digest line.
- `mon_run` flow: `number_lines(raw)` → `detect` → `write(run, &Digest{..}, copies)` → spawn → `cleanup(run, scan, stage)`; `sweep(run)` at start removes leftovers (USER-8). `write` refuses an existing scan folder.
- M4: `mon_digest::has_secret` is the plan's secret-pattern check ("the same set").
- "Ten FLAGS": `monitor-scan.py` has nine regexes and the plan lists nine names; all nine ported (`pgrep_pkill` covers killall). Recorded, not invented.
- Target base texts are kept exact in a `~` fence (not redacted: destination base, and the draft needs exact `old` text); rejection reasons are folded, redacted, capped.

## Reuse
| Need | Looked in | Result |
|---|---|---|
| control/BIDI char test | ui/safe_text.rs `is_unsafe_char` | reused |
| 0700 run dir check | orch/mcp.rs `check_run_dir` | reused |
| euid | orch/peer.rs `euid` | reused |
| board status | orch/board.rs `Status` | reused |
| no-follow private dir/file | orch/mon_store.rs `open_dir` (private) | pattern only — new `private_dir` / `write_new` |
| regex | Cargo.toml | none in vr-ide; hand matchers (no new dependency) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: mon_detect.rs, mon_digest.rs + one LOCAL_STATE line (noted) |
| BASE-2 | pass | M1 types unchanged; Lead/DigestLine used as defined |
| BASE-3 | pass | red run 4 passed / 28 failed before the code |
| BASE-4 | pass | outputs above |
| BASE-5 | pass | every cargo run through run-heavy.sh; nothing left running |
| BASE-6 | pass | English code and notes |
| BASE-9 | pass | no-follow, owner, mode checks; secrets redacted |
| BASE-10 | pass | related tests + guards only |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-14 | pass | background runs, turn ended while waiting |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | this file from the start |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | fmt --check, clippy -D warnings, lib tests, remote_guard |
| BASE-38 | pass | rustfmt on my two files only |
| BASE-54 | pass | target-m3 in the worktree, cleaned |
| BASE-55 | pass | detection, severity, caps, redaction, cleanup all in code |
| AC-M3 | pass | table test per detector; hits are leads only |
| SEC-M2 | pass | hostile ESC / fake header / ignore-previous tests; caps |
| SEC-M11 | pass | cleanup + sweep tests |
| SEC-M13 | pass | one redaction case per pattern (27 cases) |
| USER-8 | pass | folders removed after a scan; sweep for leftovers |
| USER-13 | pass | no model decision in either module |
n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12, 13, 15, 17, 18, 20..23, 26..37, 39..53 (not exercised: no removal, UI, data, remote or runtime flow) · COST (no e2e or whole-suite beyond the guard)
