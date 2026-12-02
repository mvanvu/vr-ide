# Review FR-10 (code + security)

Diff: `git -C /home/rainy/DEV/vr-ide/.claude/worktrees/fr10 show HEAD` (70a4b84).
Tools available to the reviewer: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-remote/src/search.rs — read
- crates/vr-remote/src/pty.rs — read
- crates/vr-remote/src/git.rs — read
- crates/vr-remote/tests/reconnect.rs — read
- Followed: remote.rs `session` / `live_session` / `call` / `open`, session.rs `open` / `call` / `end`, supervisor.rs close paths, Cargo.toml features (vr-remote, vr-ide)

## Verification
- Every remaining root-id user in the crate was grepped. `open_root` / `close_root` (search.rs) now take `&Session`, so the compiler stops any caller from going back to the per-call live facade. The callers are search `RootLease`, pty start-folder lease and git `canonicalize`, and each uses one snapshot. fs.rs uses `fs::Live` (R21). supervisor.rs:448 reopens roots on the new session itself. No root id is left on `Remote::call` / `Remote::open`.
- Hangs on a dead snapshot: none. LinkState `Stalled` comes from `SessionState::Stalled | Dropped`, which `Session::end` set. `end` closes the outbox and fails every slot. `Session::open` checks `state != Connected` under the lock and returns `Disconnected` at once, so `call`, `open_stream` and the `CloseRoot`s in Drop never wait for `CALL_DEADLINE` on an old session. Drop runs on the search / file-list worker thread after `Done`, as before.
- pty.rs: `lease` borrows `session`, which is declared first, so the drop order is sound. Early `?` returns close the root on the same session that opened it.
- git.rs: only the resolved path is cached, never the id. A dead snapshot gives `None`, which is the same as before.
- Testkit seam: `LEASE_HOOKS` and `add_lease_hook` are `#[cfg(feature = "testkit")]`. In release, `seam` is an empty fn. testkit is not a default feature, and vr-ide turns it on only under `[dev-dependencies]`. `LeaseStep` stays a `#[doc(hidden)]` pub enum with no effect in release.
- Tests: the 2 new tests in reconnect.rs reproduce the exact id-reuse layout (old: s=2, w2=3; new: w2=2). They assert the behaviour (no hits under s, Error + Done{0}, and w2 still usable after the old file list closes), not the implementation. The red run cited in the notes (`:754` hits under s, `:727` unknown root) matches the finding. Targeted run here: `cargo test -p vr-remote --test reconnect` gave 19 passed, 0 failed (3.43s).

## Findings
[minor] crates/vr-remote/src/pty.rs:271 and crates/vr-remote/src/git.rs:243 — the pty and git lease changes have no reconnect test.
Scenario: a later edit sends the start folder's CloseRoot or canonicalize's CloseRoot on `Remote` again. No test would catch it. This is minor because the `&Session` signature of `open_root` / `close_root` already makes the compiler reject that edit, and both changes are one-line snapshot reuses.
Fix (optional): add a pty test that starts in a folder across a held reconnect and asserts that a folder of the new helper stays open. Alternatively, record in the notes that the signature is the guard.

No security findings: SEC-R16 holds for every root-id path in the crate.

## Rule check FR-10
| Rule | Status | Evidence |
|---|---|---|
| SEC-R16 | pass | search.rs RootLease.session is used for OpenRoot, the stream and CloseRoot. pty.rs and git.rs use one snapshot each. supervisor/fs use Live. Both tests green here, and red before according to the notes |
| BASE-1 | pass | pty/git edits are forced by the signature change and close the same race |
| BASE-3 | pass | red reasons in the notes match the finding (hits under s; unknown root on w2) |
| BASE-9 | pass | claims in the notes are limited to what the tests show |
| BASE-10 | pass | related test files plus the whole crate via run-heavy, logs in qa-artifacts/FR-10 |
| BASE-16 | pass | reuses the `Remote::session()` snapshot (fs::Live idea) and the R21 Hold/Opener harness. The seam is modelled on set_locate_hook |
| BASE-25 | pass | guard exit 0 (qa-artifacts/FR-10/guard.log) |
| BASE-50 | pass | reviewer was read-only. One allowed targeted test run |
| BASE-15 | pass | nothing stopped |

APPROVED
