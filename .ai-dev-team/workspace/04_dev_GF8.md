# GF8 - remaining ssh-agent leak (no cargo run, USER-20)

Cause: the in-process test server's PTY runs the host login shell (`$SHELL -l`, hello.rs `get("SHELL")`) with the real HOME, so an interactive bash reads ~/.bashrc (`eval ssh-agent -s`). GF5 wrapped 12 remote_terminal tests in `in_clean_home`; 6 more tests in the same file open a server shell without it.

## Spawn sites checked
| Site | Leak? |
|---|---|
| commands/terminal.rs `TerminalPanel::new` (cfg!(test) -> /bin/sh) and the many `app.terminal.shell = /bin/sh` | no |
| commands/terminal.rs `spawn` fallback `$SHELL` | only when panel.shell is None; tests set it |
| ai/login.rs `login_shell_path` (`-i -c`, `-l -i -c`) and spawn.rs `LoginPath::probe/for_launch` | no: ai_path_tests use `#!/bin/sh` fake scripts; main.rs only |
| ai_tests `open_tool("bash")` | no: refused before any spawn |
| TermTab::fake "bash" labels (place_tests, remote_terminal_tests) | no: label only |
| `#!/bin/bash` shebangs / Command::new("bash") in vr-ide lib | none (vr-remote builds.rs bash is non-interactive script) |
| remote_search/git/ai/explorer tests (testkit server) | no terminal/PTY shell |
| remote_terminal_tests server shells not under in_clean_home | YES, 6 tests (below) |

## Fix
crates/vr-ide/src/remote_terminal_tests.rs: added the `in_clean_home(..)` guard (empty HOME in a child run of the same test) to
remote_terminal_run_types_the_line_into_a_server_shell, remote_terminal_a_start_the_server_refuses_shows_why_in_the_tab, remote_terminal_spawn_cwd_per_place, remote_terminal_ssh_doc_active_starts_on_server_in_place_folder, remote_terminal_decoys_never_cross_places, remote_terminal_reload_never_records_a_server_tab_command.
Not run (USER-20): the gate measures.

## Rule compliance
BASE-1..55 and COST-1..39: n-a for the parts not exercised (one test-file edit, no cargo, no processes started); USER-20 and USER-4 respected (no cargo, no system files touched). Nothing left running.
