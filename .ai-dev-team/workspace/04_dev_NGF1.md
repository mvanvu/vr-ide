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

## Round 2
Gate rerun on d795169: three reds. Checked each against this task's change first.

### 1. drop_stops_reading_waits_the_grace_then_cleans_up_every_tree_and_exits ("children kept during the grace", 7 vs 5) — caused by this task's test change (round 1)
- Root cause: `prog("spew", &m, None)` returned at `PtyStarted`, while the login shell was still sourcing its profile. Since round 1 the shell's start-up commands still carry the marker (the shell got it from the helper; the profile rewrites it only part-way through), so the "five processes" wait could be met by hold + escape + 2 waits + the spew *shell*, and two short-lived profile commands (pids 2529228/2529230, right after the spew shell 2529201) then showed up in the snapshot inside the grace. Before round 1 they carried no marker (rewritten), and before N5 there was no shell.
- Fix (tests/drop.rs): `prog()` now always waits for the program's own output (`ready: &str`, no `None` case left); spew waits for `vr-spew`, which the echo of the typed `exec` line never holds. The five counted processes are then the programs only; no bound changed.
- That fix exposed a second, older problem (r2-drop-eof.log, r2-drop-eof-bt.log): the test then panicked in `written()` (drop.rs:273) inside the `wait_written_grows` loop after 37 s. A debug run (copy at qa-artifacts/NGF1/drop.rs.r2, restored with `cp`, `cmp` = 0; log r2-drop-dbg.log) showed spew = `yes vr-spew` streaming ~10 MB per 300 ms to the client while its `wchar` stayed at 1051223. This host's `yes` is uutils coreutils 0.10.0: after its first ~1 MB of write(2) calls, its output goes through calls that `wchar` does not count. So `wait_written_grows` only worked while its baseline was taken before `yes` started (round 1 returned at `PtyStarted`), and `wait_written_stops`, which proves "the helper stops reading after the drop", passed trivially on a frozen counter. That check proved nothing on this host, also before N5. With the baseline taken after the first output, nothing grows, the client sends no frame for `SILENCE` (30 s), the helper drops, and after the 6 s grace the ladder ends `yes`: 30 + 6 ≈ 37 s, then `/proc/<pid>/io` is gone.
- Fix 2 (tests/drop.rs FAKE_PROG): `spew) while :; do printf 'vr-spew …\n'; done` uses dash's builtin `printf`. That is still one process, and every byte goes through write(2), so both probes measure real output again. No bound changed.
- Alone after Fix 2: `test result: ok. 1 passed … finished in 11.87s`.
- Red proofs. Each mutated crates/vr-server/src/pty.rs `read_loop` from the copy qa-artifacts/NGF1/src-pty.rs.r2, restored with `cp`, `cmp` = 0 after each.
  - (a) Ignoring only `procs::reading`: the test still passed. After the drop the stream send fails, the reader sets `lost` and returns, so that flag is a second guard. A one-guard mutation cannot show it.
  - (b) Ignoring `procs::reading` and `lost`, and draining on a failed send: FAILED. The output never went quiet during the grace, `wait_written_stops` kept polling until the ladder ended spew at the grace end, and `written()` then hit NotFound (drop.rs:278, 9.77 s). The "stops reading after the drop" check now detects a helper that keeps reading.

### 2. remote_guard_sweep_every_registered_command ("left running past the bound": vr-remote-pty-c/o, vr-server-pty-r, vr-server-pty-w, vr-ide-remote-p)
- Not caused by `free_then_finish`. In `open()` the answer was already sent before `master` and the other locals dropped (at function end) before round 1; round 1 only moved the slot's atomic decrement ahead of `finish`. The reader/writer/waiter threads hold their own clones and end on `shared.done`, which is set before the answer in both versions.
- The leftover list itself shows the session had not ended: the client threads `vr-remote-pty-c/o` end only when the server answers the PTY stream, and `vr-server-pty-w` tid 2494160 < reader 2494161 is the waiter (spawned before the reader; comm truncates both `vr-server-pty-wait` and `-write` to 15 chars), so the shell was still alive past the 5 s ANSWER bound. A slow end of a window's server-shell session on a loaded host (the rerun target took 569 s) is a timing issue the round-1 change does not touch.
- Run alone, twice, on the round-2 tree (`-- --exact remote_guard_sweep_every_registered_command`):
  - run 1 (qa-artifacts/NGF1/r2-remote_guard.log): FAILED with a *different* symptom: "search.workspace_folder Path(…/a.txt): a local child process: pid 2631071: <the remote_guard test binary itself> --exact remote_guard_sweep_every_registered_command". A child that shows the test binary's own cmdline is a fork caught before exec: until it execs (and runs its `current_dir` chdir) it keeps the parent's argv and cwd, so `children()` + `on_server(cwd)` judge it a local child. The in-process server's spawns are children of the test process, so the sweep can catch one in that window. The same harness race was seen before ("remote_guard_sweep_every_slash_command red once (/run … a local child process)", 02_tasks.md:1466).
  - run 2 (r2-remote_guard-2.log): `test result: ok. 1 passed; 0 failed; finished in 59.56s`.
