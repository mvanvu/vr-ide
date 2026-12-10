# Review NGF1 — gate fix: vr-server drop/pty reds (commit d795169)

Verdict: **APPROVED** (2 minor findings, no blocker/major)

## Findings

[minor] crates/vr-server/src/pty.rs:495-496 — the comment says "every answer below" waits for the slot, but one answer does not
Scenario: a client with 16 PTYs open sends input past its credit on one of them. `run()` (pty.rs:663-665, called below in `open()`) answers `Busy("input past its credit")` while the slot is still held and the session is still closing. If the client opens a terminal as soon as it reads that answer, it gets `Busy("too many terminals")` until the ladder ends. The cause was already there before this task, and only a client that breaks the protocol can reach it. Freeing the slot at that point would break the stronger rule that a slot is never freed while its PTY still runs. So the code is right and the comment is wrong.
Fix: reword the comment to say "every final answer of `open()` (launch, spawn, track, end) goes out after the slot is free; the overflow answer in `run()` goes out while the session is still closing, and its slot comes back when the session ends".

[minor] crates/vr-server/tests/drop.rs:161-163, crates/vr-server/tests/pty.rs:272-273 — the comments name a tool from the developer's own machine
Scenario: `locale-check` is not a standard tool, is not in the repo, and is only on the developer's host (the notes trace it to `/etc/profile.d/01-locale-fix.sh`). Other contributors cannot tell what it is, and the comment puts a detail of the user's host setup into tracked code. It names no project, customer, host, key file, account or company, so USER-21 still passes.
Fix: "a login profile may rewrite locale variables it does not recognise", with no tool name.

## Checked, no finding
- Slot ownership: `Slot` is moved into `free_then_finish` or dropped on the `None` arm (pty.rs:601-604), so Rust ownership rules out a double free or a leak. A panic in `finish` drops it once while unwinding. The early `Busy` (before `take`) is unchanged.
- Every path after `take`:
  - Launch error and spawn error: no child exists yet.
  - Track fail: the process group gets KILL and the leader is reaped before the free.
  - End: `run` returns only after the leader was reaped (`status.is_some()`), and the `open` map entry is removed before the free.
  - Cancel and Shutdown: the answer goes out on the end path, after the free.
- The order of the free against the next open: `fetch_sub(AcqRel)` runs before the frame is sent (same thread), and the new `take` comes after the client reads that frame. Nothing else reads `slots` (the shutdown code does not), so no new race between opens, kills and shutdown.
- The slot is now freed before `open()`'s local `master` Arc is dropped. For a moment that allows 16+1 master fds. The reader and writer threads already outlived the slot before this change (they are never joined), so this adds no new kind of overrun.
- Tests:
  - `exec env LC_IDENTIFICATION=<m> fakeprog`: `env` replaces itself in place, so the pid and session leader stay the same and the process counts, ladder and orphan sweep keep their meaning.
  - `sh_quote` is correct single-quote escaping. The drop.rs markers (`vrdrop-<pid>-<name>`) and modes need no quoting.
  - `before + sent` in the two credit assertions still means "every byte sent on the stream", because the typed line is part of the owed input until a 64 KiB grant batch.
  - `credit()` cannot underflow: `before` is far below INPUT_CREDIT.
  - No timeout changed.

## Files read
- `git show d795169` (crates/vr-server/src/pty.rs, tests/drop.rs, tests/pty.rs, 04_dev_NGF1.md)
- crates/vr-server/src/pty.rs:430-810 (Slot, Shared, open, run, read_loop, write_loop)
- crates/vr-server/tests/drop.rs:140-260; crates/vr-server/tests/pty.rs:736-935
- crates/vr-server/src/dispatch.rs:331-380 (tests module, checked for a way to build a Stream in a unit test)

## Rule check NGF1
| Rule | Status | Evidence |
|---|---|---|
| free_then_finish frees the slot before each answer, on every path, with no double free, leak, early free or new race | pass | pty.rs:505,512,524,602-603. Ownership is moved, so there is no double free. The child has been reaped (or never existed) before each free. `slots` is used only for the cap. The overflow answer in `run()` is the documented exception (minor 1). |
| Test changes keep every assertion's meaning; no timeout loosened | pass | Same pid after `env` replaces itself. The credit assertions count every byte sent on the stream. No timeout changed in the diff. |
| sh_quote is correct for the marker and mode values | pass | pty.rs:395-397, standard `'\''` escaping. The drop.rs values are `[a-z0-9-]` only. |
| USER-4 "vr-ide stays self-contained" | pass | No new dependency. `env` comes from coreutils on the test PATH and is used only in tests. |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | Nothing of that kind is named. A tool from the developer's host appears in comments (minor 2). |
| BASE-3 / COST-31 failure cases | pass | Notes: 6/7 reds reproduced on aa8cecb. Each failure case maps to an existing test. |

## Round 2 re-check (commit 7fcbd1a)

Verdict: **APPROVED**. No new findings. Both round-1 minors are fixed.

- Minor 1: fixed. pty.rs:495-498 now limits the claim to the final answers of `open()` and names the input-overflow `Busy` in `run` as the exception, with its slot freed when the session ends. Only the comment changed in src/pty.rs.
- Minor 2: fixed. drop.rs:167-169 and pty.rs:272-273 say "does not recognise" and name no tool. The new FAKE_PROG doc comment (drop.rs:31-35) says only "a `yes`" and names no product or host.
- Ready strings: the shell echoes the typed line `exec env LC_IDENTIFICATION=vrdrop-<pid>-<name> fakeprog <mode>`. That line never contains `READY` (upper case; markers and modes are lower case) or `vr-spew` (the echo has `spew` and `vrdrop-…`, never `vr-spew`). Only the program's own output can satisfy the wait. `out` is per call and only collects Data from the stream itself.
- No assertion loosened: the `ready: None` shortcut (return at `PtyStarted`) is gone, so each prog now also waits for the program's output. That is stricter, and it is what keeps the profile's start-up commands out of the five-process count. Every `assert`, `wait_until` count (4/5), GRACE (6 s / 60 s), WAIT (60 s), the 400 ms quiet window, the `GRACE + 20 s` bound and the shutdown deadline are unchanged in the diff.
- Spew: `/bin/sh` is dash. Builtin `printf` in a `while :` loop forks nothing, so it is still one process with the same pid (the five-process count holds), and each line is one write(2) counted by `wchar`. With a full PTY the write blocks, so `wait_written_stops` measures real quiet. Red proof (b) in the notes shows that a helper that keeps reading now fails the test. Cleanup is unchanged: the ladder's SIGKILL ends the loop, and `left.is_empty()` still asserts it.
- Round-2 notes item 2 (remote_guard) and item 3 (polluted shared target): no code of this task is involved. I did not review them further.

### Files read (round 2)
- `git show 7fcbd1a` (crates/ diff); crates/vr-server/tests/drop.rs:270-365; 04_dev_NGF1.md "## Round 2"

### Rule check NGF1 (round 2)
| Rule | Status | Evidence |
|---|---|---|
| No assertion or timeout loosened | pass | The diff changes no bound. The `None` path is removed, which makes the tests stricter. |
| Ready strings unique to the program's output | pass | `READY` and `vr-spew` never appear in the echoed `exec` line. |
| Round-1 minors fixed | pass | pty.rs:495-498; drop.rs:167-169; pty.rs:272-273 |
| USER-4 | pass | Test and comment changes only; dash builtin, no new tool. |
| USER-21 | pass | No machine-local tool, host, project or account named. |
