# NGF1 gate fix: vr-server drop/pty reds after the AI-only protocol removal

## Progress
- Read the gate log (qa-artifacts/NG/test.log), N5 notes and the test diff b435261..aa8cecb for crates/vr-server/tests/{drop,pty}.rs.
- Root cause 1 (marker lost): the login shell sources /etc/profile -> /etc/profile.d/01-locale-fix.sh = `eval $(/usr/bin/locale-check C.UTF-8)`, which rewrites every invalid locale variable. Evidence: `env -i PATH=/usr/bin:/bin LANG=C LC_IDENTIFICATION=vrtest-123-hold /usr/bin/locale-check C.UTF-8` prints `LANG='C.UTF-8'` and `LC_IDENTIFICATION='C.UTF-8'`. The tests find their processes by `LC_IDENTIFICATION=<marker>` in /proc/<pid>/environ; after `exec fakeprog` the program gets the shell's rewritten environment, so the program and its escaped waits carry no marker. Before N5 the fake agent was started directly (no shell, no profile), so the marker survived.
- Root cause 2 (Busy "input past its credit"): `prog()` types `exec fakeprog <mode>\n` into the PTY before the test's paced pastes. vr-server grants written input back only in batches of INPUT_GRANT_BATCH (64 KiB, crates/vr-server/src/pty.rs write_loop), so those bytes stay owed; the test's `Paced` model starts from the full INITIAL_PTY_INPUT_CREDIT and sends past the credit by the length of the typed line. Server behaviour is correct (a conforming client counts every byte it sent); the test's client model did not count the typed line.
- Reproduce run of `--test pty` on aa8cecb (qa-artifacts/NGF1/pty-repro.log): 6 of the 7 gate reds came back with the same messages (cancel `!with_marker(&m).is_empty()`, kill-signal `left: 0 right: 3`, tab-close `left: 0 right: 2`, three `Busy("input past its credit")`); `pty_seventeenth_is_busy...` passed this time, so that one is timing-dependent.
- Root cause 3 (seventeenth, "no event on 20", a real server defect): in `vr-server/src/pty.rs` `open()` the PTY slot (`_slot`, the first local) drops last, after `stream.finish(res)` has already sent the `PtyExit` answer. A client that opens a new terminal as soon as it reads that answer (the test does: Kill ids[0], read its answer, open stream 20) can reach `Slot::take` before the slot is back and gets `Busy("too many terminals")` as a Res. The test's `event()` puts a Res into its backlog and then panics "no event on 20", which hides that answer. The window is short, so it shows only on a loaded host: the gate ran the full workspace, and since N5 each of the 16 PTYs is a login bash sourcing /etc/profile.d, which adds load. This was latent before N5 (same server code), the extra load made it visible.
- Fix 1 (tests, drop.rs + pty.rs `prog()`): type `exec env LC_IDENTIFICATION=<marker> fakeprog <mode>`, so the program (same pid as the shell, still the session leader) carries the marker its shell got whatever the host's login profile does. Process counts, ladder and orphan checks are unchanged.
- Fix 2 (tests, pty.rs): `Helper.typed` counts bytes sent by `type_in` per stream; `Paced.before` takes that count, so `credit()` is what a conforming client really has left. The two assertions that compared with the bytes sent (`starting credit usable`, `grants never exceed what was sent`) now count the typed line too: same meaning, the whole stream's input.
- Fix 3 (server, src/pty.rs): `free_then_finish(slot, stream, res)` gives the slot back before every answer of an opened PTY (launch error, spawn error, connection already cleaning up, program end). The `Busy` answer before a slot was taken is unchanged. Test `event()` panic now prints the backlog, so a Res that came instead of an event is visible.
- rustfmt --check on the three changed files: clean.
- Green runs, one at a time through run-heavy.sh: `--test pty` 17/17, then `--test drop` 8/8 (1 ignored by design). No compiler warnings in either log.
- Nothing left running: `pgrep -af "vr-server|fakeprog|cargo test"` matched only itself.

## Files changed
- crates/vr-server/src/pty.rs: `open()` gives the PTY slot back before answering (`free_then_finish`).
- crates/vr-server/tests/pty.rs: `prog()` re-sets the marker on `exec`; `sh_quote`; `Helper.typed` + `Paced.before` count typed input against the credit; `event()` panic shows the backlog.
- crates/vr-server/tests/drop.rs: `prog()` re-sets the marker on `exec`.