- Conclusion: intermittent sweep reds from timing races in the harness, the same with and without the round-1 server change; no code of this task involved. Not fixed here: the race is in crates/vr-ide/tests/remote_guard.rs, which another developer is editing now. Proposed follow-up for the vr-ide owner: in `children_at`, a child whose `/proc/<pid>/exe` is the test binary itself (forked, not yet exec'd) is read again until it execs or exits (fail closed at a bound), instead of being judged on the parent's argv and cwd. The "left past the bound" symptom has no proven root cause yet. The candidate is a server-shell session whose end on close took longer than ANSWER under load. A run that writes down when each window's PTY stream is cancelled and when it answers would settle it.

### 3. e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static ("server-release.toml names the builds of dist/server/manifest.toml") — gate environment: a polluted shared target, not code
- Evidence: the failing test binary (main tree; its dep-info has `CARGO_MANIFEST_DIR=/home/vu-dev/DEV/vr-ide/crates/vr-remote`) depended on build-script run `debug/build/vr-remote/971e23fdaa1b0f8c`. The dependency hash 0x7c1f3dad61904178 is byte-reversed `78419061ad3d1f7c`, that run's fingerprint. That run happened at 12:11:34 and its stdout has no `dist` watch lines, so `in_checkout` was false: there was no `.git` at `../..`. Its `helper_builds.rs` says `from server-release.toml` / `ManifestKind::Release`.
- What ran at 12:11:34: the QC copy `qa-artifacts/NG/tree` (made 12:11:17 with fresh mtimes, no `.git`), used for the red proofs gA..gF with the same CARGO_TARGET_DIR (NOAI). Cargo hashes workspace path packages relative to the workspace root, so the copy and the main tree share unit directories. The copy's build.rs run (no checkout -> release origin) was then reused by the main-tree gate build at 12:33: its rerun-if-changed inputs (build.rs, server-release.toml, relative paths) resolved to main-tree files older than 12:11:34, so cargo took it as fresh.
- Second proof of the same pollution: the first run of this round failed to compile vr-remote with `no variant … named Retired found for enum RpcError` (r2-e2e_install.log, first version), although main-tree vr-proto has it. The copy's red proofs mutated vr-proto (msg.rs, limits.rs, tests/golden.rs at 12:16) and vr-ide (legacy/leftovers.rs, legacy/tests.rs, commands/dialog.rs, cli.rs, legacy/mod.rs), and the main tree reused those mutated units as fresh.
- Repair (build cache only, no source or server-release.toml change): `CARGO_TARGET_DIR=…/NOAI/target cargo clean -p vr-proto -p vr-remote -p vr-ide` (removed 5156 files, 5.9 GiB). Then the test alone passed: `test result: ok. 1 passed; … finished in 0.11s`. The rebuilt `helper_builds.rs` says `from dist/server/manifest.toml`.
- What the repo intends (build.rs header, decide()): in a checkout whose dist/ matches its manifest, the app compiles the dist builds as `Dev`. `server-release.toml` is used only when dist equals the release builds of this version, or with no usable dist (outside a checkout, or VR_SERVER_IGNORE_DIST). A dev tree newer than the last release needs no release. No `--release` and no server-release.toml edit are needed.
- Gate procedure to prevent it: a tree copy used for red proofs must not share CARGO_TARGET_DIR with the main tree (give it `qa-artifacts/<gate>/tree-target`), or use `git worktree add` (has `.git`) plus its own target. Units the copy builds otherwise replace the main tree's.

### Round 2 changes
- crates/vr-server/tests/drop.rs: `prog(mode, marker, ready: &str)` always waits for the program's output; spew waits for `vr-spew`; comment no longer names a machine-local tool.
- crates/vr-server/tests/pty.rs: comment no longer names a machine-local tool.
- crates/vr-server/src/pty.rs: the slot comment reworded per review (final answers of `open()` go after the free; the overflow `Busy` in `run` is answered while the session still closes, its slot freed when the session ends).
- rustfmt --check on the 3 files: clean.

### Round 2 runs (each alone, through run-heavy)
- e2e_install exact: first run compile error (polluted vr-proto); after the clean, ok (1 passed).
- remote_guard sweep exact: run 1 FAILED (fork-window race, see 2), run 2 ok (1 passed, 59.56 s).
- drop exact `drop_stops_reading…`: after Fix 1 only, FAILED (frozen `wchar`, see 1); after Fix 2, ok (1 passed, 11.87 s); red proofs (a) survived and (b) red, see 1.
- `cargo test -p vr-server --test pty --test drop` (r2-pty-drop.log): drop `ok. 8 passed; 0 failed; 1 ignored; finished in 12.57s`, pty `ok. 17 passed; 0 failed; finished in 9.38s`. No warnings.
- rustfmt --check on the 3 changed files: clean. Nothing left running (pgrep). Backup copies removed after `cmp`.

### Left
- remote_guard sweep: intermittent harness races in crates/vr-ide/tests/remote_guard.rs (out of this task's scope while another developer edits vr-ide), with a proposed follow-up in 2.
- Gate procedure: red-proof tree copies need their own CARGO_TARGET_DIR (see 3).
- `cargo test -p vr-server --lib` still not run in this task (src/pty.rs changed in round 1; round 2 changed only a comment there).

### Rule compliance (round 2)
| Rule | Status | Evidence |
|---|---|---|
| USER-4 "vr-ide stays self-contained" | pass | test-only changes and a comment; no dependency or tool added |
| USER-20 "Rust builds never run in parallel and never per task" | pass | only the three failing tests and pty + drop, each through run-heavy.sh, one after another |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named; the machine-local tool name was removed from the test comments as asked |
| BASE-3 | pass | each red reproduced or explained before a fix; drop fix proven red-to-green, probe proven by red proof (b) |
| BASE-11 | pass | no checkout/restore/stash/switch |
| BASE-51 | pass | debug lines and both mutations made on copies in qa-artifacts/NGF1, restored with `cp`, `cmp` = 0 each time, copies removed |
| BASE-54 | pass | builds in qa-artifacts/NOAI/target, logs in qa-artifacts/NGF1; `cargo clean -p vr-proto -p vr-remote -p vr-ide` removed only stale derived units of the shared target (no source change), reported in 3 |
| COST-5 | pass | nothing left running (pgrep) |
| COST-26 | pass | no full suite; only the named tests and targets |
