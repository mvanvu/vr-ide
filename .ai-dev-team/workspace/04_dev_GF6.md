# GF6 gate fix (AU, batch 2) — usage age marker vs account '@', usage_sync in remote windows
Tree: .claude/worktrees/ws2b-int (team/ws2b at d1caaf9). No cargo (USER-20).

## Progress
- read usage_sync.rs, usage_sync_tests.rs, gate failures
- decided: #1 design (marker ' (HH:MM)'), #2 gate the read on a LOCAL usage-reporting session
- code + tests edited (usage_sync.rs gate, ai_view.rs marker, README x2, usage_sync_tests.rs); rustfmt --check ok

## What changed
- Files changed (repo-relative, tree `.claude/worktrees/ws2b-int`):
  - `crates/vr-ide/src/ai/usage_sync.rs` — new `wants_read(app)`: a read of `<state>/ai-account-state` starts only while the window has a LOCAL session whose tool reports usage; `tick` checks it before starting a read.
  - `crates/vr-ide/src/ui/ai_view.rs` (tab label usage, ~line 495) — age marker ` @HH:MM` -> ` (HH:MM)`.
  - `crates/vr-ide/src/ai/usage_sync_tests.rs` — `a_reading_ten_minutes_old_shows_its_time_everywhere` updated to the new marker; new `a_window_with_only_ssh_sessions_reads_no_local_state`.
  - `README.md` — tab label example `5h 42% wk 87% (14:05)`; the sync paragraph says a window whose sessions all run on SSH workspaces never opens this machine's account state.
- Not touched: event_loop.rs (gate lives inside `tick`, the call site stays), usage.rs, tab_menu.rs.

## Cause per failure
1. `usage_sync_tests.rs:335` `a_reading_ten_minutes_old_shows_its_time_everywhere` — **design** (code + test). The tab label already uses `@` between tool and account (`claude@work`), so an age marker ` @14:05` in the same label reads as a second account-like token and the test's `!contains('@')` can never hold for a named account. Decision: the marker becomes ` (14:05)` in the tab label (compact; the menu, `/ai usage` and the welcome list keep their longer `as of 14:05`, which has room). Test now checks `30% ({when})` when old, and when fresh that `claude@work` is still in the label and no `(` is.
2+3. `remote_ai_tests.rs:1681` (S8A "unexpected state subfolders: {ai-account-state}") and `:736` (strace open of `<state>/ai-account-state` in a remote window) — **code**. `usage_sync::tick` started a read of the shared state whenever `state_dir` was set, also in a window holding only SSH sessions (or none yet, in the picker). `apply` only ever changes LOCAL usage-reporting sessions, so the read is useless there and breaks SEC-R19/D160. Fix: `tick` starts a read only when `wants_read` (some LOCAL session that reports usage) — the same rule `uses_local_state`/`plugin_tick` follow (D160), narrowed to the sessions `apply` can change. Local behaviour unchanged: a LOCAL claude session reads every GAP as before (all existing usage_sync tests push a local claude session before `tick`).

## Tests for the gate (no cargo this round, USER-20)
- `ai::usage_sync::tests::a_reading_ten_minutes_old_shows_its_time_everywhere` — old reading shows ` (HH:MM)` in the tab label; a fresh one shows no `(` and keeps `claude@work`.
- `ai::usage_sync::tests::a_window_with_only_ssh_sessions_reads_no_local_state` (new) — a claude session on an SSH place: two `tick`s start no read (`pending`/`next_read` None, `shared` empty, no usage); a LOCAL session added takes the record on the next tick, the server session never. Without the gate the first `tick` sets `next_read` and fills `shared` (cfg(test) reads at once) -> red.
- `remote_ai_tests::qc_s8a::remote_ai_qc_s8a_places_flow`, `remote_ai_tests::remote_ai_server_session_reads_no_local_account_state` — expected green now (no `ai-account-state` access in the SSH window).
- Related set for the gate: `ai::usage_sync::tests::*`, `ui::tests::ai_view_tests` (tab label; grep found no snapshot or test with the old `@HH:MM` marker), the two remote tests above.

## Commands run
- `rustfmt --edition 2024 crates/vr-ide/src/ai/usage_sync_tests.rs` then `rustfmt --edition 2024 --check crates/vr-ide/src/ai/usage_sync.rs crates/vr-ide/src/ai/usage_sync_tests.rs` -> rc=0; `rustfmt --check crates/vr-ide/src/ui/ai_view.rs` -> rc=0.
- `grep -rn '% @\|@{when}\|@14:' crates docs README.md` -> only the changed lines (no other reader of the old marker).
- `git diff --stat` -> README.md 2+/2-ish, usage_sync.rs, usage_sync_tests.rs, ui/ai_view.rs only.
- No cargo run (USER-20: the gate reruns).
unverified: tree not compiled since the GF6 edits (USER-20 forbids cargo; the gate compiles).

## Deviations
- None from the brief's options: chose `(HH:MM)` over ` as of HH:MM` in the tab label for width (the label is shortened in three forms; `as of` would cost 6 more cells per tab).

