# Review FU-TEST (1f3a407)

Files read: crates/vr-ide/src/remote_terminal_tests.rs (diff and the helpers remote_app, local_app_with_place, new_tab_from, testkit shell_home at vr-server pty.rs:368 / conn.rs:682).

## Checks
- 16 removed wrappers: each builds its server with `remote_app` / `local_app_with_place`, both `testkit::remote`, so every server shell gets `shell_home` (empty home, ENV/BASH_ENV/ZDOTDIR dropped; proved by `remote_terminal_server_shell_starts_in_a_home_of_its_test_server`). Each removed test opens only server tabs: new_tab, without_a_folder, start_waits, typing_paste, run_types, close_*, quit_question_counts_remote_terminals, tab_closed_while_starting, drop_shows_connection_lost, start_refused, session_snapshot, paste_over_the_cap, output_reaches_neither, ssh_doc_active_starts_on_server, reload_never_records. `remote_app` closes the place's own tab, no local tab is started. Correct.
- 3 kept (`new_terminal_in_ssh_place`, `spawn_cwd_per_place`, `decoys_never_cross_places`) each start a LOCAL tab (PlaceId::LOCAL, `shell_pwd` "l1") whose shell is local and ignores the testkit home: wrapper still needed. Correct; helper and its doc comment stay accurate.
- `remote_terminal_local_doc_active_starts_locally_even_if_last_was_ssh` (no wrapper, pre-existing) does start a local shell, but `local_app_with_place` sets `app.terminal.shell = /bin/sh` and no login argument is passed (vr-term spawns `shell` with the given args, interactive non-login). sh reads only `$ENV` (dash and bash-as-sh), never `~/.bashrc` or `~/.profile`, so it cannot start ssh-agent from the user's ~/.bashrc unless the test process has `ENV` set. Not a leak path in practice. Optional hardening (not required): wrap it with `in_clean_home` like the other three local-shell tests for consistency.

APPROVED
FINDINGS 0
