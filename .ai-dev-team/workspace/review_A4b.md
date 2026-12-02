# Review A4b: welcome ACCOUNTS block (C3b), code + design QA

Verdict: CHANGES_REQUESTED (1 major, 3 minor)

## Files read
welcome_accounts.rs read; welcome.rs read; en.toml, vi.toml read; welcome_tests.rs (accounts_block) read in part (grep + the asserts quoted above); 6 new welcome_accounts_* snapshots read (en/vi 120x36, 80x24, multi-root en/vi); 5 ai_view_tests 120x40 snapshots read as diffs; qa-artifacts/A4b t-{en,vi}-{120x36,80x24,40x12}-idle.txt read.

## Findings

[major] welcome_accounts.rs:NAME_MAX (16) / draw name_w, render: snapshots welcome_accounts_*_120x36 and t-en-120x36-idle.txt, name column of the right/left block
Scenario: account names may be 32 chars (accounts::NAME_MAX) and the row shows `claude@` + name. Accounts `work-2025-q1` and `work-2025-q2` (or `team-alpha-1/2`) both clip to `claude@work-20…` / `claude@team-al…`: two identical rows with different states (one limited, one fine); the user cannot tell which account is which. The cap is also applied at 120 wide, where the block has 58 columns and the longest row uses about 52 only with the widest state text; at 120 the cap costs nothing to lift.
Fix: cap = min(longest name, width/2) only (drop the fixed 16), or raise it to about 24 and clip in the middle (`claude@wor…q1`) so the distinguishing tail stays. Add a test with two names sharing a 16-char prefix. (A USER-3 choice; the developer's cap trades uniqueness for a few columns, the user decides if kept.)

[minor] welcome_accounts.rs:candidates / draw, render: welcome_accounts_vi_80x24.snap and t-vi-80x24-idle.txt, row `claude@work`
Scenario: at 80x24 vi the room after the name is 20 cells and `bị giới hạn đến 11:42` needs 21, so the row falls to `bị giới hạn` and the reset time (the only fact the user wants from a limit row) is lost; en fits (`limited until 11:42`, 19). Fix: gap after name 1 instead of 2 when the row is tight, or a middle form `giới hạn đến 11:42` between the full and short forms in vi.

[minor] welcome_accounts.rs:candidates, render: light theme, all sizes (`not used yet`, `usage not reported`, `reset`, `as of`)
Scenario: state words are drawn in `p.dim`, which the spec (conflict 4) accepts for labels only; in light dim is 3.95:1 on white, below 4.5:1 for information text. Fix: use `p.text` for `usage not reported` / `not used yet` and `as of`; keep dim for the separators and the `reset` label.

[minor] welcome_accounts.rs:rows (I/O per frame), cost, not a hard stall on a local disk
Scenario: every welcome frame (monitor tick plus every mouse/key redraw) runs on the UI thread: the state file open+read (up to STATE_MAX), and `accounts::for_tool` twice (claude, codex), each doing read_index (open+read) and `folders` (read_dir + lstat per entry + lstat per folder). That is about 2 x (N+3) + 2 syscalls per frame, duplicated for no reason. The opens are NONBLOCK and take no lock, so a busy lock file cannot stall it, but a state dir on NFS/FUSE/a sleeping disk makes each frame wait, and the welcome is the screen shown at start. Uncertain: depends on where the state dir lives.
Fix: read once per refresh, not per frame: cache (rows, now) in App for about 1 s (or until a state write / account add/remove event), and call `folders` + `read_index` once for both tools (one pass splitting by tool). Keep `now` live so `reset` and `as of` stay right (re-derive rows from the cached known/entries each frame, or cache only the file reads).

## Passed (checked)
- C3b at 120x36 en/vi: block under RSS after one blank row, aligned with SYSTEM/VR-IDE rule x; 80x24: rule + rows on the left under RECENT (RECENT keeps 3 in the snapshot, 1 account row, tail `4 · ! 2` only when hidden rows hide problems; `4` in the real run where nothing is hidden); 40x12: none; multi-root: accounts left bottom, week strip right (D91). Vi text fits at 120 and in the multi-root snapshot; no clipping of Vietnamese seen.
- Sort (active, problems, rest; stable) and tail logic read in code and tests; login needed beats limit; `limited until` / `limited` for a guessed end; codex `signed in · usage not reported`; `not used yet`; past reset reads `5h 0% reset` with the windows through `Window::at` (BASE-53, test a_reset_that_passed...); `as of` after 600 s, dropped before the percentages.
- D97 wording `5h` / `wk` / `tuần` from tabs.usage_* accepted; own-config row only when no named account and seen or active (D63/D71) accepted; `Dec 3` in vi reset times is the existing reset_clock format (pre-existing, not this task).
- ai_view 120x40 snapshots: the 5 diffs change only the rows where the block now sits left of the calendar (empty before); picker/menu overlays untouched.
- i18n: every key literal in the call sites; en and vi both have the 9 keys.
- Test hook `TEST_ROWS` is cfg(test) only. Evidence of the developer: before/after .ans and real --tui dumps read; no mutation of the project tree by this review (BASE-50).

## Rule check A4b
| Rule | Result | Note |
|---|---|---|
| BASE-53 reset reads as reset | pass | window() uses at(now); test present |
| BASE-50/51/54 scratch and worktree | pass | orig + cmp noted, own worktree |
| REAL | pass | real --tui dumps en/vi, 3 sizes, real state |
| COMPACT (text fit) | fail | minor vi 80x24 time dropped; major name cap ambiguity above (intent: nothing misleading) |
| D63, D71 own-config row | pass | rows_from |
| D91 RECENT keeps 3 at 80x24 | pass | snapshot |
| D92, D97 | pass | wording and data source |
| USER-2 terminal-only | pass | .txt/.ans evidence |
| USER-3 developer choices | fail | 16-char cap: major finding above; others accepted |
| COST | pass | one snapshot regeneration claimed; not re-verified |

CHANGES_REQUESTED

## Round 1 re-check
Files read: welcome_accounts.rs, i18n en/vi, welcome_tests.rs (names test), 4 changed snapshots, r1 dumps (t-en/vi-120x36, t-vi-80x24).

1. Name cap (was major): fixed. Column is min(longest, (width-2)/2), middle clip keeps `q1`/`q2`; test covers 58 and 36 wide. Pass.
2. vi 80x24 limit time (was minor): fixed. r1/t-vi-80x24-idle.txt shows `giới hạn đến 12:04`; ladder `until` -> `→` -> word. Pass.
3. Light theme (was minor): information words, rule count and `as of` now `text`; dim kept for window labels, gaps, `·`. Pass.
4. Per-frame I/O (was minor): 1 s thread-local cache of known + folders; `now`, resets, as-of, limits derived per draw, so clock-dependent text stays live; tests bypass the cache. The two gaps are acceptable: two folder scans per second is bounded (about 2 x (N+3) syscalls once a second instead of every frame), and a write from this or another window showing within 1 s is not a defect for a display-only block. A hang on NFS still costs one stall a second; unchanged residual risk, not a blocker. Optional later: a single scan once accounts exposes the index.
5. `5h reset` instead of `5h 0% reset`: accepted. The 0% was the `Window::at` guess (another machine may have used the window), the word states what is known, it is shorter so it survives narrow rows, and every form shows it. Cell reads the same in en and vi (`đã reset`).
6. D99 sort (active, login needed, limited, rest): code and test match; real dumps show codex@team (login) above claude@work (limited) above alpha. The `! M` tail still counts hidden login/limited rows (problem() unchanged). Pass.
7. Signed-in codex short form is `signed in`, never `not used yet`. Pass.
8. i18n: new key `acct_limited_to` in en and vi, calls literal. No new overflow seen at 120x36 en/vi and 80x24 vi.

No new findings. APPROVED