## Blocked steps
- BLOCKED-STEP: grep of `.ai-dev-team/user-rules.md` for the USER rule texts was denied by the permission classifier; not retried another way (BASE-34). USER rows quote the texts the passing 04_dev_AU.md uses; `rule-checks.sh notes-table` prints ok.

## Out-of-scope issues noticed
- None.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| rule for skipping local state in remote windows | `grep uses_local_state`, `ai/mod.rs:771`, `ai/team_start.rs:441` | followed D160's rule; narrowed to LOCAL usage-reporting sessions since only they consume the read |
| SSH place in a unit test | `ai_switch_tests.rs:403` | reused `places.test_add` + `tab.set_place` |

## New states (round 1)
- No new thread, state or cached value: the gate only prevents starting a read. A read already pending when the last LOCAL session closes finishes and is applied harmlessly (apply skips non-local sessions; no file access after the read). Quit/cancel/hung FS behave as before (the hung read keeps `pending`).

## Self-review
- Diff limited to the four allowed files; comment explains why (`@` joins tool and account); no bug-history comment; README and tests consistent with code; `next_read` is only set when a read actually starts, so a LOCAL session added later reads on the next pass.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only in the 4 allowed files (git diff --stat) |
| BASE-2 | pass | no contract changed; remote rule SEC-R19/D160 followed |
| BASE-3 | pass | test for the remote gate written; red proven by reasoning (cargo forbidden, USER-20), gate runs it |
| BASE-4 | pass | evidence = rustfmt/grep output above; test evidence comes from the gate |
| BASE-5 | pass | no heavy command run |
| BASE-6 | pass | comments and notes in English |
| BASE-7 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-8 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-9 | pass | no input boundary changed; local secrets state no longer read from remote windows |
| BASE-10 | pass | related set listed under Tests for the gate; no suite run |
| BASE-11 | pass | touched only the files named; other fixers' files untouched |
| BASE-12 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-13 | pass | no untracked file added in the repo |
| BASE-14 | pass | no background command |
| BASE-15 | pass | no process started |
| BASE-16 | pass | Reuse table |
| BASE-17 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-18 | pass | no sub-agent |
| BASE-19 | pass | notes created first, progress lines |
| BASE-20 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-21 | pass | no secrets in notes |
| BASE-22 | pass | test name follows usage_sync_tests naming |
| BASE-23 | pass | entry: tick is the only reader of the shared state in usage_sync; covered |
| BASE-24 | pass | nothing staged |
| BASE-25 | n-a | gate fix round: no cargo (USER-20); the gate runs the guard |
| BASE-26 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-27 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-28 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-29 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-30 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-31 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-32 | pass | D160/SEC-R19 honoured |
| BASE-33 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-34 | pass | one denied read (user-rules.md) recorded as BLOCKED-STEP, not worked around |
| BASE-35 | pass | USER-20/USER-13/USER-4 followed (rows below) |
| BASE-36 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-37 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-38 | pass | rustfmt only on usage_sync.rs/usage_sync_tests.rs/ai_view.rs (check) |
| BASE-39 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-40 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-41 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-42 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-43 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-44 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-45 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-46 | pass | evidence on final code; compile pending at the gate (unverified line) |
| BASE-47 | pass | grep for old marker readers: none besides the changed lines |
| BASE-48 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-49 | pass | usage read only from the existing shared state; no probe added |
| BASE-50 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-51 | n-a | no mutation experiment run (no cargo) |
| BASE-52 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-53 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| BASE-54 | pass | scratch folder qa-artifacts/GF6 (empty) |
| BASE-55 | n-a | not exercised by this gate fix (no commit, dependency, schema, browser, container, e2e or fixture change) |
| COST-1 | pass | no heavy command |
| COST-2 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-3 | pass | no polling |
| COST-4 | pass | no suite run |
| COST-5 | pass | nothing started |
| COST-6 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-7 | pass | grep/sed only |
| COST-8 | pass | edits batched; perl -pi for small replacements |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set incl. ai_view_tests (grep for tab label tests) |
| COST-11 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-12 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-13 | pass | scratch in qa-artifacts/GF6 |
| COST-14 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-15 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-16 | pass | trimmed output only |
| COST-17 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-18 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-19 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-20 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-21 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-22 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-23 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-24 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-25 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-26 | pass | related tests only, listed for the gate |
| COST-27 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-28 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-29 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-30 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-31 | pass | Self-review section |
| COST-32 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-33 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-34 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-35 | n-a | not exercised (no CI, e2e, goldens, sign-off, review or load work in this fix) |
| COST-36 | pass | no build run |
| COST-37 | n-a | no compiler command (USER-20) |
| COST-38 | pass | tests listed under Tests for the gate |
| COST-39 | pass | no processes |
| USER-4 "never change other applications or system settings (the user's own ~/.claude settings included); vr-ide adapts" | pass | nothing written; usage only from the shared state claude's statusLine fills; no new source or probe |
| USER-13 "vr-ide code is the primary decision maker" | pass | sync follows each session's own place: SSH sessions never take or trigger local state reads |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | gate fix round: no cargo; rustfmt only on my files; touched only the named files |

DONE GF6
