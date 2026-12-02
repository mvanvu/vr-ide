# DC7 cleanup latency test (AC-C4)
- Files changed: `crates/vr-ide/tests/cleanup_latency.rs` (new, in worktree /home/rainy/DEV/vr-ide/.claude/worktrees/dc7, branch team/dc7). No other file touched.
- Tests added: `typing_latency_during_a_scan_and_a_busy_child_stays_within_the_gate` (`#[ignore]`).
- Progress: read plan §5/Rev 2.1 -> test written -> rustfmt on that file -> one `cargo check --workspace --all-targets` via run-heavy.sh: `Finished dev profile ... in 37.00s`, no warnings or errors.
- Not run (USER-20): the test itself; it runs at the gate. Because it was never run, two assumptions are unproven: the typed `x` keys reach the editor (the test asserts "xxxxxxxx" on screen after the idle run and fails with a clear message if not) and the 200k tree build time.

## Test design
- Typist: `App::new` on a temp dir, `open_path` of a 5,000-line file, 120x40 `TestBackend`, own `NullFrontend`; each key is one `event_loop::step` call, timed from before the call to after it returns (key -> frame, draw included).
- 50 untimed warm-up keys, then 500 timed keys, one every 5 ms (fast typing; the load keeps running between keys).
- Run 1 idle. Run 2 with load started the way a pass starts it:
  - worker thread: `prio::lower_current_thread()` then `fsx::walk` over a generated tree (200 dirs x 5 subdirs x 199 files = 200,000 files + 1,200 dirs, temp dir, removed on drop) repeated until Stop, with an unpaced `Pace` that only counts batches and honours Stop. Deliberately no input pause or PSI throttle: worst case where only nice 19 / idle IO protect the UI.
  - CPU-busy fake `cargo clean`: `sh -c 'while :; do :; done'` through `prio::command` + `prio::run` (nice 19, idle IO class, watchdog, TERM then KILL).
  - 500 ms settle before the first timed key.
- Sanity asserts: scan batches > 0 during the run (load really applied); child ended by Stop (`ChildEnd::Ended{by_stop:true}`) and both threads joined (no leaked process, COST-39); typed text visible.
- Prints `p50/p95/max` for idle and during, plus walk batches and finished walks.

## Gate formula
pass iff `p95_during <= 1.10 * p95_idle` OR `p95_during <= 16 ms` (percentile = sorted[ceil(0.95*n)-1]).

## qc command (gate, release, heavy wrapper, shared target)
```
export TEAM_BIN=... TEAM_STATE=... TEAM_WS=... PATH=$HOME/.cargo/bin:$PATH CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/gate1/target
$TEAM_BIN/run-heavy.sh cargo test --release -p vr-ide --test cleanup_latency -- --ignored --nocapture
```
Run it once on a quiet machine, then once more with the real-machine extras below; keep the printed p50/p95/max lines in the QA report.

## Real-machine extras qc records (gate QA step)
Taken just before, during (at ~2 s into the loaded run) and after the test, all from a shell next to the run:
- `/proc/pressure/io` and `/proc/pressure/cpu` (`some avg10`, `full avg10`)
- `/proc/loadavg`
- the walker/worker: `/proc/<pid>/io` (`rchar`, `read_bytes`, `syscr`) of the test process and its `sh` child (find the child with `pgrep -P <test pid>`), plus `ps -o pid,ni,cls,pri,%cpu -p <pid>` to show nice 19; `ionice -p <pid>` shows the idle class when the block queue honours it.
- Note in the report whether the machine had other load (loadavg before the run) since the gate is relative to idle on the same machine.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| step loop, TestBackend | `event_loop::step`, ai_tests.rs usage | reused; `FakeFrontend` is test-private so a 10-line `NullFrontend` is in the file |
| cleanup walk / priority / child run | `cleanup::{fsx,prio,throttle}` pub API | reused `fsx::walk`, `prio::{command,run,lower_current_thread}`, `Pace` |
| fakes from DC1-DC6 tests | `cleanup/tests.rs` | crate-private, not reachable from tests/; the real engine pieces are used instead |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage, commit, stash, checkout, restore or reset run |
| BASE-24 | pass | no merge conflict in this task |
| BASE-16 | pass | `## Reuse` table above |
| COST-8 | pass | files written with Write; no heredocs |
| USER-20 | pass | USER-20 "plugin 1.0.51 batch mode applies — each task may run ONE queued compile check (`cargo check --workspace --all-targets` through run-heavy, shared target dir, no tests, no link); no other cargo command per task": one `cargo check --workspace --all-targets` via run-heavy.sh; no cargo test, no release build |
| AC-C4 | pass | test written to the gate formula; compiles (check clean); run itself is qc's at the gate |
| COST-39 | pass | the test asserts the busy child ended by Stop and joins both threads; nothing of mine left running |
n-a: BASE-1..10, 12..23, 25.. other rules not exercised by a single new `#[ignore]` test file.

## Fix round 1
1. [major] fixed: `crates/vr-ide/tests/cleanup_latency.rs` now has two gated loaded runs after the idle run. "unpaced" is the worst-case line (no pacing, as before). "throttled" paces the walk with the product's `Throttle::with_baseline` (RealClock, SysProbes, zero PSI baseline) on a shared `Arc<AtomicU64>` input that `Typist::press` increments on every key. The walker's `Counted` pace wraps the throttle and counts batches. The test prints p50/p95/max, walk batches (total and during the keys), full walks and the throttle's final `Flow` for both runs. It asserts the throttle was in the loop: final flow `PausedInput` or fewer batches during the keys than the unpaced run. Both runs are gated with the same formula (p95 <= 1.10 x idle p95 or <= 16 ms). Not run (USER-20). The real `Ctx`/pass entry is crate-private, so the `Throttle` path was used.
2. [minor] fixed: `Load` guard struct; its `Drop` sets Stop and joins the walker and child threads (also on a panic). The child's `io::Result<ChildEnd>` is kept (no `.ok()`) and asserted to be `Ended { by_stop: true }` for both runs.
- Check: one `cargo check --workspace --all-targets` via run-heavy.sh, exit 0 (output tail above shows Finished). Nothing left running.
