# FL1: tests that fail only under machine load

Only test code changed. Common causes: (a) a reader lagging between two writes of the program under test, while the test steps a virtual clock; (b) a child forked by another test thread keeps a copy of a just-dropped flock fd until its exec, so an immediate non-blocking re-acquire fails; (c) an async remote save asserted right after `run_command`.

| Test | Cause | Fix |
|---|---|---|
| ai_switch_tests::no_continue_prompt_while_a_dialog_is_on_screen | `settle(seen)` returned when the dialog text appeared; the input box was drawn later, so the quiet second was stepped over a half-drawn screen | `no_prompt_under` waits for the whole screen (`boxed`: ends with rule, `❯`, rule) plus `seen` |
| ai_switch_tests::a_team_tab_switches_with_the_plugin_dir... | same half-drawn box before `step(0)/step(1100)` | all `wait_for(.., contains('❯'))` before clock steps became `wait_for(.., boxed)` (10 places) |
| ai_switch_tests::a_resume_at_another_accounts_reset_counts_towards_the_cap (seen in my run 3) | same | `boxed` |
| ai_switch_tests::a_later_limit_of_the_new_account_still_switches (seen in my run 0) | next line typed while the stale script's redraw was half done | wait `redrawn` after the GOT line |
| remote_file_tests::remote_file_conflict_asks_and_keep_mine... | the save is async but the test asserted the dialog / result right after `run_command` / `answer` | `settle(20 s)` on the dialog, then on `pending()==0 && !modified`; assertions unchanged |
| ai::team_tests team_cleanup_removes_unused_old_dirs..., team_cleanup_skips_while_a_launch_holds_the_lock | cleanup skips when the lock is taken (inherited fd); test assumed free at once | `cleanup_until_removed` helper retries (20 s); the "lock is held" assertion is unchanged |
| orch::store reconcile_runs_once_per_lock... | already retried 5 s in the `lock()` helper (R1-1); not seen failing | none |
| orch::runtime the_periodic_reload_never_waits_for_a_writer (seen in my run 3) | after `drop(ws)` a forked child still held the lock; one pass assumed | repeat passes (10 s) until the revision changes; also `acquired()` retrying helper for the 4 lock acquires |
| orch::runtime a_write_right_after_a_reload_is_seen_on_the_next_pass (coordinator) | the first pass could skip the reload (lock busy), so the hook never ran | repeat passes until the hook fired, then until the edit is picked up |
| terminal_tests::shift_pageup_scrolls_back... (failed 2 of 5 under load) | cause not proven; PageUp saw no history right after the screen showed 300 | also wait until the emulator reports `scrollback_len > 0` before the key (assertions unchanged) |
| terminal_tests::x_asks_while_a_program_holds_the_terminal (seen in a run) | foreground group is cat's from the fork, but the child is still named `sh` until its exec | `start_cat` also waits for `foreground_name() == cat` |
| remote_lifecycle_tests::remote_lifecycle_login_needed_and_failures_give_one_notice_each (seen in a run) | asserted the notice right after the state settled; the notice follows on a later tick | `settle` on the notice text before each assertion |
| ai/team_native_tests.rs team_start_unbound_leader_restarts_on_the_prose_path_with_one_notice (coordinator) | NOT in this worktree (file is newer than the fl1 base). `parse()` runs `serde_json::from_str` on a half-written log line before the `ends_with("END\n")` check | patch for the leader to apply after merge: in the loop, test `let complete = text.ends_with("END\n");` and `continue`/sleep when not complete BEFORE calling `parse(&text)` |

Evidence: before the fixes run 0 failed 1 (a_later_limit...), run 3 failed 2. After: 5 consecutive full `cargo test -p vr-ide` runs, 0 failed (see final result below).

Final: 5 consecutive full `cargo test -p vr-ide` runs, all 0 failed (also after the runtime.rs/terminal/remote_lifecycle edits).
BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Merged master

- remote_lifecycle_tests.rs conflict (login-notice block): master's comment + `settle` kept, my positive assertion kept after it; the other two `settle`s of mine merged cleanly.
- ai/team_native_tests.rs (now present): `team_start_unbound_leader_restarts_on_the_prose_path_with_one_notice` parses the log only when the text ends with `END\n`, otherwise sleeps and retries.
- 3 full `cargo test -p vr-ide` runs: each 2045 passed, 1 failed: `ui::tests::render_palette` (snapshot render_palette_80x24). Not a flake and not from FL1: the palette now lists "Team: Show Agent  team.agent" (P2-13) and the stored snapshot lacks it; master's tree has the same failing snapshot (its own `.snap.new` exists). Needs `cargo insta accept` of that snapshot on master; I did not touch it. My generated `.snap.new` in fl1 was removed. No other test failed in any run.
- target-fl1 deleted.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
