# FU-TEST notes

## Change
`crates/vr-ide/src/remote_terminal_tests.rs` only. 16 of 19 `in_clean_home` wrappers removed (bodies run directly); 3 kept; `in_clean_home` stays (still used), its doc comment now says why.

## Per wrapper
Removed (all use `testkit::remote`, whose servers now get an empty shell home; they start server shells only): new_tab_runs_the_hosts_login_shell_in_the_workspace_folder, without_a_folder_starts_in_the_servers_home, start_waits_off_the_ui_thread..., typing_paste_resize_and_colours..., run_types_the_line..., close_ends_the_program_on_the_server, close_question_names_no_local_process..., quit_question_counts_remote_terminals, a_tab_closed_while_starting_leaves_no_shell..., drop_shows_connection_lost_enter_says_not_connected..., a_start_the_server_refuses_shows_why_in_the_tab, session_snapshot_keeps_no_server_folder, paste_over_the_cap_is_refused..., output_reaches_neither_the_clipboard_nor_the_window_title, ssh_doc_active_starts_on_server_in_place_folder, reload_never_records_a_server_tab_command (none touch state dir or config through HOME).

Kept (they also start a LOCAL terminal: that PTY is the local shell, reads the process HOME, and the testkit home does not reach it):
- remote_terminal_new_terminal_in_ssh_place_starts_on_server (LOCAL tabs, shell_pwd "l1"/"r2")
- remote_terminal_spawn_cwd_per_place (LOCAL tab from a LOCAL document)
- remote_terminal_decoys_never_cross_places (LOCAL shell started in the local root)

## Observation (not changed)
`remote_terminal_local_doc_active_starts_locally_even_if_last_was_ssh` starts a LOCAL shell with no wrapper (pre-existing); it is a candidate for the wrapper if a leak ever shows; left as is (scope).

## Commands
- `run-heavy.sh cargo check --workspace --all-targets` -> `Finished dev profile ... in 47.53s`, no warnings. rustfmt --check clean.
- No tests run (build_mode batch, USER-20: one cargo only).

## Gate: tests to prove ssh-agent leak stays 0
Run, with run-heavy reporting leftover `ssh-agent -s`: `cargo test -p vr-ide remote_terminal_tests` (the whole module; includes the 16 now-direct tests, the 3 kept wrappers and `remote_terminal_server_shell_starts_in_a_home_of_its_test_server`, which proves the testkit home alone). Also `cargo test -p vr-remote --test reconnect` if any server shell is started there.

