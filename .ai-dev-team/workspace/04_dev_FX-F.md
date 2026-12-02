# FX-F Gate 1 fix round 1: forget / uninstall
- worktree: .claude/worktrees/fx-f (team/fx-f from a68c8b2), side be, mode fix
- Files changed: crates/vr-remote/src/ssh/scripts.rs (tests only), crates/vr-ide/src/remote_forget_tests.rs, crates/vr-ide/src/remote/forget.rs (4 audit comments, no logic change), crates/vr-ide/src/i18n/en.toml + vi.toml (`rforget.helper_in_use` only)
- Tests added: `forget_uninstall_script_refuses_a_home_writable_by_others` (vr-remote), `forget_code_scan_still_finds_a_dot_ssh_path`, `forget_in_use_notice_names_both_reasons` (vr-ide)
- Product logic: unchanged. The script, forget.rs code paths and session loading are as S15 / ssh-ws made them.

## Progress
- inputs read (GATE1 section, S15 notes, D213, D215, logs in qa-artifacts/gate1)
- merge check: `git diff a68c8b2^2 a68c8b2` is empty for forget.rs, remote_forget_tests.rs and scripts.rs, and session.rs differs from ssh-ws only by the VIEW_MONITOR lines: the merge lost or mixed nothing in this area. S15 ran in batch mode (compile only), so these tests had never run before gate 1.
- red replayed with the reporter's commands (BASE-37): vr-remote forget_uninstall 4 FAIL (exit 42), vr-ide remote_forget 5 FAIL
- probe: the same vr-remote command under `umask 022` → 4/4 pass (qa-artifacts/FX-F/probe_umask022.log): the cause is the run's umask 002
- edits, rustfmt --edition 2024 (workspace edition) on the 3 .rs files
- mutation run (copies in qa-artifacts/FX-F/*.fixed): both new tests red, then restored by cp, cmp identical
- green run: 4 test commands, clippy (+ `--keep-going` rerun), fmt check

## Per finding

### 1. remote_forget_tests x5
Two causes, both in the tests, none in product code:
- a) 4 tests (`forget_removes_every_vr_ide_record_of_the_target`, `forget_a_disconnected_place_says_the_helper_stays`, `forget_finds_the_recovery_copies_of_a_saved_place_not_connected_yet`, `forget_of_an_old_entry_says_its_recovery_copies_cannot_be_matched`):
  - Root cause: they wrote the session file with `fs::write`. Under this machine's umask 002 that gives mode 0664.
  - `session::load` → `refused()` ignores a session file with `mode & 0o022 != 0` ("writable by others"). This is a security check and stays.
  - So no `[[ssh]]` place was restored: `places.all()` was empty → "index out of bounds, len 0" / "two restored places: []".
  - Fix: a test helper `write_session(dir, body)` writes the file 0600 with `create_new`, as vr-ide itself writes it. The same pattern as `session_tests::write_session`, which is private to that file. The assertions are unchanged.
- b) `forget_leaves_dot_ssh_untouched` ("forget.rs names .ssh"):
  - Root cause: the source scan looks for `.ssh` anywhere in forget.rs code. That matches the S2 place accessor `app.places.ssh(id)` (capabilities.md: `Places::ssh` / `ssh_mut`), which forget.rs calls 6 times and which names no folder. The expectation was stale against the agreed Places API (S2) and never ran before (batch mode).
  - D126 / D215 hold: forget.rs names no `~/.ssh`, known_hosts, home_dir, "HOME" or ControlPath.
  - Fix: `forget_code()` masks only the exact accessor calls `places.ssh(` / `places.ssh_mut(` before the same word search; the word list is unchanged.
  - Not loosened: `forget_code_scan_still_finds_a_dot_ssh_path` proves that `home.join(".ssh")`, `format!("{h}/.ssh/config")`, `"~/.ssh"` and a `.ssh` path on the same line as an accessor call are all still found, and that comment lines are still dropped.
- Red → green:
  - red (qa-artifacts/FX-F/red_remote_forget.log): `test result: FAILED. 8 passed; 5 failed` (545:14, 599:14, 328:9 "forget.rs names .ssh", 639:14, 182:9 "two restored places: []")
  - green (green_2.log): `test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 3006 filtered out`. That is the 13 S15 tests + 2 new, under umask 002.

### 2. vr-remote forget_uninstall x4 (exit 42)
- Root cause: the tests used the raw tempdir as `$HOME`. Under umask 002, `tempfile::tempdir()` makes it 0775.
  - The script's `w` → `o "$H/."` correctly refuses a `$HOME` that is writable by group (SEC-R1, module doc: "$HOME … writable by group/others without the sticky bit"), so every run exited 42 before any check of its own.
  - Not the helper_in_use logic, and not the merge. Proof: the same command under `umask 022` passes 4/4 (probe_umask022.log).
- Fix: a test helper `private_home(&tmp)` canonicalizes the tempdir and sets it to 0700. The 4 tests use it; each expected `(code, answered)` is unchanged.
- The script's refusal is now pinned whatever the umask: the new `forget_uninstall_script_refuses_a_home_writable_by_others` checks that a home at 0770 and at 0707 gives `(Some(42), false)` and removes nothing.
- Red → green:
  - red (red_vr_remote.log): 4 FAILED, `left: (Some(42), false) right: (Some(47), true)` / `(Some(48), false)` / `(Some(0), true)`
  - green (green_1.log): `test result: ok. 5 passed; 0 failed; ... 70 filtered out; finished in 2.25s`
- New test red proof (mut_vr_remote.log): with `o "$H/."` replaced by `:` in `checks!`: `left: (Some(0), true) right: (Some(42), false)` at scripts.rs:601. Restored by cp, cmp identical.

### 3. place_audit markers in remote/forget.rs
- Root cause: S15 added 4 audited lines on vr-ide's own recovery folder with no `// place:` marker. The QC log lists 281, 295, 297 (`.is_file()`) and 319.
- Fix: a `// place: local-state (…)` comment block right above each line (read_dir, symlink_metadata, the `.is_file()` on the metadata just read, remove_file). Each comment says why the line is safe: vr-ide's own recovery folder on this machine, never a server path, and a link is not followed.
- Red → green:
  - `place_audit_every_audited_line_is_marked`: red in gate1 rel_lib_place_audit.log (4 unmarked lines), green now (green_3.log: 21 passed).
- Still red: **`place_audit_marked_rows_match_the_marked_lines`**, which every new marker makes red until its `MARKED` row exists:
  `remote/forget.rs \`local-state\`: 4 marked lines, row 0`.
  - The row lives in `crates/vr-ide/src/place_audit_tests.rs`, which this brief forbids me to touch (another fix task owns it).
  - Row for the leader or the place_audit owner to add at merge, in path order between `places.rs` and `ui/ai_changes.rs`:
    ```
    // S15: Forget lists and deletes the place's copies in vr-ide's own recovery folder.
    ("remote/forget.rs", "local-state", 4),
    ```
  - With that row, the 22 place_audit tests pass. No other row changes.

### 4. D213 helper_in_use text
- en: `{target}: a vr-server is still running there: another vr-ide, or this place's helper still shutting down; the helper was left in place in {dir}`
- vi: `{target}: vẫn còn một vr-server đang chạy ở đó: một vr-ide khác, hoặc chương trình trợ giúp của nơi này vẫn đang tắt; chương trình trợ giúp được giữ nguyên ở {dir}`
- Placeholders are unchanged ({target}, {dir}); the call site is unchanged (forget.rs `tick`).
- Red → green: `forget_in_use_notice_names_both_reasons`.
  - red with the old toml (mut_remote_forget.log): `left: "bob@h: another vr-ide is still using the helper on the server, so it was left in place in ~/.vr-ide-server"`
  - green in green_2.log
- i18n set (green_4.log): `29 passed; 2 failed`. The 2 are `every_english_entry_is_used` and `every_key_a_call_site_names_has_an_english_entry`, both at `ai/monitor_tab.rs: line 689: the key is not a string literal`.
  - not mine: crates/vr-ide/src/ai/monitor_tab.rs, QC GATE1 group (7), owned by another fix task. Same error as the gate.

## Commands run (worktree, `CARGO_PROFILE_DEV_DEBUG=0`, all through run-heavy.sh, shared target gate1/target)
| # | Command | Result | Log |
|---|---|---|---|
| 1 | cargo test -p vr-remote -- forget_uninstall | ok, 5 passed | qa-artifacts/FX-F/green_1.log |
| 2 | cargo test -p vr-ide --lib remote_forget | ok, 15 passed | green_2.log |
| 3 | cargo test -p vr-ide --lib place_audit | 21 passed, 1 failed: marked_rows (needs the MARKED row above, a file not mine) | green_3.log |
| 4 | cargo test -p vr-ide --lib i18n | 29 passed, 2 failed: monitor_tab.rs:689 (not mine) | green_4.log |
| 5 | cargo clippy -p vr-ide -p vr-remote --all-targets -- -D warnings | rc 101: only `crates/vr-ide/tests/remote_guard.rs:2876:40 clippy::type_complexity` (QC group 12, not mine) | green_5.log |
| 5b | same with `--keep-going` (lint every other target past that one) | still only the remote_guard.rs:2876 error; vr-remote and the vr-ide lib + lib tests (my files) are clean | green_5b.log |
| 6 | cargo fmt --all --check | rc 1: hunks only in ai/monitor_tab.rs (3), orch/runtime/monitor.rs (2), orch/runtime/monitor_tests.rs (5), orch/watchdog.rs (2), place_audit_tests.rs (1), remote_lifecycle_tests.rs (27), tests/remote_guard.rs (11), vr-term/tests/pty.rs (1). 51 hunks, the same set as the gate; none in my files. Not fixed. | green_6.log |

## Deviations
- rustfmt ran with `--edition 2024`, not the brief's 2021: the workspace `Cargo.toml` sets `edition = "2024"`, so `cargo fmt` checks with 2024, and 2021 would sort imports differently.
- MARKED row not added (forbidden file); it is given above.

## Out-of-scope issues noticed
- Same umask cause, not in my files: `ai_team_cmds_tests` (QC group 8, "state folder … writable by group or others") fails the same way under umask 002. Every test that writes a session/state file or uses a tempdir as a private root with a plain `fs::write` / `tempdir()` depends on the run's umask. A follow-up could set `umask(0o022)` once in a test-harness setup, or give each fixture a private helper. Product checks are right to refuse.
- `rforget.ask_helper` (question text) was not reviewed for the D213 wording. D213 names only the notice.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| private session file writer | capabilities.md, `grep -rn 'fn write_session'` | `session_tests::write_session` is private to that file (not mine to change); a 10-line local helper in remote_forget_tests.rs with the same effect |
| private temp home | scripts.rs tests `private_dir` | a new `private_home` next to it (the tempdir exists already, so a chmod and not a mkdir) |
| audit marker form | place_audit_tests.rs `MARKERS`, `marker_of`, `scan_in` | `// place: local-state (…)` in the comment block right above each line |

## New states (round 1)
None: test fixtures, comments and one i18n string only. No thread, job or cached value added.

## Self-review
- Every oracle kept: each expected exit code, name list, notice text and `~/.ssh` byte-identity assertion is unchanged.
- The word scan is narrowed only by an exact accessor mask, and a self-test shows it still catches `.ssh` paths.
- forget.rs logic is unchanged: `git diff` shows 4 comment lines.
- Remote data deletion (the UNINSTALL script) is untouched; its refusal on an unsafe `$HOME` now has a test of its own.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset; `git status --short` shows the 5 files modified, unstaged |
| BASE-24 | pass | nothing staged; the leader commits |
| BASE-37 | pass | the reporter's exact commands replayed red before (red_vr_remote.log, red_remote_forget.log) and green after (green_1/2.log) |
| BASE-51 | pass | mutations from copies in qa-artifacts/FX-F (scripts.rs.fixed, en/vi.toml.fixed), restored by cp, `cmp` → "restored-identical" |
| COST-8 | pass | edits batched per file (perl for repeated lines, Edit for blocks); one background run for the 6 verify commands |
| COST-21 | pass | each red diagnosed once (umask probe, refused() read), no repeated probing; foreign reds recorded as not mine |
| COST-38 | pass | only the related filters of my files (forget_uninstall, remote_forget, place_audit, i18n), no full suite |
| USER-20 | pass | USER-20 "Rust builds never run in parallel and never per task" — this is a gate-1 fix round and the cargo commands are the ones the leader's brief named for it; each ran alone through run-heavy.sh (one slot), in sequence, never in parallel |
n-a: none

## Quick pass 1
- started: findings 1 (vi assert), 2 (mask anchor), 3 (literal key at the in-use test), snap.new cleanup
- Base for this pass: 12f263e (the approved FX-F commit). Every cargo command ran with `INSTA_WORKSPACE_ROOT=/home/rainy/DEV/vr-ide/.claude/worktrees/fx-f`, through run-heavy, one at a time.
- Changed file: crates/vr-ide/src/remote_forget_tests.rs only, run through `rustfmt --edition 2024`.

### 1. [minor] vi check in `forget_in_use_notice_names_both_reasons` — fixed
- The `{dir}` value is now `/opt/h` (no "vr-ide" in it). Both the en and the vi strings are compared whole with `assert_eq`.
- Red proof:
  - Dropped `, hoặc chương trình trợ giúp của nơi này vẫn đang tắt` in vi.toml (copy at qa-artifacts/FX-F/vi.toml.qp1-fixed).
  - Result (qp1_mut.log): `forget_in_use_notice_names_both_reasons ... FAILED`, `left: "bob@h: vẫn còn một vr-server đang chạy ở đó: một vr-ide khác; chương trình trợ giúp được giữ nguyên ở /opt/h"`. That is `14 passed; 1 failed`.
  - Restored by cp; `cmp` printed "vi-restored-identical". vi.toml is not in the diff.

### 2. [minor] Mask anchor — fixed
- `forget_code` now masks only `app.places.ssh(` and `app.places.ssh_mut(`. Every call in forget.rs has this form (lines 75, 134, 217, 252, 272).
- `forget_code_scan_still_finds_a_dot_ssh_path` stays green.

### 3. [gate] Non-literal i18n key — fixed
- Where: `forget_says_when_the_helper_is_in_use_or_not_removed` called `w.app.tf(key, &a)`.
- Change: the cases now carry `in_use: bool`. Each branch calls `w.app.tf("rforget.helper_in_use", &a)` or `w.app.tf("rforget.helper_failed", &a)` with a string-literal key. The assertion is unchanged; its message names the case.
- Static check of the file: `perl -ne 'print if /(?:\.|\b)tf?\((?!\s*"|Lang::)/'` finds only line 590, `w.app.tf(` wrapped onto the literal `"rforget.helper_shared"`. Every key in the file is now a literal.
- `cargo test -p vr-ide --lib -- i18n` (qp1_green_2.log): `29 passed; 2 failed`. Both failures are `ai/monitor_tab.rs: line 689: the key is not a string literal`.
  - not mine: crates/vr-ide/src/ai/monitor_tab.rs, QC group 7, owned by another task.
  - The scan stops at its first error, so this run cannot show by itself that remote_forget_tests.rs passes the scan.
- BLOCKED-STEP: an experiment to prove it at runtime was refused by the permission guard. The plan was a temporary, cp-restored change to monitor_tab.rs:689 so the scan could go past it. Nothing was changed: `git status` shows only remote_forget_tests.rs. Not worked around (BASE-34). That proof waits for the monitor_tab.rs fix (FX-M).

### Leftover snapshot files removed (untracked, another task's run), 19 files (list also in qa-artifacts/FX-F/qp1_snap_new_removed.txt)
crates/vr-ide/src/snapshots/: vr_ide__slash_tests__render_slash_list_80x24, vr_ide__terminal_right_tests__render_terminal_panel_right_120x40, vr_ide__terminal_tests__render_palette_terminal_commands_80x24 (.snap.new)
crates/vr-ide/src/ui/snapshots/: vr_ide__ui__tests__render_empty_project_80x24.snap.new
crates/vr-ide/src/ui/tests/snapshots/ (.snap.new): ai_view_tests__{ai_account_add, ai_hidden_notify, ai_panel, ai_picker, ai_picker_folder_step, ai_scroll_bar, ai_tab_menu, ai_tab_menu_remove, ai_usage}_120x40; orch_agent_tests__{orch_agent_dark, orch_agent_hostile_dark}_120x40; orch_board_tests__orch_board_dark_120x40; orch_monitor_tests__{orch_monitor_finding_detail_dark, orch_monitor_list_dark, orch_monitor_safety_detail_dark}_120x40 (each prefixed vr_ide__ui__tests__)
None was written again by this pass's runs: `git status --short` shows only remote_forget_tests.rs.

### Commands (quick pass 1)
| Command | Result | Log |
|---|---|---|
| cargo test -p vr-ide --lib remote_forget (vi mutated) | 14 passed, 1 failed (the expected red) | qp1_mut.log |
| cargo test -p vr-ide --lib remote_forget | ok, 15 passed; 0 failed | qp1_green_1.log |
| cargo test -p vr-ide --lib -- i18n | 29 passed, 2 failed, both monitor_tab.rs:689 (not mine) | qp1_green_2.log |
| cargo clippy --keep-going -p vr-ide -p vr-remote --all-targets -- -D warnings | the only error is tests/remote_guard.rs:2876 type_complexity (not mine) | qp1_green_3.log |
| cargo fmt --all --check | the same foreign files as before (monitor_tab 3, orch/runtime/monitor 2, monitor_tests 5, watchdog 2, place_audit_tests 1, remote_lifecycle_tests 27, tests/remote_guard 11, vr-term/tests/pty 1); none in my files | qp1_green_4.log |

Rule rows touched: BASE-51 pass (vi mutation from a copy, cp + cmp identical); BASE-34 pass (refused experiment not worked around); BASE-37 pass (the reporter's i18n command was rerun).
Nothing left running.