## Tests added
None new. The red evidence is the existing tests on aa8cecb (reproduce run). Fix 3 has no deterministic red: the window lies between two statements on the helper's thread and cannot be widened from outside without a test hook in production code. The ordering is structural instead: every answer of an opened PTY goes through `free_then_finish`, which drops the slot first. `pty_seventeenth_is_busy_and_shutdown_ends_every_session_in_time` (kill one at the cap, then open at once) is the guard, and its panic now shows the Res if the window ever comes back.

## Commands run + result (trimmed)
- reproduce, aa8cecb: `run-heavy.sh cargo test -p vr-server --test pty` -> `test result: FAILED. 11 passed; 6 failed` (qa-artifacts/NGF1/pty-repro.log).
- `run-heavy.sh cargo test -p vr-server --test pty` -> `test result: ok. 17 passed; 0 failed; 0 ignored; finished in 8.16s` (pty-fix.log).
- `run-heavy.sh cargo test -p vr-server --test drop` -> `test result: ok. 8 passed; 0 failed; 1 ignored; finished in 12.13s` (drop-fix.log).
- `rustfmt --edition 2024 --check` on the 3 files: no output.

## Tests to run at the gate
`cargo test -p vr-server --test pty`, `cargo test -p vr-server --test drop`; the vr-server lib unit tests (`cargo test -p vr-server --lib`, pty.rs changed) were not run here (USER-20: only the two failing targets in this round).

## Snapshots
None altered or orphaned.

## Deviations
- Timeouts and assertions not loosened. The two credit assertions add the typed `exec` line to the sent side (same meaning: every byte the client sent on the stream).

## Out-of-scope noticed
- crates/vr-remote/tests/e2e_drop.rs also types `exec fakeprog`, but it finds processes by working folder, not by the marker, so the profile rewrite does not affect it.
- In pty.rs, `pty_shell_gets_only_allowed_client_env...` and `pty_children_get_the_starting_umask...` type `exec fakeprog env|limits` without re-setting the marker; they count no processes (the program exits), so their `wait_none` checks only the shell's own start environment. Left as is (they pass and assert their own behaviour).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shell quoting in the test | existing `prog()` quoting in tests/pty.rs | moved into `sh_quote`, used for args and the marker |

## Failure cases
- marker survives a login profile that rewrites locale variables: test crates/vr-server/tests/pty.rs::pty_kill_signal_ends_the_session_and_shutdown_sweeps_escaped_orphans, ::pty_tab_close_ends_recorded_descendants_that_left_the_session, ::pty_cancel_runs_the_ladder_on_the_whole_session, crates/vr-server/tests/drop.rs::drop_shutdown_cleans_up_at_once_inside_the_client_deadline
- typed input counts against the input credit: test crates/vr-server/tests/pty.rs::pty_input_credit_comes_back_as_the_program_reads_it, ::pty_repeated_large_pastes_into_a_program_that_reads_nothing_wait_and_it_lives
- slot free before the answer: test crates/vr-server/tests/pty.rs::pty_seventeenth_is_busy_and_shutdown_ends_every_session_in_time
- server ownership / auth / size limits / outward time limits: n-a: no new entry path, request or outward call; only the order of slot release and answer changed.

## Self-review
- `free_then_finish` covers every `finish` after `Slot::take` in `open()` (launch err, spawn err, track fail, end); when the stream was already taken (`None`), the slot is still dropped.
- `exec env LC_IDENTIFICATION=… fakeprog`: `env` execs in place, so the PTY child pid is still the program and session leader; counts are the same as before N5.
- `Paced.credit()` cannot underflow: `before` is at most the 22-30 bytes of the exec line, granted bytes only add.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-4 "vr-ide stays self-contained" | pass | no new dependency or tool; `env` from coreutils was already on the test PATH (/usr/bin) |
| USER-20 "Rust builds never run in parallel and never per task" | pass | only `--test pty` and `--test drop`, each through run-heavy.sh, one after the other; no full suite |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named |
| BASE-3 | pass | reds reproduced on aa8cecb before the change (pty-repro.log), green after |
| BASE-11 | pass | no checkout/restore/stash/switch; old tests read with `git diff b435261 aa8cecb` |
| BASE-37 | pass | reproduced with the failing test target first |
| BASE-38 | pass | rustfmt --check only on the 3 changed files |
| BASE-51 | n-a | no experiment or red-proof mutation was made; backups of the 3 files were taken before editing and removed at hand-back |
| BASE-54 | pass | build in qa-artifacts/NOAI/target, logs in qa-artifacts/NGF1 |
| COST-5 | pass | nothing left running (pgrep) |
| COST-15 | n-a | no goldens or snapshots touched |
| COST-26 | pass | only the two failing targets run |
