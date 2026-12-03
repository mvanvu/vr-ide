# DC7b — unblock the AC-C4 busy child in tests/cleanup_latency.rs (D231)
Mode: fix · side: be · worktree .claude/worktrees/dc7b (branch team/dc7b)

## Progress
- read: prio.rs, orch/shim.rs, orch/watchdog.rs, cli.rs (orch_shim), main.rs dispatch, tests/cleanup_latency.rs, Cargo.toml, GATE2c in 05_qc_report.md
- code: `[[test]] cleanup_latency harness = false` + test-binary `main` dispatching the shim; rustfmt clean (no diff)
- check: queued `cargo check --workspace --all-targets` via run-heavy.sh (background) → rc 0, no warnings; log qa-artifacts/DC7b/check.log

## Cause (found by reading, USER-20)
- `tests/cleanup_latency.rs` (old line 245) builds the child with `prio::command` (crates/vr-ide/src/cleanup/prio.rs:41) → `Watchdog::command` (crates/vr-ide/src/orch/watchdog.rs:217) → `Shim::current().command(..)` (crates/vr-ide/src/orch/shim.rs:144-161).
- `Shim::current()` sets `test_entry: cfg!(test)`. The lib's unit tests get the re-exec into `tests::shim_entry`; an integration test links the lib built **without** `cfg(test)`, so `test_entry` is false and the command is `Command::new("/proc/self/exe")` + `orch-shim --parent <pid> --wall-ms .. --grace-ms .. -- sh -c 'while :; do :; done'` (shim.rs:51, 158).
- vr-ide's real `main` dispatches that through `cli::orch_shim` (crates/vr-ide/src/main.rs:51-52, cli.rs:198). In the integration test `/proc/self/exe` is the libtest binary: libtest took `orch-shim` as a filter and rejected `--parent` ("error: Unrecognized option: 'parent'"), exit 101. So `prio::run` saw the shim exit by itself → `ChildEnd::Exited(101)`, the CPU load never ran, and the leak assert at the old line 447 fired.

## Fix (route chosen)
- `crates/vr-ide/Cargo.toml`: `[[test]] name = "cleanup_latency", harness = false` (with a why-comment).
- `crates/vr-ide/tests/cleanup_latency.rs`: a `main` that first does exactly what vr-ide's `main` does for the shim — `if let Some(rest) = vr_ide::cli::orch_shim(&args) { exit(vr_ide::orch::shim::main(rest)) }` — and otherwise acts as a one-test harness (`HarnessArgs`): runs the gate only with `--ignored` / `--include-ignored` (so plain `cargo test` keeps it ignored, as `#[ignore]` did), honours name filters, `--exact`, `--skip`, `--list` (`<name>: test`), tolerates the other libtest flags (`--nocapture`, `--test-threads=N`, ...), prints libtest-shaped summary lines; a failed gate still panics → exit 101 as a libtest failure. The `#[test]`/`#[ignore]` attributes are gone from the gate fn, which `main` calls; its body, the measurement, `child_ended_by_stop` (leak assert) and every gate are unchanged. Module docs explain why the harness is off.
- Why this route: no product change (prio.rs / shim.rs untouched, so there is no test seam for a shim executable to add); it reuses the product's own dispatch (`cli::orch_shim`, `orch::shim::main`), so the child really goes through the cleanup's prio path → shim → `sh` exactly as in vr-ide. `env!("CARGO_BIN_EXE_vr-ide")` was rejected: the shim program is the fixed `/proc/self/exe` with no seam, and `Shimmed`'s `Command` cannot change its program after construction. A pre-main constructor in the libtest binary would need `unsafe` `.init_array` code — not clean.
- Same command as before: `cargo test --release -p vr-ide --test cleanup_latency -- --ignored --nocapture`.

