# LT-CLOSE remote close / forget red under load: measure first, fix the real cause
- Worktree: .worktrees/lt-close (branch team/lt-close, base 0ac123e6)
- Files changed: crates/vr-server/src/procs.rs (ladder: SIGHUP again with the SIGTERM pass; doc of TERM_WAIT; 1 test), crates/vr-ide/src/remote/mod.rs (end_later waits for the helper's Shutdown up to HELPER_END_WAIT = SHUTDOWN_DEADLINE, cut to CLOSE_WAIT once the window closes; `window_closing` flag set by `shutdown`; `wait_closing(app, each)`; test-only END_WAIT for `wait_closed`), crates/vr-ide/src/remote_lifecycle_tests.rs (2 tests + helper). dist/server rebuilt in the worktree (scripts/build-server.sh, untracked).
- Tests added: procs::tests::procs_a_shell_that_let_the_first_hang_up_pass_is_hung_up_again_before_sigkill; remote_lifecycle_tests::close_waits_for_a_helper_whose_program_ignores_the_hang_up; remote_lifecycle_tests::the_window_close_does_not_wait_for_a_slow_helper_end (+ helper hold_the_ssh_tab).
- Commands run + result (trimmed output): see ## Evidence.
- Deviations from the plan (with reason): the window's close wait per closed place stays CLOSE_WAIT * 4; a place end's helper wait is now up to 10 s on its worker (never the UI thread) unless the window closes, which cuts it back to CLOSE_WAIT. No oracle changed; no existing test edited.
- Out-of-scope issues noticed: (1) `end_places` (the window's close of places still open) keeps `bounded(CLOSE_WAIT)` around `remote.shutdown`, so on quit the `-O exit` can still go before a slow helper ended (by design of the bounded window close; not red, not changed). (2) review_S15 minor (forget's in-use notice wording while the helper is still in its ladder): with this fix the forget's removal runs only after the helper ended, so that case now needs a helper end past 10 s. (3) The original 4 tests did not go red in my 3 measured load runs (1 shell race in ~100-300 closes, each hit was absorbed before an assert); the mechanism was caught in the traces and is reproduced deterministically by the new tests.

## Progress
- Read inputs: 04_dev_LOAD-TIME.md split row LT-CLOSE (hypothesis not measured), review_LOAD-TIME.md, end_later / bounded / CLOSE_WAIT (remote/mod.rs), Session::shutdown (SHUTDOWN_DEADLINE 10 s), conn.rs Exit::Shutdown -> procs::cleanup ladder (HUP 1 s, TERM 4 s, KILL).
- Known failure text (qa-artifacts/FX-M/lib2.log): forget_live_place... `the helper had ended when its removal ran left: Some(Connected) right: Some(Closed)` -> remote.shutdown(true) had not returned inside CLOSE_WAIT (2 s) when end_later went on.
- Measurement: temporary trace (originals copied to qa-artifacts/LT-CLOSE/orig/) in end_later, conn.rs Shutdown, procs::ladder (members with comm, State, SigBlk/SigIgn/SigCgt, wchan, syscall at each stage). Runs m1 (3 related, burner), m2 (3 related under 12 burners each), m3 (full lib + 3 related in parallel); traces in qa-artifacts/LT-CLOSE/trace-m{1,2,3}.log.
- Measured (not the predecessor's fork/setsid hypothesis: `Command::spawn` returns after exec, so setsid is done before `track`):
  - Usual helper Shutdown: 30 ms - 1.5 s ("gone after HUP"); a /proc scan alone takes 200-500 ms under load.
  - The red case (m1 trace 1797100236931443, m3 trace 1797101717957595): the place's server shell is an interactive login bash (`-bash`, SigIgn 0x384004 = TERM ignored, SigCgt has HUP). The cleanup's one SIGHUP lands while bash is still starting (State R); bash notes it but does not act and then sits in readline's pselect (syscall 270, wchan do_select) for good. TERM is ignored, so only SIGKILL at 5 s ends it: `conn cleanup done 6.05 s`, `remote.shutdown returned after 2.07 s`/`end_later shutdown bounded done 2.0 s state Connected` -> end_later went on (uninstall, `-O exit`, login hang-up) while the helper still ran its ladder. That is exactly the failing assertions (`the helper had ended when its removal ran left: Connected`; close_hangs_up `[(true, false)]`).
  - A second SIGHUP while bash is in readline ends it (scratchpad experiment: a HUP at the prompt ends bash 5.2.21 at once, read or unread output).
- Root causes (two, both product):
  1. vr-server procs ladder: one SIGHUP is not a hang-up for a shell that takes it while starting (a real tty hang-up also wakes its read; the helper's signal does not). The TERM stage never reaches an interactive shell (TERM ignored), so it waits for SIGKILL at 5 s.
  2. vr-ide end_later: waits for the helper's Shutdown only CLOSE_WAIT (2 s) though the helper's ladder takes up to ~6 s by design (SEC-R20) and the call's own deadline is SHUTDOWN_DEADLINE (10 s); it then closes the link / removes the helper / hangs up the login while the helper still runs (SEC-S4 order broken).
- Instrumentation removed: mod.rs, procs.rs, conn.rs restored by cp, cmp identical, `git status` clean.

## Failure cases
- A shell that takes the hang-up while starting and then waits in its prompt (the measured bash race): test crates/vr-server/src/procs.rs::procs_a_shell_that_let_the_first_hang_up_pass_is_hung_up_again_before_sigkill (dash stand-in: first HUP only resets its trap, TERM ignored; oracle: ended by SIGHUP, not SIGKILL; no wall clock).
- A place whose helper end lasts past CLOSE_WAIT (program ignoring HUP and TERM, SIGKILL at 5 s): test crates/vr-ide/src/remote_lifecycle_tests.rs::close_waits_for_a_helper_whose_program_ignores_the_hang_up (oracle unchanged from close_hangs_up: at the backend close the login runs and the helper is Closed).
- The window closes while such a place is still ending (a call that does not return soon): test remote_lifecycle_tests.rs::the_window_close_does_not_wait_for_a_slow_helper_end (window keeps its bound; link closed without waiting for the SIGKILL).
- A helper that never answers Shutdown (hung link): the wait ends at SHUTDOWN_DEADLINE (the call's own deadline) on the worker, never on the UI thread; existing test a_hung_master_and_supervisor_do_not_hold_the_close + closing_a_place_on_a_hung_link_does_not_hold_the_window.
- Fork-before-exec fd copies (PAR-RED, LEGACY-FORK): n-a: no lock or fd is waited on here; the waits are on the helper's answer and process exit.
- PTY shell between fork and setsid missing HUP: n-a (measured): `Command::spawn` returns after exec (pre_exec setsid ran), `track` comes after it; the missed HUP is the shell's own startup race, covered above.
- Timing bounds under load on 8 threads: no oracle loosened; new oracles are event/exit-status based; the one wall-clock assert (`quit <= CLOSE_WAIT * 4`) is the existing window bound.
- Server or API (ownership, size limits): n-a, no request or record path changed. Files and shared data: n-a, no file written.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a bounded wait for a step of a place's end | remote/mod.rs `bounded`, `close_now`, `CLOSE_WAIT` | `bounded` pattern reused for `bounded_helper_end` (same spawn + channel; only the limit differs) |
| the helper end's own deadline | `grep -rn SHUTDOWN_DEADLINE crates` | reused `vr_remote::session::SHUTDOWN_DEADLINE` as `HELPER_END_WAIT` (no new number) |
| the ladder's signal pass | vr-server procs.rs `pass`, `wait_gone`, `ladder` | reused `pass` with one more signal; no new stage or wait |
| a session child tracked by the helper (test) | procs.rs tests `session_child`, `track_in`, `cleanup_in` | reused |
| a connected place with a login ssh, the close spy (test) | remote_lifecycle_tests.rs `sleeping_login`, `connect_with_login`, `login_pid`, `remote_of`, `fake.on_close`, `alive`, `wait_until`; terminal_tests `wait_text`; `term::paste` | reused; new helper `hold_the_ssh_tab` (two tests use it) |
| capabilities.md | `grep -n "bounded\|CLOSE_WAIT\|ladder" $TEAM_STATE/capabilities.md` | procs.rs line updated with the ladder's second SIGHUP; the vr-ide helpers are private, nothing new to list |

## Self-review
- The helper end's wait (`bounded_helper_end`) runs only on the place's end worker, never on the UI thread; it looks at `window_closing` every 50 ms (`WINDOW_CHECK`), cost negligible.
- Window close: `shutdown` sets `window_closing` before `wait_closing(CLOSE_WAIT * 4)`; an end still waiting for its helper then stops at CLOSE_WAIT from its own start (at once if already past), so the window's bound per closed place is unchanged (test `the_window_close_does_not_wait_for_a_slow_helper_end`; existing `closing_a_place_on_a_hung_link_does_not_hold_the_window`).
- `window_closing` is never reset: `shutdown` is called once, from event_loop.rs at the window's end; nothing reuses `RemoteUi` after it.
- A hung helper: `Session::shutdown` already gives up at SHUTDOWN_DEADLINE, the same bound as `HELPER_END_WAIT`, so the worker ends at most at `END_WAIT` (= 10 s + 3 × CLOSE_WAIT); `wait_closed` (tests only) waits that long.
- Server ladder: the second SIGHUP goes with SIGTERM in the existing pass at 1 s; a program that already ended on the first one is not signalled (pass walks live members only); a program that ignores HUP still gets SIGTERM, then SIGKILL at 5 s (SEC-R20 timing unchanged; `procs_*` ladder tests green).
- The order SEC-S4 (helper ended -> link closed -> login hung up) now holds also when the helper's end lasts past CLOSE_WAIT; forget's removal runs after the helper ended (in-use files are not removed under a running program).
- Open point for the reviewer: a reconnect to the same target while an earlier end still runs. Before, that end ran at most ~2 s past the helper call; now up to 10 s when a server program ignores HUP and TERM. The end closes only its own link (`close_now(link)`), so a new connect is not cut by it; not changed here.
- No oracle loosened, no existing test edited; the new oracles are exit-status / event based; the one wall-clock assert (`quit <= CLOSE_WAIT * 4`) is the existing window bound.

## Rule compliance

## Evidence
Copies (BASE-51): qa-artifacts/LT-CLOSE/orig/{mod.rs,procs.rs,conn.rs} = 0ac123e6 (cmp identical to `git show 0ac123e6:`); qa-artifacts/LT-CLOSE/mod.rs.fixed = final remote/mod.rs (cmp identical after the mutation was copied back); conn.rs has no diff against 0ac123e6 (trace lines removed by cp).
```
# red proofs (round 0, logs in qa-artifacts/LT-CLOSE/)
red-srv.log  (new procs test on the base ladder)        FAILED 0 passed; 1 failed -- ended by ExitStatus(unix_wait_status(9)), not by the second hang-up (left Some(9) right Some(1))
red-ide.log  (new lifecycle tests on the base end_later) FAILED 1 passed; 1 failed -- close_waits_for_a_helper_whose_program_ignores_the_hang_up: left [(true, false)] right [(true, true)]
red-mut.log  (mutation: `window_closing` never read, copy mod.rs.fixed restored + cmp)  FAILED 0 passed; 1 failed -- the_window_close_does_not_wait_for_a_slow_helper_end: "the link closed before the helper's SIGKILL" left [true] right [false]

# final tree (git diff 0ac123e6: 3 files, +167/-15), CARGO_TARGET_DIR=qa-artifacts/LT-CLOSE/target, all through run-heavy (h2-*.log)
cargo check --workspace --all-targets                                  rc=0  Finished `dev` profile in 2m 39s
# related, 3 runs in parallel, each with 12 busy loops alive (8 CPUs): cargo test -p vr-ide --lib -- remote_lifecycle_ remote_forget_
h2 ide1  test result: ok. 56 passed; 0 failed; 0 ignored; 1799 filtered out; finished in 10.15s
h2 ide2  test result: ok. 56 passed; 0 failed; 0 ignored; 1799 filtered out; finished in 9.84s
h2 ide3  test result: ok. 56 passed; 0 failed; 0 ignored; 1799 filtered out; finished in 10.74s
  (each run: close_hangs_up_the_login_after_the_helper_and_the_master, disconnect_one_of_two_hosts_leaves_other, a_hung_master_and_supervisor_do_not_hold_the_close, forget_live_place_disconnects_first…, and the 2 new tests: ok)
# same load: cargo test -p vr-server procs
h2 srv1  test result: ok. 9 passed; 0 failed; 66 filtered out; finished in 2.33s
h2 srv2  test result: ok. 9 passed; 0 failed; 66 filtered out; finished in 2.42s
h2 srv3  test result: ok. 9 passed; 0 failed; 66 filtered out; finished in 2.26s
# mapped guard tests
cargo test -p vr-ide --lib place_audit       rc=0  ok. 22 passed; 0 failed
cargo test -p vr-ide --test remote_guard     rc=0  ok. 26 passed; 0 failed (629 s)
# profile guard, as written
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings   rc=0  Finished `dev` profile in 24.72s
# helper build in this worktree (round 0, after the last procs.rs edit 02:06:12)
scripts/build-server.sh rc=0 02:06:55; scripts/build-server.sh --check rc=0 "build-server: check passed"
```
Earlier load measurements (m1-m3, gl1) are in the progress file; m3's full run failure `place_audit_every_audited_line_is_marked` (remote/mod.rs:1333 std::fs) was the temporary trace line, gone in the final tree (h2 audit 22/22).
Nothing left running: burners are `timeout`-bounded and killed by pid in burnrun.sh; no test or cargo process of this task left; qa-artifacts/LT-CLOSE/target removed after the run (logs kept).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | 3 files of the row: remote/mod.rs, remote_lifecycle_tests.rs, vr-server procs.rs; out-of-scope points only written up |
| BASE-3 | pass | red-srv / red-ide / red-mut each red for the named reason (Evidence) |
| BASE-6 | pass | comments describe current behaviour; no task ids or history in code |
| BASE-14 | pass | builds and runs as background tasks, no polling |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes and progress.txt kept from the start |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard run as written: fmt --check + clippy -D warnings rc=0 |
| BASE-37 | pass | the load failure was measured in traces (m1-m3) before the fix; no running-app replay needed beyond the tests (helper ladder exercised by the real vr-server binary in remote_lifecycle) |
| BASE-38 | pass | no formatter run beyond the check; fmt --check clean on the whole workspace |
| BASE-42 | pass | no runner, thread or timeout setting changed; same constants on CI |
| BASE-51 | pass | orig/ and mod.rs.fixed copies; trace and mutation undone by cp, cmp identical |
| BASE-54 | pass | logs, copies, scripts, target only in qa-artifacts/LT-CLOSE; target removed |
| BASE-56 | pass | only the two causes measured are fixed; no extra behaviour |
| COST-1 | pass | every cargo command through run-heavy.sh |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads and one script per run |
| COST-10 | pass | related set: remote_lifecycle_, remote_forget_, vr-server procs |
| COST-16 | pass | trimmed output in Evidence |
| COST-23 | pass | progress line per case group (progress.txt) |
| COST-26 | pass | no full suite in the final evidence |
| COST-31 | pass | Failure cases, each with a test or n-a |
| LIFE-11 | pass | Forget's helper removal runs only after the helper ended its processes (in-use files are not removed under a running program): `end_later` order, remote_forget_* green 3x under load |
| USER-20 "there is NO one-Rust-build-at-a-time rule in this repo. Cargo commands go through run-heavy with heavy_slots sized from the machine" | pass | every cargo command through run-heavy.sh; parallel related runs under load |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | tests and notes use neutral names (bob@h, held-5, temp dirs) |

n-a: BASE-2 (no contract change: Shutdown request/answer unchanged) · BASE-4, BASE-5 (no plan or spec change) · BASE-7 (leader commits) · BASE-8, BASE-28 (no dependency change) · BASE-9, BASE-21, BASE-41 (no input boundary, secret or credential) · BASE-10 (merged into COST-26) · BASE-11, BASE-13 (own worktree; no stash/checkout; no untracked file deleted outside qa-artifacts) · BASE-12 (no other repository) · BASE-15 (no process stopped by hand) · BASE-17 (nothing installed) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-22 (no new config or env names) · BASE-23 (one entry: end_later, used by every place end) · BASE-26, BASE-27, BASE-30 (no rewrite, no shared test data or fakes changed) · BASE-29, BASE-40 (no browser, no outward write) · BASE-31 (no container) · BASE-32 (no recorded decision changed) · BASE-33 (no other system) · BASE-34 (nothing denied) · BASE-35, BASE-52 (leader) · BASE-36 (no app scope change) · BASE-39 (no schema) · BASE-43 (no access rule) · BASE-44, BASE-55 (no UI flow) · BASE-45 (no AC wording) · BASE-46 (no app runtime evidence) · BASE-47 (no shown value) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (not a verifier) · BASE-53 (no stored value)
n-a: COST-2, COST-6, COST-7, COST-19, COST-20, COST-21, COST-24 (no UI or qc work) · COST-3 (no polling) · COST-4, COST-9 (merged into COST-26 / COST-5) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-13 (no audit) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-18 (no full run in the evidence) · COST-25 (no hand-over left) · COST-28 (no flake rerun) · COST-30 (reviewer) · COST-37, COST-38, COST-39 (USER-20 revised: no one-build rule; checks and tests run through run-heavy in this task's target dir)
n-a: LIFE-1, LIFE-2, LIFE-3, LIFE-4, LIFE-5, LIFE-6, LIFE-7, LIFE-8, LIFE-9, LIFE-10 (no CRUD entity, trash view, API, bulk endpoint or database)

DONE LT-CLOSE
