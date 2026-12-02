# Review R21: reconnect supervisor and fence (code + security)

Tools available: Read, Bash (read-only git/grep/sed), Write (this report), Skill, SendMessage, SubagentHandback.
Scope: `git -C /home/rainy/DEV/vr-ide/.claude/worktrees/r21 show HEAD` (3c2cab1). No suites run (brief item 8).

## Files read
- `crates/vr-remote/src/supervisor.rs`: read
- `crates/vr-remote/src/remote.rs` (diff + `session`/`replace_session`/`watch`/`set_state`): read
- `crates/vr-remote/src/pty.rs` (diff): read
- `crates/vr-remote/src/fs.rs` (diff + `open_root`, `roots`, `resend_lost_saves`, `send_write`, `hash`, `delete`): read
- `crates/vr-remote/src/ssh/install.rs` (diff): read
- `crates/vr-remote/tests/reconnect.rs`: harness and fence/backoff/PTY tests read; fake-ssh helper body skimmed
- Callees I followed: `watch::rearm`, `vr-server/src/fs_read.rs` `open_root`/`add` (root ids come from a counter), `search::open_root` (it uses ids from the same counter)

## Findings

[high / major] crates/vr-remote/src/supervisor.rs:482-483 with fs.rs:268, 761→824, 1217→1232: CWE-367, a root id read before the reconnect is sent to the new helper after it
Data path: `Shared::locate(p)` returns the old helper's root id → (the reconnect finishes here: `adopt_root_ids` + `replace_session`, state `Connected`) → `remote.open/call` gets the new session from `session()` and sends `Write`/`Create`/`Rename`/`Copy`/`Delete { root: <old id> }`.
Exploit/scenario: helper root ids come from a per-process counter (`fs_read.rs` `add`: `roots.next`). Searches and PTY start folders (`search::open_root`) also take ids from it. So on the first helper the window's folders can be A=2, B=3, while the fence re-opens them in `roots()` order on the new helper and gets A=1, B=2. Say the user saves, or an autosave runs, at the moment the fence passes. `send_write` gets id 2 from `locate`, then spends milliseconds on `sha256` of a large buffer. By the time it calls `remote.open`, the new session is installed, and the `Write` for A/rel goes to B/rel. An `Absent` save (new file) creates the file in the wrong folder. A delete, rename or copy acts on B's files with the same relative names: data loss when two folders have the same layout, for example two clones of one repo. No fence check covers this. The same-folder guarantee of SEC-R16 is broken for requests in flight during the switch.
Fix: tie each root id to the session that issued it. Options: (a) `locate` also returns the generation the ids belong to, set by `adopt_root_ids` under the same lock as `replace_session`, and fs requests go through a `remote.call_on(generation, ..)` / `open_on(..)` that returns `Disconnected` when the generation changed; or (b) in every fs method, take the `Session` snapshot (`remote.session()?`) *before* `locate` and send on that snapshot. A snapshot taken before `replace_session` is the dead old session, so the request fails with `Disconnected`. A snapshot taken after it sees the adopted ids, because `adopt_root_ids` runs first. Add a test: two roots with an id remap (open and close a search root first), a save or delete started with the old id, the reconnect completed in between. The write or delete must not reach the other root.

[minor] crates/vr-remote/tests/reconnect.rs: no test drives a UI call during the reconnect
Scenario: the brief and SEC-R16 ask for "races with UI calls during reconnect". The tests show only that held saves and watches wait for the fence. No test makes a `save_doc`, `spawn_pty` or explorer call during `Reconnecting` or during the fence and checks that it returns `Disconnected` and sends no bytes to the new helper. The finding above went undetected for this reason.
Fix: a connector that blocks inside the fence (for example, it holds the `OpenRoot` answer). While it blocks, the test calls save, spawn_pty and list, asserts `Disconnected` for each, and asserts that `sent_after_hello` counts only the fence frame.

[minor] crates/vr-remote/src/fs.rs (`changed_docs`): one `Hash` round trip per open file, one after another, each with a `MAX_FILE` deadline
Scenario: with 40 open tabs, the lost-save resend and `Reconnected` wait for 40 serial hashes. The protocol has no batch hash, so the cost is acceptable. Noted for R23/R30 timing.
Fix: none required now. A later option is to send the hashes on parallel streams or add a batch `Hash`.