## Why the child now runs and ends by Stop
1. `prio::command` → `/proc/self/exe orch-shim --parent <test pid> --wall-ms 300000 --grace-ms 3000 -- sh -c 'while :; do :; done'`, pre_exec setpriority 19 + idle IO class (prio.rs:44-50), spawned by `Watchdog::spawn_shimmed` as its own group leader.
2. `/proc/self/exe` is the test binary; its `main` matches `cli::orch_shim` (first arg `orch-shim`, second `--parent`) and runs `orch::shim::main`, which parses the args and runs the busy `sh` below it (inheriting nice 19 / idle IO) with the test process as the watched parent.
3. `Load::finish` (and `Drop`) sets `stop`; `prio::run` polls it every 50 ms, records `ended = Some((now, true))` and calls `tracker.terminate()` (SIGTERM to the group, SIGKILL after `TERM_GRACE`) → the wait returns → `ChildEnd::Ended { by_stop: true, .. }`, which `child_ended_by_stop` asserts for both loaded runs. No leak: the group is signalled and reaped by the watchdog; the shim also dies with the test process via its pidfd watch (COST-39).
- Not run here (USER-20: no cargo test); the release run is the QC gate's.

## Files changed
- crates/vr-ide/Cargo.toml
- crates/vr-ide/tests/cleanup_latency.rs

## Commands run
- `rustfmt --edition 2024 crates/vr-ide/tests/cleanup_latency.rs` → no diff vs the pre-fmt copy (qa-artifacts/DC7b/cleanup_latency.pre-fmt.rs; `diff` rc 0)
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR=qa-artifacts/gate1/target):
```
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/dc7b/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.32s
rc=0
```
  0 warnings, 0 errors.

## Tests for the gate
- `cleanup_latency` (release, `-- --ignored --nocapture`): idle / unpaced / throttled p50/p95/max, then `child_ended_by_stop` for unpaced and throttled must now pass (expected `Ended { by_stop: true, .. }`, no "Unrecognized option: 'parent'" on stderr). Plain `cargo test -p vr-ide --test cleanup_latency` must print `... ignored, latency gate: ...` and exit 0.

## Deviations
- None from the brief: Cargo.toml was named in the brief as the harness=false route; prio.rs untouched.

## Out-of-scope issues noticed
- None.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shim dispatch in a non-vr-ide binary | main.rs:51-52, cli.rs:198, orch/shim.rs:166 | reused `vr_ide::cli::orch_shim` + `vr_ide::orch::shim::main` as-is |
| shim executable seam | shim.rs `Shim`, watchdog.rs `Watchdog::command`, `grep shim_exe/CARGO_BIN_EXE` | none exists (only `cfg(test)` re-exec for lib unit tests); not added — product unchanged |

## Self-review
- Diff only in the two files on the board row; gate body, numbers and leak assert unchanged; ignored-by-default behaviour kept; argument parsing cannot swallow `orch-shim` args (shim dispatch runs first).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/reset run; `git status --short` shows 2 unstaged files |
| BASE-24 | pass | no merge in this task; nothing staged |
| BASE-16 | pass | `## Reuse`: product's `cli::orch_shim` + `orch::shim::main` reused, no new seam |
| COST-8 | pass | edits with Edit/Write only; no heredoc / sed -i |
| USER-20 "Rust builds never run in parallel and never per task … (amended) each task may run ONE queued compile check" | pass | one queued `cargo check --workspace --all-targets` via run-heavy.sh, rc 0; no cargo test; cause found by reading (## Cause) |
| BASE-38 | pass | rustfmt only on tests/cleanup_latency.rs; no diff |
| BASE-14 | pass | check ran as a background task, turn ended, no sleep loop |
| BASE-15 | pass | no process signalled; the background check ended by itself (exit 0) |
| BASE-17 | pass | no toolchain/tool installed |
| BASE-19 | pass | notes created before the first change, progress lines per step |
| COST-39 | pass | child path ends by Stop → `tracker.terminate()` (prio.rs:123-126) and is asserted by `child_ended_by_stop` (unchanged); run-heavy.sh reported no leftover processes |
| AC-C4 | pass | measured with a real CPU-busy `sh` child under `prio::command`/`prio::run` (nice 19, idle IO) via the real shim dispatch; numbers come from the QC release run (not run here per USER-20) |
n-a: none
