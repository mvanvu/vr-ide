# NGF5 Gate fix: vr-remote pty repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives red under load

## Progress
- Read the gate log (qa-artifacts/NG/final-test2.log:2907): panic at crates/vr-remote/tests/pty.rs:1135 = `assert!(Path::new("/proc/{pid}").exists())`, after `control.wait(2 s) == None` and `!writer.is_finished()` both held, so the shell session was alive and the input was being held.
- Read NGF1 notes; the vr-remote test does not use the vr-server `prog()` helper; its pid comes from `wait_program()` = the first PtyFg event with `shell == false`.
- Hypothesis: `wait_program()` returns the pgid of the first non-shell foreground job. The typed line `stty raw -echo; sleep 1000` runs `stty` as its own foreground job first (and a login profile may run foreground jobs too). The server samples `tcgetpgrp` in its write loop; on a loaded host stty lives long enough to be sampled, the test takes stty's pid, and stty has exited by the /proc check.
- Debug copy: crates/vr-remote/tests/pty.rs saved to qa-artifacts/NGF5/pty.rs.orig; debug lines added (comm of the picked pid printed, and in the /proc assert message).
- Load run 1 (qa-artifacts/NGF5/repro.log, load-run.sh: 32 busy loops on 16 CPUs, each `timeout 900`, killed by the script at the end; whole pty target 5 times): 5/5 green (22 passed each). Plain CPU load does not starve a 1 ms `stty` past the server's 100 ms foreground sample (vr-server/src/pty.rs TICK).
- strace of a login interactive bash with an empty home on this host (`script -qc "strace -f -e execve,ioctl,setpgid bash -li"`, typed `stty raw -echo; sleep 0.2; exit`): TIOCSPGRP is set only to the shell, to `stty raw -echo` and to `sleep 0.2`. /etc/profile and profile.d commands (run-parts, locale-check, find, grep, flatpak...) all stay in the shell's group. So the only non-shell foreground group before `sleep 1000` is `stty`: the wrong pick can only be stty.
- Load run 2 (qa-artifacts/NGF5/repro-nice.log): same 32 loops, the cargo test run under `nice -n 19` so the test's children are starved as on the loaded gate host, `--nocapture`, 3 runs. Runs 1-2 green (picked comm "sleep"), run 3 RED at the same assert as the gate (`pty.rs:1137` with the 2 debug lines = gate's 1135): `NGF5-DBG pid 3950792 comm ""` — the picked group's leader had already exited when /proc/<pid>/comm was read right after `wait_program` returned. The shell was alive (`control.wait(2 s) == None` passed) and the input was held (`!writer.is_finished()` passed), so no server kill, ladder or write timeout: the test took the pid of `stty`.
- Root cause: test helper `wait_program()` (crates/vr-remote/tests/pty.rs) returned the first non-shell foreground group. The typed line `stty raw -echo; sleep 1000` puts `stty` in the foreground first; the server reports `PtyFg` from a `tcgetpgrp` sample every 100 ms (vr-server/src/pty.rs TICK), and when stty lives across one sample (starved under load) the test checks stty's pid, which is gone 2 s later. Server, credit and ladder behave as specified; not a product defect.
- Debug copy restored with `cp` from qa-artifacts/NGF5/pty.rs.orig, `cmp` = 0.
- Fix (tests only): `wait_program(l, argv)` waits until the foreground group's /proc/<pgid>/cmdline is exactly `argv` (`["sleep", "1000"]`, `["cat"]` in the second caller), skipping earlier foreground jobs (stty) and the shell's fork before its exec (which still holds the shell's argv). Its timeout message names the last other group seen. No assertion, bound or oracle changed: the test still proves that the program that reads nothing (`sleep 1000`) and the session live through 5 x 255 KiB of pastes, that the writer is held, that the session answers, and that closing the tab ends the program, the wait and the stream.
- Red/green proof (qa-artifacts/NGF5/redproof.sh, redproof.log), window widened deterministically by typing `stty raw -echo; sleep 0.5; sleep 1000` (a foreground job of 500 ms, longer than one 100 ms sample): with the old helper (copy of pty.rs.orig) `panicked at crates/vr-remote/tests/pty.rs:1135:9: assertion failed: Path::new(&format!("/proc/{pid}")).exists()` — the exact gate failure; with the new helper `ok. 1 passed`. The fixed file was put back by `cp` from pty.rs.fixed, `cmp` 0.
- Final proof (qa-artifacts/NGF5/final-load.log): the whole vr-remote pty target 3 times in a row under the load that made it red (32 busy loops, test run at nice 19): `ok. 22 passed; 0 failed` x3 (7.04 s, 12.01 s, 17.30 s).
- `cargo clippy -p vr-remote --all-targets -- -D warnings` (through run-heavy, clippy.log): `Finished`, exit 0. `rustfmt --edition 2024 --check crates/vr-remote/tests/pty.rs`: exit 0.
- Nothing left running: `pgrep -af "while :; do :; done|cargo test|vr-server"` empty; the load loops were started by load-run.sh (each under `timeout 900`) and killed by it.
- Copies pty.rs.orig / .fixed / .mut-old / .mut-new removed after `cmp` of the working file against pty.rs.fixed (same).

## Files changed
- crates/vr-remote/tests/pty.rs: `wait_program(l, argv)` waits for the foreground group whose cmdline is `argv`; callers pass `["sleep", "1000"]` and `["cat"]`.

## Tests added
None new. The fixed helper is exercised by `repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives` and `typing_into_a_server_program_that_reads_echoes_each_key_quickly`. Red proof: the widened-window mutation (redproof.log) red with the old helper at the gate's line and message, green with the new one; natural red under load in repro-nice.log run 3.

## Commands run + result (trimmed)
- `run-heavy.sh load-run.sh 5 repro.log` (32 loops, nice 0): 5 x `ok. 22 passed`.
- `NICE=19 run-heavy.sh load-run.sh 3 repro-nice.log --nocapture` (debug build): run 3 `FAILED. 21 passed; 1 failed` at the /proc assert, `NGF5-DBG pid 3950792 comm ""`.
- `run-heavy.sh redproof.sh`: mut-old `panicked at crates/vr-remote/tests/pty.rs:1135:9: assertion failed: Path::new(&format!("/proc/{pid}")).exists()`; mut-new `ok. 1 passed`.
- `NICE=19 run-heavy.sh load-run.sh 3 final-load.log`: 3 x `test result: ok. 22 passed; 0 failed; 0 ignored`.
- clippy `-p vr-remote --all-targets -D warnings`: ok. rustfmt --check on pty.rs: ok.

## Deviations
None. No assertion, time bound or oracle changed; only how the test finds the program's pid.

## Out-of-scope noticed
- None. Other `foreground()` uses in tests/pty.rs (lines ~479, ~547) talk to the scripted fake helper with a fixed pgid 90 and have no real shell.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| find a program's pid by its argv in a test | crates/vr-remote/tests/pty.rs helpers (`started_with`, `gone`), NGF1 `prog()` in crates/vr-server/tests | none fits (marker env is the vr-server way); extended the existing `wait_program` in place |

## Failure cases
- pid of a wrapper/login-shell child instead of the program: test crates/vr-remote/tests/pty.rs::repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives (`wait_program` matches the exact argv `sleep 1000`; the shell's fork before exec still has the shell's argv and is skipped; strace shows profile commands stay in the shell's group)
- an earlier foreground job of the typed line (stty) picked: test crates/vr-remote/tests/pty.rs::repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives (red/green proof with a 500 ms precursor job, redproof.log)
- server kill ladder triggered by a slow writer: test crates/vr-remote/tests/pty.rs::repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives (`control.wait(2 s) == None` and the session answering stay asserted; in the red run they passed, so no ladder ran)
- write timeout treated as disconnect: test crates/vr-remote/tests/pty.rs::repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives (`s.state() == Connected` before and after, unchanged)
- time bounds under load: test crates/vr-remote/tests/pty.rs::repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives (bounds unchanged; green 3/3 at nice 19 under 32 busy loops)
- LIFE end with the owner (tab close ends the program, the wait and the stream): test crates/vr-remote/tests/pty.rs::repeated_large_pastes_into_a_server_program_that_reads_nothing_wait_and_it_lives (`gone(pid, T)` now checks the real program, so it is stronger than before: it could pass trivially on stty's pid)

## Self-review
- The old helper made the "tab close ends the program" check (`gone(pid)`) trivially true whenever it had picked stty; the new one checks `sleep 1000` itself, so the LIFE oracle got stronger, not weaker.
- A cmdline read on a pgid whose leader is gone gives an empty argv: no match, keeps waiting; bounded by T (10 s) with a message naming the last other group.
- `cmdline.split(0).filter(non-empty)`: the trailing NUL gives one empty piece, filtered; an argv with an empty argument is not used by any caller.
- `typing_into…` waits for `cat` exactly; before, it could start typing while stty-free `cat` was not yet exec'd, harmless there but now consistent.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-20 "Rust builds never run in parallel ... heavy_slots stays 1 (one compiler process at a time machine-wide for this project)" | pass | every cargo command through run-heavy.sh, one at a time; only `-p vr-remote --test pty` and clippy `-p vr-remote` |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named in the test change or the notes |
| BASE-3 | pass | red reproduced under load (repro-nice.log run 3) and deterministic red/green (redproof.log) |
| BASE-11 | pass | no checkout/restore/stash/switch |
| BASE-14 | pass | long runs as background tasks, no sleep loops |
| BASE-15 | pass | load loops stopped by the script that started them (kill of its own pids, each also under timeout); no pkill/killall |
| BASE-37 | pass | reproduced with the failing test target first |
| BASE-38 | pass | rustfmt only on crates/vr-remote/tests/pty.rs |
| BASE-51 | pass | debug lines and both mutations applied from copies in qa-artifacts/NGF5, put back with `cp`, `cmp` 0 each time |
| BASE-54 | pass | builds in qa-artifacts/NOAI/target, logs and scripts in qa-artifacts/NGF5; own copies removed |
| COST-5 | pass | nothing left running (pgrep empty) |
| COST-15 | n-a | no goldens or snapshots touched |
| COST-26 | pass | only the vr-remote pty target (related) and clippy -p vr-remote |

LIFE (brief rule, no single ID): pass — the program lives through the pastes and ends on tab close; both asserted on the real program pid now.
