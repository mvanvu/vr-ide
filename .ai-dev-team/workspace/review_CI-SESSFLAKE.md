# Review CI-SESSFLAKE (40b21e2a, diff d41bef80..40b21e2a)

## Findings

[minor] crates/vr-remote/src/session.rs:527 — no deterministic regression test for the ordering
Scenario: the only guard is `anything_but_a_welcome_to_hello_is_a_protocol_error` (tests/session.rs:441), which failed about 8% of runs under 16 parallel loops and never when the machine is idle. If someone later moves `slots.remove` back in front of the `answer_fits` check, CI goes red only now and then, not on every run.
Fix (optional, needs a test seam): a lib-level test that builds a `Shared` with one `Op::Hello` slot, calls `dispatch(ServerMsg::Res { stream: 1, res: Ok(Response::Ok) }, 0)`, and checks that it returns `Err(WrongResponse { stream: 1 })` while the slot is still in `st.slots` (its `rx.try_recv()` is `Empty`, not `Disconnected`). There is no such seam in session.rs today (it has no in-module tests, and `Shared` is built only inside `connect`), so this is filed as `minor`. The developer's 1600-run concurrent loop is acceptable proof for this fix.

## Concurrency check (by reading)
- Root cause: before the fix, `Res` removed the slot and then returned `Err(WrongResponse)`. That dropped `slot.tx` while the state was still `Connected`. The connecting thread's `recv` then got `Disconnected`, `ended_error` read `Connected`, and the error came out as `Ssh { code: None }`. After the fix, the violation returns before the remove, so the sender stays alive. `demux` then calls `end(Violated)`, which sets `st.state` under the lock before it takes the slots and sends `Fail(Disconnected)`. So `ended_error` always reads `Violated`, and the error is `Protocol`. The fix is in the product code; the test and its oracle are unchanged.
- No new deadlock: the `get` and the `remove` run under the same `st` guard, and no lock is added or reordered.
- No lost wake-up: on the violation path `dispatch` no longer calls `input_cv.notify_all`, but `end()` notifies both `ended` and `input_cv`.
- Other replies still reach their own slot: matching is by the `stream` key, the same as before. A cancelled slot still skips the fit check and gets `Cancelled` or `Overflow`. `Err` results are still not fit-checked. A fitting `Ok` is still delivered as `Done` with `answered` set. The second `ok_or(UnknownStream)` cannot fail now but does no harm.
- `Disconnected` is still reported when no bad message arrived: on EOF with the decoder idle, or on a read error, `end(Dropped)` runs, and `ended_error` maps that to `Ssh` as before. The other bad-message cases in the test (an event on stream 1, a `Res` on unknown stream 2, a broken frame) never drop slot 1's sender inside `dispatch`, so they were not affected by this race.

## Files read
- crates/vr-remote/src/session.rs (diff; `answer_fits` 184-200, `end`/`dispatch` 390-660, `connect` hello path 750-840, `Stream::recv_inner` 1000-1080, `ended_error` 1355, `reader_main`/`demux` 1420-1475)
- crates/vr-remote/tests/session.rs 425-445
- $TEAM_WS/04_dev_CI-SESSFLAKE.md, $TEAM_WS/02_tasks-noai.md (row CI-SESSFLAKE)

## Rule check CI-SESSFLAKE
| Rule | Result | Evidence |
|---|---|---|
| BASE-29 | pass | Root cause fixed in `Shared::dispatch` (the violation is judged before the slot is removed). The test, its oracle and the fixture are unchanged; the diff touches only src/session.rs. |
| BASE-24 | pass | The developer's tree is clean. The commit 40b21e2a has author `mvanvu <mvanvu@gmail.com>` and no AI attribution in the message. |
| COST-26 | pass | Only related sets ran (`-p vr-remote --test session --lib`, clippy and rustfmt on the crate, plus the targeted loop). No workspace suite. |
| Concurrency correctness | pass | No new lock or lock order; `end()` covers the wake-ups; slot matching is unchanged; the `Dropped` path still maps to `Ssh`. |

APPROVED