Checked and found sound: the host fence compares the new `Welcome.install_id` and `uid` with the stored first `Remote::info()`, which is immutable. It runs before any request beyond Hello (M6 red; 0 bytes after hello in the tests). The root fence compares each folder's real path, `dev` and `ino` against the stored first `RootInfo`, which `adopt_root_ids` never overwrites. Any `Rpc` answer or other answer means `DifferentFolder`, and the result is final with held saves kept (asserted). The new session is not reachable until both fences pass, and `session()` returns `Disconnected` outside `Connected`. A drop or close during `adopt` is handled; Closed is final and the session is closed. The order is rearm, then token re-check, then lost-save resend (same id and bytes), then `FilesChanged`, then `Reconnected`. Backoff follows the table with 10 tries on the injected clock. One reinstall per cycle: `installed` is set only after an upload succeeds. LoginNeeded is set once per cycle. `retry()` is accepted only from `GaveUp`/`Connect`. `PtysLost`: tickets carry their generation, the count is taken only on a live-generation `Stalled`/`Failed` report, it is not emitted on the user's close, and `replace_session` resets the count. `connect_with` behaves exactly as before: install, then one reinstall. Argv, `BatchMode` and the `Runner` are unchanged. Reusing `HashMismatch` only feeds `judge` → Retry, so its wording reaches logs only (fine). The uploads into the other HOME (2) are within SEC-R17's one reinstall, and no workspace write happens there. Mutations M1 to M6 cover the fence, the reinstall gate and PtysLost.

## Rule check R21
| Rule | Status | Evidence |
|---|---|---|
| AC-R13 | pass | `cycle` supervisor.rs:392-437 (BACKOFF, LoginNeeded once per cycle, GaveUp, `retry`); tests `reconnect_backoff_…`, `…login…` |
| AC-R14 | pass | `adopt` :496-510 (rearm, `changed_docs`, resend); test `reconnect_reopens_roots_…` |
| AC-R18 | pass | `check_host`/`check_root` :221-235, fail path closes the session and keeps held saves; 3 refusal tests |
| SEC-R15 | pass | resend after the fence and the token re-check, same `save_id`/bytes (`resend_lost_saves`) |
| SEC-R16 | fail | the fence itself is correct, but requests with a root id taken before the switch reach the new helper and can land in another root (finding 1) |
| SEC-R17 | pass | 10 tries on the fake clock, `!installed` gate, no start except on a live `Stalled`, `retry` only after a failure |
| SEC-R25 | pass | `start_helper` reuses the same `Runner` and launch argv; fake-ssh tests run `assert_argv_rules` |
| BASE-1 | pass | hooks in remote/pty/fs/install are each justified in the notes |
| BASE-2 | pass | `LinkState`/`RemoteEvent` unchanged; `connect_with` is identical (traced) |
| BASE-3 | pass | red E0432 and M1-M6 in the notes |
| BASE-9 | fail | see SEC-R16 |
| BASE-16 | pass | Reuse table; capabilities lines added at capabilities.md:227 |
| BASE-25 | pass | guard run as written, exit 0 (notes) |

CHANGES_REQUESTED

## Re-check (fix round 1)

Reviewer: a new reviewer took over the original reviewer's findings. Tools available: Read, Bash (read-only git/grep/sed, plus one targeted test run), Write, Skill, SendMessage, SubagentHandback.
Scope: `git -C /home/rainy/DEV/vr-ide/.claude/worktrees/r21 show HEAD` (18afb12). Targeted run: `cargo test -p vr-remote --test reconnect` → 17 passed (log `qa-artifacts/R21/review/reconnect.log`).

### Files read
- `crates/vr-remote/src/fs.rs` (diff + `adopt_root_ids`, `changed_docs`, `read`, `roots`): read
- `crates/vr-remote/src/fs_cache.rs`, `watch.rs` (diff + `ensure_stream`), `remote.rs` (diff + `live_session`/`session`/`replace_session`/`set_state`), `pty.rs`, `supervisor.rs` (diff + `adopt`, `run`/`cycle` head): read
- `crates/vr-remote/tests/reconnect.rs` (diff): read
- Callers and callees I followed: `search.rs` `RootLease`/`open_root`/`close_root`, `git.rs` GitProbe (it sends absolute paths and no root ids), `session.rs` `call`/Stalled end, `vr-server` `MAX_STREAMS` (64), Cargo features (`resolver = "3"`; `testkit` is turned on only in dev-dependencies)

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| [high/major] CWE-367: root id read before the reconnect, sent to the new helper | fixed | `Shared::live()` takes `(Session, generation)` before `locate(&Live, ..)` reads the ids. The supervisor runs `adopt_root_ids` before `replace_session` (supervisor.rs:485-486), and both are ordered by the link and roots mutexes. So a snapshot taken during Reconnecting is `Err`, an old snapshot is the dead session that answers `Disconnected`, and a new snapshot sees the adopted ids. Every root-id sender in fs/watch/fs_cache now goes out on its `Live`. The `open_root` late answer is checked under the roots lock (`still_live`). Red→green: the test failed at reconnect.rs:589 (b/f.txt deleted) before the fix; M7/M8/M9 are in the notes; the test is green now |
| [minor] no test of a UI call during the fence | fixed | `reconnect_refuses_ui_calls_during_the_fence_and_sends_none_of_them_later` holds the fence's OpenRoot read on the new helper. It tests save, spawn_pty, delete, create, rename and children: each is refused, nothing is sent later, lost_saves is 0, and the same save lands afterwards |
| [minor] serial changed_docs | fixed | `HASHES_IN_FLIGHT = 8` scoped workers take work from an atomic index. `known.len() == 0` spawns nothing. The result is sorted as before. A failed spawn leaves its work to the others. The threads end inside the scope. 8 hashes on top of the other open streams stay well under the helper's `MAX_STREAMS` 64. Every hash keeps its `MAX_FILE` deadline |

