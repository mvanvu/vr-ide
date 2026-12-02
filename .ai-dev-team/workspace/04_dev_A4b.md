# A4b — Welcome ACCOUNTS block (C3b)

## Files
- crates/vr-ide/src/ui/welcome_accounts.rs (new view; rows from limits::known + accounts::for_tool, draw)
- crates/vr-ide/src/ui/welcome.rs (mod, right_column returns its end row, placement in `columns`)
- crates/vr-ide/src/i18n/{en,vi}.toml (welcome.section_accounts, acct_*)
- crates/vr-ide/src/ui/tests/welcome_tests.rs (mod accounts_block: 9 tests, 6 snapshots)
- snapshots: 6 new welcome_accounts_*; 5 ai_view_tests 120x40 snapshots changed (the welcome behind the AI picker/menu now shows the block, rows that were empty).

## Behaviour (USER-3 choices where C3b is silent)
- Placement: calendar page at left-bottom -> accounts under the monitor (right, rule + up to 7 rows, blank row after RSS). Week strip on the right (80x24, multi-root) -> accounts at the left bottom with the rows that are free (80x24: rule + 1 row, RECENT keeps 3: D91). 40x12: none. R28w: no layout room reserved (ui-spec plans none); the SSH entry goes in START.
- Rows: active `▶` first, then limited / login needed, then the rest (stable). Rule tail `4`; `4 · ! 2` only when rows left out hide problems.
- States: login needed (crit) beats limit; `limited until HH:MM|Dec 3 HH:MM` (warn; guessed end -> `limited`); claude usage `5h 63% →15:00   wk 41% →Dec 3 15:00`; codex `signed in · usage not reported`; never seen `not used yet`; claude signed in without windows `signed in`.
- Reset passed -> `5h 0% reset` (Window::at, BASE-53), never the stale percent. Stored limit in the past is not shown.
- "as of HH:MM" (date form after a day) when usage is >10 min old; kept before the reset times when width is short.
- Wording: `5h` / `wk` (vi `tuần`) from tabs.usage_* (D97), not the mock's `7d`.
- Own-config row (`claude`, `codex`) only when the tool has no named accounts and it was seen or is active (D63/D71).
- Ladder of shorter forms drops, in order: as-of/resets, then to the window nearer its limit; name column capped at 16 / half the width.
- Cost: reads the small state file + accounts dir per welcome frame (welcome only; read-only).

## Evidence
- Welcome tests: 75 passed; whole crate `run-heavy.sh cargo test -p vr-ide`: 1550 passed 0 failed (qa-artifacts/A4b/crate.out; first run had 1 flaky remote_file test under load, passes alone and in the rerun).
- Guard: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy (`bash -c '...'`): exit 0 (qa-artifacts/A4b/guard.out).
- Real --tui (USER-7), debug build, throwaway HOME/state, 3 accounts (claude@alpha usage, claude@work limited, codex@team login needed): qa-artifacts/A4b/t-{en,vi}-{120x36,80x24,40x12}-idle.txt (driver tui.py). Also showed one bug in my first pass: i18n keys must be literals (fixed).
- Renders before/after, en/vi, dark/light, 3 sizes: qa-artifacts/A4b/{before,after}/*.ans (temporary dumper test; welcome_tests.rs restored from welcome_tests.rs.orig + cmp ok, BASE-51).
- Not run: active `▶` on the real build (needs a live claude session; covered by tests/snapshots; real run had none active).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| state read | limits::known | reused |
| reset/clock text | usage::reset_clock, account_name, reports_usage | reused |
| tab words | tabs.usage_5h/usage_week | reused |
| PTY driver | A4a/replay.py | copied, added REP/ECH and split-sequence handling |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE, BASE-14/15/25/38/51/54 | pass | background runs, guard as written, rustfmt on own files, copy+cmp, scratch in qa-artifacts/A4b |
| COST (8/13/15) | pass | snapshots regenerated once after final code |
| REAL, COMPACT (text fit) | pass | real data/renders, ladder of fits, tests at 64x16..200x60 |
| D63, D79, D91, D92, D97 | pass | tests above |
| BASE-53 | pass | a_reset_that_passed_reads_as_reset_not_as_the_old_percent |
| BASE-54 | pass | own worktree target |

## Fix round 1
1. Names: NAME_MAX removed; the name column is min(longest, width/2 - marker). A name that still does not fit is cut in the middle (`claude@wo…25-q1`) so the differing end stays. Test `names_sharing_a_long_prefix_are_told_apart` (whole at 58 wide, distinct `q1`/`q2` at 36).
2. Working codex falls back to `signed in`, never `not used yet` (test `a_signed_in_codex_never_reads_not_used_yet`).
3. A past window reads `5h reset` in every ladder form (the 0 % is only "started again"; another machine may have used it, and `5h 0%` alone does not say reset). Shorter than `5h 0% reset`, so it survives narrow rows and stays ahead of `as of`. Test `a_reset_window_says_reset_beside_a_stale_as_of`.
4. D99 sort: active, login needed, limited, rest (`rows_from` is pub(crate); test `login_needed_sorts_before_limited_and_the_active_stays_first`).
5. Limited ladder: `limited until 17:20` -> `limited →17:20` -> `limited`; vi `giới hạn đến 12:04` (18 cells) / `giới hạn →12:04`. Real vi 80x24 shows the time (r1/t-vi-80x24-idle.txt). Test `the_vietnamese_limit_keeps_its_time_at_80x24`.
6. Information words (`usage not reported`, `not used yet`, `as of`, `reset`, rule count) use `text`; dim stays for window labels, gaps and the `·` marker.
7. Cache: thread-local scan of `limits::known` + account folders, at most once per second (not in tests); `now`, resets, as-of and limits are worked out per draw from the cached records. Not done: a single folder scan for both tools (`accounts::read_index` is private, accounts.rs is read-only here; the cache makes it 2 scans per second) and invalidation on an own state write (a write shows within 1 s).
Snapshots: 4 welcome_accounts snapshots changed (order), regenerated once after the code was final; 125 tests of ai_view/i18n/welcome passed.

Commands (qa-artifacts/A4b/r1/): `cargo test -p vr-ide welcome` (inside the 125 above); whole crate via run-heavy `cargo test -p vr-ide`: 1555 passed, 0 failed (r1/crate.out). Guard via run-heavy, `bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`: exit 0 (r1/guard.out).
Renders: r1/after/*.ans (en/vi, dark/light, 120x36, 80x24, 40x12; temporary dumper, welcome_tests.rs restored + cmp ok), r1/t-{en,vi}-{120x36,80x24}-idle.txt from the real --tui debug build. Nothing left running.
