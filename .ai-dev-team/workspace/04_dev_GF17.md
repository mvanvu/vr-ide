# GF17 — e2e_drop cut-before-end tests (GATE-WS2FU)

Worktree `.claude/worktrees/ws2fu-int` (team/ws2fu at 5f7a69c). Gate fix mode; no commit.

## Progress
- started: reproduce the two failing tests
- step: added temporary diagnostics to the failure message of crates/vr-remote/tests/e2e_drop.rs (process states, pipe sizes, queued bytes)
- step: root cause found; diagnostics removed (edited back by hand: `git checkout` is denied by BASE-11)
- step: test counts bytes queued in the FIFO to the helper (`common::queued_out`); two tests green, whole file green twice, rustfmt + clippy clean

## Root cause (test precondition, not the save/drop path)
`cut_before_end` decided "the save's first bytes left the client" from `rchar` in `/proc/<relay>/io`, the relay `cat`'s read count. On this host `cat` is **uutils coreutils 0.10.0** (`cat --version`), which copies pipe to pipe with `splice` through its own pipe (resized to 1 MiB) and also enlarges its output pipe to 1 MiB (`F_SETPIPE_SZ`). `splice` is not counted in `rchar`, so the counter never grows however much the relay moves.

Evidence (temporary diagnostics, failing run):
- `strace cat` on a pipe: `pipe2([3,4])`, `fcntl(3, F_SETPIPE_SZ, 1048576)`, `splice(0, NULL, 4, …)`, `splice(3, NULL, 1, …)`; no `read` of data.
- At r0: relay `rchar=178790 wchan=pipe_wait_readable`, FIFO `ch.*/i` size 1048576 queued 0.
- At the timeout: relay `rchar=178790` (unchanged) `wchan=pipe_wait_writable`; its stdin pipe size 65536 queued 65536 (full); the FIFO to the stopped helper size 1048576 **queued 1011986**. So the client did send the save (about 1 MiB past the relay); only the measurement missed it.

The save path, the cut detection and the helper's cleanup are correct: with the precondition measured correctly both tests pass, still asserting the old file (bytes and inode) is kept and no temp is left (3 rounds).

## Change
- `crates/vr-remote/tests/common/mod.rs`: `read_bytes` (rchar) replaced by `queued_out(pid)`: `FIONREAD` on `/proc/<pid>/fd/1` opened `O_RDONLY|O_NONBLOCK` only to ask (bytes waiting unread in the relay's FIFO to the helper). `read_bytes` had no other user.
- `crates/vr-remote/tests/e2e_drop.rs` `cut_before_end`: waits for `queued_out(up) >= q0 + 32 KiB` (helper stopped, so nothing drains the FIFO); comments state why reads are not counted and the bound (stdin pipe + splice pipe up to 1 MiB + FIFO 64 KiB or 1 MiB, far below the 6 MiB, so `End` never passes). Works for GNU `cat` (64 KiB FIFO, read/write) and uutils (splice). Every assertion after the precondition is unchanged.
- No src change, vr-server not rebuilt (no `--lib` run needed).

## Commands (all cargo through run-heavy, one at a time)
- `run-heavy.sh cargo test -p vr-remote --features testkit --test e2e_drop e2e_drop_cut_before_end_keeps_the_old_file` (with diagnostics, x2): `FAILED. 0 passed; 1 failed` — evidence above.
- `run-heavy.sh cargo test -p vr-remote --features testkit --test e2e_drop cut_before_end`: `test result: ok. 2 passed; 0 failed; … 7 filtered out; finished in 3.73s`
- `run-heavy.sh cargo test -p vr-remote --features testkit --test e2e_drop` run 1: `test result: ok. 9 passed; 0 failed; 0 ignored; … finished in 31.62s`
- same, run 2: `test result: ok. 9 passed; 0 failed; 0 ignored; … finished in 31.75s`
- `rustfmt --edition 2024 --check crates/vr-remote/tests/e2e_drop.rs crates/vr-remote/tests/common/mod.rs`: rc 0
- `run-heavy.sh cargo clippy -p vr-remote --features testkit --test e2e_drop -- -D warnings`: `Finished`, 0 warnings
- leftovers: `ps -u 1000 | grep vr-server`: none; no `/tmp/r30-*` left.

## Reuse
| Need | Found | Decision |
|---|---|---|
| queued bytes of a pipe | `rustix::io::ioctl_fionread` (rustix already a dev dependency, no new feature) | reused |
| wait with bound | `common::wait_for` | reused |

## Rule compliance

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | scope: only the failing precondition of cut_before_end and its harness helper |
| BASE-10 | pass | only e2e_drop run (file of the change) + rustfmt/clippy of changed files |
| BASE-11 | pass | `git checkout` denied; reverted diagnostics with Edit, no other route |
| BASE-14 | pass | no sleep/poll loops; tests ran in foreground through run-heavy |
| BASE-15 | pass | killed nothing; no pkill/killall |
| BASE-16 | pass | Reuse table: rustix fionread, common::wait_for |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start, progress line per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-34 | pass | the BASE-11 denial was not bypassed |
| COST-8 | pass | python heredoc edit denied; used Edit tool |
| COST-9 | pass | nothing left running (no vr-server, no r30 host dir) |
| SEC-16 | pass | test-only change; no secrets, no logging of file text; FIFO opened read-only non-blocking only to query |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings; vr-ide adapts instead" | pass | test adapts to the host's uutils cat; no system or settings change |
| USER-20 "Rust builds never run in parallel; cargo one at a time through run-heavy (amended: heavy_slots 1)" | pass | every cargo command through run-heavy, sequential; gate-fix brief allowed the failing test file runs |

n-a: BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-12, BASE-13, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55, COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39 — test-only gate fix of one e2e precondition: no UI, plan, contract, schema, merge, browser, emulator, design or dependency change these rules cover.
