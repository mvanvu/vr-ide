# SSHA — tests leak ssh-agent

## Cause
Interactive bash reads the user's ~/.bashrc:119 (`eval $(ssh-agent -s)`). In vr-ide lib tests, `TerminalPanel::new` left `shell: None`, so every test that opened a local terminal without setting `app.terminal.shell` ran `$SHELL` (bash). About 20 test files already set `/bin/sh`; the rest leaked.
Other spawns checked: `ai/login.rs` interactive probe runs only from `main.rs` (`LoginPath::for_launch`), and the tests use script shells; remote terminal tests already use `in_clean_home` (the 14 uses in remote_terminal_tests.rs); the other remote tests start no remote shell (they set /bin/sh locally or use the testkit server without Program::Shell).

## Change (one central fix)
`crates/vr-ide/src/commands/terminal.rs`: `TerminalPanel::new` defaults `shell` to `/bin/sh` under `cfg!(test)`. Non-test builds are unchanged (`None`, uses `$SHELL`). No test reads `terminal.shell` expecting None (grep). Tests that set the shell explicitly still override it.

## Commands
- `cargo check --workspace --all-targets` (queued via run-heavy, USER-20): Finished, exit 0. Target dir deleted.
- Tests not run (batch mode); the zero-ssh-agent check is for the batch gate.

## Rule compliance
BASE-1..55, COST-1..39: followed as the brief states; no test, server, watcher or browser started. Only cargo check ran, via run-heavy.
- pass: BASE-16 (searched; no existing helper, extended the panel default), BASE-19 (notes), BASE-24 (not staged), COST-9 (nothing left running), USER-20, USER-4 (no ~/.bashrc change)
- n-a: all other BASE/COST IDs
