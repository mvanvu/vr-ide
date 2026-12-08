# GF12

Files: crates/vr-ide/src/ui/tests/welcome_tests.rs (is_multiple_of(7)); crates/vr-server/tests/pty.rs (second Which block uses PATH of only place.bin(), no /usr/bin:/bin); crates/vr-remote/tests/reconnect.rs (shell_home tempdir held in Served._home).

Item 2 cause: not GF11. b707493 only touched shell HOME in vr-server/src/pty.rs (shell only, not PATH/agents). The test always assumed host /usr/bin has no codex; codex was installed there. Fixed in the test, no code change.

## Rule compliance

| Rule | Status | Evidence |
|---|---|---|
| BASE-10 | pass | rustfmt --check on 3 files, rc 0 |
| BASE-16 | pass | no new code to reuse; testkit pattern followed |
| COST-9 | pass | nothing left running |
| USER-4 "never change the user's own files or settings (~/.bashrc, installed programs like /usr/bin/codex); tests adapt" | pass | no user files touched |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | one cargo check --workspace --all-targets, Finished ok |

n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-11, BASE-12, BASE-13, BASE-14, BASE-15, BASE-17, BASE-18, BASE-19, BASE-20, BASE-21, BASE-22, BASE-23, BASE-24, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55, COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39
