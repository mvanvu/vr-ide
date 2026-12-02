# MERGE-G1 resolve team/ssh-ws into team/batch
Worktree /home/rainy/DEV/vr-ide/.claude/worktrees/batch
## Per file
- ai/away.rs, ai_away_auto_tests.rs, ai_away_tests.rs: deletion kept (D202/D203), files rm'd. No SSH/place-specific test of value was in the ssh-ws edits beyond the four away tests in remote_ai_tests.rs (see below).
- ai/monitor_tab.rs: both: `let finished = finish_job(app);` (batch) + `!app.active_place().is_local()` (ssh-ws). Remaining batch `app.is_remote()` uses (6) -> `!app.active_place().is_local()` (API gone on ssh-ws).
- ai/restore.rs: batch's Monitor-view branch kept, `is_remote` guard dropped (ssh-ws removed it).
- orch/runtime.rs: batch's set_monitor_cfg kept, `step(false, ...)` from ssh-ws.
- i18n/en.toml, vi.toml: both sections kept ([away_team], [team_cmds] and [rforget]).
- remote_lifecycle_tests.rs: ssh-ws file taken whole (it rewrote the file; HEAD's conflicting block was the old remote-window tests), plus batch's settle deadline 10s -> 30s. Batch's "gave up" notice-wait tweak not reapplied: that test no longer exists in ssh-ws's rewrite.
- snapshot vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap: ssh-ws side taken, no markers; gate regenerates.
## Follow-on edits (for cargo check)
- remote_ai_tests.rs: removed 4 away-mode tests (remote_ai_away_check_skips_the_state_file..., ..._toggle_writes_no_state_file..., ..._toggle_in_an_ssh_only_window_survives..., ..._off_toggle_waits...). They use ai::away/app.away; the SSH-only-window state rule now belongs to the plugin.
- ai/team_cmds.rs: `remote()` drops `app.is_remote() ||`.
- session_view_tests.rs: monitor-kind-on-remote test uses `app_tests::ssh_place` instead of removed `become_remote`.
- crates/vr-term/Cargo.toml: re-added dev-dep `vr-core` (test-util), needed by batch's tests/pty.rs (ssh-ws's Cargo.toml dropped it). Cargo.lock changed accordingly (stage it).
## Check
`cargo check --workspace --all-targets`: Finished `dev` profile, no errors/warnings.
No conflict markers. `git grep 'app.away\|ai::away'` in crates: only ai_team_cmds_tests.rs:321,323, a list of forbidden strings (guard test), left. (Matches remain in old notes under .ai-dev-team.)