### New-defect checks (no finding)
- Lock order: `open_root` holds roots and then takes link (`still_live`). Nothing takes link and then roots: `replace_session`/`set_state` release link before `watch`/`emit`, and `live_session`/`pty_ticket` never touch roots. There is no inversion and no deadlock.
- Hangs: every request on a stale `Live` either fails at once (a Stalled/Dropped session is ended with `sh.end`, session.rs:1388, and `close` kills the transport) or is bounded by its deadline (`call`, `read`/`write_stream` `set_deadline`, `LIST_DEADLINE`). Nothing waits without a bound.
- `set_locate_hook`/`seam`/`locate_hook` are all `#[cfg(feature = "testkit")]`. The release `seam` is an empty fn. vr-ide enables `testkit` only in `[dev-dependencies]`, and resolver 3 keeps dev features out of release builds.
- fs_cache: `Key.generation` keeps listings of two helpers apart. `forget_root(id)` drops matching ids of every generation, which can only cost a cache miss. `Remote::browse` sends no root id.
- watch: `add`/`remove`/`rearm` use one `Live`. `rearm` runs after `replace_session` (supervisor.rs:486-500), so its `Live` is the new session.

### New findings
[minor / low] crates/vr-remote/src/search.rs:445, 174, 334, 470 — CWE-367: the same id race remains in the search and file-list root lease (the developer marked it out of scope, but the stated reason does not hold)
Data path: `RootLease::open` → `open_root(remote, ..)` on the session live at that moment → `remote.open(Search/FileList { roots: lease.ids() })` and `Drop` → `close_root(&self.remote, id)`. All of these go through the `Remote` facade, which uses whatever session is live at each call.
Scenario: the lease outlives its stream. `Drop` runs after the pump returns, so "a search does not outlive its session" does not cover it. Suppose the search thread is descheduled for a whole reconnect, either between `open_root` and `remote.open`, or between the end of the stream and `drop(lease)`. Its old ids then reach the new helper. Example: on the old helper W1=1, search root S=2, W2=3 (opened while the search ran). On the new helper W1=1, W2=2. The lease's `CloseRoot{2}` closes W2 on the new helper, so every save or list in W2 fails with a root error until the next reconnect. A `Search{2}` would list W2's hits under S's folder name. Nothing is written to the wrong folder: ids are never reused, so later requests fail instead of going elsewhere. The window needs the thread to stall across a full ssh relaunch, because a Stalled session ends its streams at once. That is why this is minor/low and not blocking.
Fix: `RootLease` keeps one `remote.live_session()` snapshot, taken before the first `OpenRoot`. It sends every `OpenRoot`, the `Search`/`FileList` and the `CloseRoot`s in `Drop` on that `Session`, and fails the run with `Disconnected` when there is no snapshot. Add a test like `reconnect_never_sends_a_root_id…` with the lease held across a reconnect. This can go in this task or a follow-up row; the leader decides.

[minor] crates/vr-remote/tests/reconnect.rs:181-184 — the `uid_shift` doc comment now sits above `hold`
Scenario: the new field went in between the comment and its field, so `hold` carries two comments and `uid_shift` has none.
Fix: move `/// The uid …` down to `uid_shift`.

## Rule check R21
| Rule | Status | Evidence |
|---|---|---|
| SEC-R15 | pass | lost-save resend goes through `send_write` on the post-fence `Live` with the same `save_id`/bytes (supervisor.rs:502); `reconnect_reopens_…` green; a save refused during the fence is not counted as lost (`lost_saves() == 0` asserted) |
| SEC-R16 | pass | fence unchanged. Workspace fs, watch and listing requests are tied to the session that issued their ids (`fs::Live`, `Key.generation`, `still_live` in `open_root`). 3 new tests, M7–M9 red. The search lease gap above is a narrow remainder (minor/low) |
| AC-R14 | pass | order unchanged: rearm, then parallel `changed_docs` (sorted), then resend, then `FilesChanged`, then `Reconnected`; FilesChanged test green |
| BASE-3 | pass | red at reconnect.rs:589 before the fix (notes), M7/M8/M9 |
| BASE-9 | pass | see SEC-R16 (the developer wrote "no root id reaches a helper that did not issue it", which is too broad given search.rs) |
| BASE-1 | pass | fs_cache/watch/remote/pty changes are needed to carry `Live` or the snapshot session; the rename has a reason |
| BASE-25 | pass | guard.log exit 0 (notes) |

APPROVED