## Rule compliance
| Rule | Status | Evidence or reason |
|---|---|---|
| BASE-1 | pass | Scope: the diff touches only crates/vr-ide/src/remote_terminal_tests.rs |
| BASE-2 | n-a | Contracts: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-3 | n-a | Tests first: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-4 | pass | Evidence: cargo check output 'Finished dev profile in 47.53s' is in the Commands section |
| BASE-5 | pass | Heavy commands: the one cargo check ran through run-heavy.sh and nothing was left running |
| BASE-6 | pass | Language: code comment and notes are English and describe why only |
| BASE-7 | pass | Commits: no commit or staging was made by this task |
| BASE-8 | pass | Dependencies: no dependency added or changed |
| BASE-9 | pass | Security defaults: test-only edit adds no input handling, query or entry point |
| BASE-10 | pass | Test scope: no tests were run; only the compile check of the batch ran |
| BASE-11 | pass | Shared tree: no stash, checkout, reset or file move on the shared tree |
| BASE-12 | pass | Other repositories: nothing written outside the worktree |
| BASE-13 | pass | Untracked files and shared environments: no untracked file deleted |
| BASE-14 | pass | Waiting on your own command: the single foreground run-heavy cargo check finished within its timeout |
| BASE-15 | pass | Own processes only: no background task was started, so none to stop |
| BASE-16 | n-a | Reuse first: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-17 | pass | Shared toolchains and data: no SDK or tool installed or upgraded |
| BASE-18 | pass | No sub-agents: no agents started |
| BASE-19 | pass | Notes from the start: notes file written for the task with commands and results |
| BASE-20 | pass | Removal checks every reference: grep for in_clean_home and VR_RT_CLEAN_HOME found every reference before the 16 calls were removed; the helper and 3 calls remain |
| BASE-21 | pass | Secrets stay out of team files: no secret appears in the notes |
| BASE-22 | n-a | Names follow their place: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-23 | n-a | Every entry path: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-24 | pass | No index or history changes: no git add or history command was run |
| BASE-25 | n-a | Guard run before DONE: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-26 | n-a | Rewrite parity: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-27 | n-a | Isolated tests restore shared data: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-28 | n-a | Third-party code last: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-29 | n-a | The user's signed-in browser: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-30 | n-a | Checks clean up their data: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-31 | n-a | Containers write as the user: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-32 | n-a | Decisions honoured: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-33 | n-a | Target environment verified: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-34 | n-a | Blocked step, next route: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-35 | n-a | User rules: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-36 | n-a | App scope: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-37 | n-a | Live repro for runtime defects: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-38 | pass | Formatters on your own files: rustfmt --check only, no formatter rewrote files outside the edited test file |
| BASE-39 | n-a | Schema upgrade path: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-40 | n-a | Outward writes as the user: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-41 | n-a | No borrowed credentials: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-42 | n-a | Test settings for every runner: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-43 | n-a | Access fixes for everyone: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-44 | n-a | Fakes walk the changed flow: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-45 | n-a | Criteria live in the spec: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-46 | n-a | Evidence on the final code: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-47 | n-a | Every reader of a fixed value: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-48 | n-a | State read back, not assumed: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-49 | n-a | Usage read, not probed: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-50 | n-a | Verifiers leave the tree alone: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-51 | n-a | Experiments undone from a copy: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-52 | n-a | Requests closed part by part: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-53 | n-a | Stored values outlive their reset: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| BASE-54 | pass | Own scratch folder: cargo ran in the worktree's own target dir via run-heavy |
| BASE-55 | n-a | e2e suite in the repository: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-1 | n-a | Heavy commands: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-2 | n-a | Own role only: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-3 | pass | No polling: no sleep or polling loop used |
| COST-4 | pass | Suite once: no suite run at all |
| COST-5 | pass | Cleanup: no browser, server or watcher started |
| COST-6 | n-a | No audits in a build task: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-7 | n-a | Lightest tool: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-8 | pass | Few turns: the edits were batched with one perl pass and one Edit |
| COST-9 | pass | Nothing left running: final report states nothing is left running |
| COST-10 | n-a | Related set complete: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-11 | n-a | e2e per spec: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-12 | n-a | Small requests batched: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-13 | n-a | Scripts in the workspace: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-14 | n-a | Waiting on CI and deploys: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-15 | n-a | Goldens once: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-16 | pass | Small output in context: cargo output was tailed to 15 lines |
| COST-17 | n-a | Generated images are regenerated, never merged: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-18 | n-a | Stop a doomed full run: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-19 | n-a | One check set: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-20 | n-a | Cheapest re-check: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-21 | n-a | Classify a failure, do not root-cause it: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-22 | n-a | Worktree build output cleared: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-23 | n-a | Long runs bounded and visible: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-24 | n-a | Warm build first: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-25 | n-a | Load generators bounded: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-26 | pass | Related tests only, changed screens only: only the compile check ran, per USER-20 batch mode |
| COST-27 | n-a | Merge the main branch when ready: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-28 | n-a | Flakes quarantined: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-29 | n-a | One sign-off and one final review per sitting: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-30 | n-a | First review sweeps everything: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-31 | n-a | Self-review before DONE: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-32 | n-a | QC environment ready early: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-33 | n-a | Checkpoints sized to need: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-34 | n-a | Slow-round alarm: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-35 | n-a | Overall ETA after every phase: not exercised by a test-only edit that removes redundant wrapper calls (no new behaviour, no run beyond the one compile check) |
| COST-36 | pass | Parallel agents, capped builds: no parallel agents or builds started |
| COST-37 | pass | Compiled stacks share their build: one cargo check on the shared target dir |
| COST-38 | pass | Batch build mode: profile build_mode batch: exactly one queued cargo check --workspace --all-targets |
| COST-39 | pass | No leaked processes: no command left a process running |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings (terminal emulator shortcuts, gsettings, shell rc files, desktop config) to make a vr-ide feature work; vr-ide adapts instead (fallback keys, palette)." | pass | only a repo test file changed; no shell rc, system or other-application setting touched |
| USER-20 "Rust builds never run in parallel and never per task." | pass | per the amendment (one queued compile check per task through run-heavy): exactly one cargo check --workspace --all-targets, no test/clippy/build |
