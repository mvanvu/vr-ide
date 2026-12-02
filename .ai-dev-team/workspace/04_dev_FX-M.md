# FX-M Gate 1 fix round 1 (monitor / i18n / snapshots / umask / fmt)
Worktree /home/rainy/DEV/vr-ide/.claude/worktrees/fx-m. Logs: qa-artifacts/FX-M/ (r1..r5, lib1..lib4).

## Findings
1. i18n non-literal key (crates/vr-ide/src/ai/monitor_tab.rs:689). Cause: `hint()` bound `let t = |k| app.t(k)` (merge artefact), so the call sites passed a variable. Fix: closure removed, every call is `app.t("orch_monitor.hint...")` with a literal. Evidence: with the remote_forget_tests.rs:451 line patched in a copy (restored, `cmp` ok) `cargo test -p vr-ide --lib -- i18n` = 31 passed (r3.log). In the tree as it is, the two i18n tests still fail ONLY on `remote_forget_tests.rs: line 451: the key is not a string literal` (other task: FX-R/forget owner).
2. orch_monitor x4: three snapshot tests = can chi line of the welcome calendar (W1b m3, see table); the hostile test asserted `^[[2J` on the 120x40 list, but the list cuts the id at `F-<U+202E>rtl ^…` (ids column width, unchanged in the snapshot). Fix: that one assertion draws at 240x40 (orch_monitor_tests.rs:385); detail checks unchanged. Evidence: r2.log 1 passed; lib4: all orch_monitor tests pass.
3. Snapshots: 30 accepted (table). All other reds were stale-snapshot only. Note on tooling: the shared CARGO_TARGET_DIR binary bakes the manifest dir of whichever worktree built it last, so insta read/wrote the snapshots of another worktree (lib2 showed "old" from another tree). Fix for the runs: `INSTA_WORKSPACE_ROOT=<worktree>`; `INSTA_UPDATE=new INSTA_FORCE_PASS=1` once to collect all (insta stops at the first failure per test). Other fix tasks should set it too, and their trees may hold stray .snap.new written by my earlier run (fx-f had a slash .snap.new at the time; not touched by me).
4. team_cmds x2: `team_app()` created the state folder with the machine's umask (0002 -> 0775). Fix: ai_team_cmds_tests.rs sets 0700 itself; the production check (ai/team.rs:186) untouched. Evidence: lib3/lib4 both team_cmds tests pass.
5. fmt: rustfmt (edition 2024, via rustfmt.toml) on monitor_tab.rs, orch/runtime/monitor.rs, monitor_tests.rs, orch/watchdog.rs, vr-term/tests/pty.rs (+ the 2 test files I edited). `cargo fmt --all --check` now: remaining hunks only in place_audit_tests.rs (1), remote_lifecycle_tests.rs (27), tests/remote_guard.rs (11) = other tasks' files.

## Accepted snapshots (assertion_line stripped; no .snap.new left in my tree)
Reasons: A = welcome calendar can chi row `Tháng · Năm` -> `Ngày · Tháng` (W1b m3, 04_dev_W1b.md "Strip can chi row"); B = slash popup one row taller (the /team description now lists /team update and /team hangs... -> longer cut row, D323 reserves one more detail row, covers the weekday-heading row behind it; AW-4/AW-5 text); C = calendar today-block bottom edge `▀▀▀▀▀▀` removed (W1b "today block edges").
- slash_tests: render_slash_list_80x24 (B), render_slash_list_120x40 (B + C), render_slash_error_80x24 (A), render_slash_error_120x40 (C)
- terminal_right_120x40, terminal_tests render_palette_terminal_commands_80x24, ui render_empty_project_80x24 (A)
- ai_view_tests: account_add, panel, picker, picker_folder_step, scroll_bar, tab_menu, tab_menu_remove, usage (120x40) (A); picker_second, scroll_bar_back (A); hidden_notify_120x40 (A + C); hidden_notify_80x24 (A)
- orch_agent dark, hostile_dark, hostile_light, light (A); orch_board dark, light (A)
- orch_monitor list dark/light, finding_detail dark, safety_detail dark/light (A)
No away-mode string, lost text or wrong-language diff found. No vi palette (AW-5) snapshot diff appeared in these tests.

## Not mine (still red in the tree)
- i18n x2 + place_audit_every_audited_line_is_marked + remote_forget_tests x5 + remote_lifecycle_tests x2: remote_forget_tests.rs:451 variable key; remote/forget.rs:281/295/297/319 unmarked std::fs lines; lifecycle tests: other task.
- lib1 also showed remote_ai_*, remote_terminal_*, window_frontend_tests x3, terminal_tests::a_shell_tab... failing with `NotFound` on `current_exe()` re-exec / strace: the shared test binary was replaced by another task's build mid-run; all pass in lib3/lib4.

## Commands (trimmed)
- lib4 (final, lib only, INSTA_WORKSPACE_ROOT set): `test result: FAILED. 2994 passed; 10 failed` — the 10 are exactly the list above.
- `cargo fmt --all --check`: hunks only in files listed above (not mine).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| nothing new built | n/a | n/a |

## Self-review
Diff: monitor_tab.rs hint() literals; ai_team_cmds_tests.rs 0700; orch_monitor_tests.rs one width; rustfmt hunks; 38 .snap files.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git write command used |
| BASE-24 | pass | nothing staged or committed |
| BASE-51 | pass | remote_forget_tests.rs experiment: copy in qa-artifacts/FX-M, cp back, cmp ok |
| COST-8 | pass | batched edits and reads |
| COST-15 | pass | snapshots accepted once after code final (one more pass for stop-on-first) |
| COST-38 | pass | lib only plus module filters |
| USER-20 | pass | USER-20 "(user, 2026-12-02 ~14:22, angry: 'Tào lao, tiến trình build Rust cực kỳ nặng mà lại để build song song, chỉ build 1 lần cuối khi các task" — one cargo process at a time via run-heavy.sh; runs ordered by the leader brief |
