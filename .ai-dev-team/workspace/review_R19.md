# Review R19 (commit f53dfe7)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-fs/src/file_index.rs: read
- crates/vr-remote/src/git.rs: read
- crates/vr-remote/src/search.rs: read
- crates/vr-remote/src/session.rs: read (plus cancel_stream, Res handling, recv deadline)
- crates/vr-remote/tests/git.rs: skipped, not opened (developer's notes carry the run; the mapping code was checked against vr-git exec.rs / cmd.rs and vr-server search.rs/git.rs)
- crates/vr-remote/tests/search.rs: skipped, not opened (same reason)

## Findings

[minor] crates/vr-remote/src/search.rs:run_file_list — several roots are not sorted per root
Scenario: the local walker does `files[start..].sort()` per root; vr-server emits walker order (no sort in vr-server/src/search.rs). Single root is sorted by `from_paths`, but with 2+ roots `from_listing` keeps listing order, so go-to-file with an empty query shows files in directory-walk order and ties rank differently from a local window.
Fix: sort each bucket before joining with the root name.

[minor] crates/vr-remote/src/git.rs:run — helper stderr is not sanitized
Scenario: a hostile or odd remote git prints control or escape bytes; they reach `GitError::Failed.stderr`, which is displayed. Local runner does the same, but the remote is untrusted (BASE-9 says server strings are sanitized).
Fix: pass the stderr string through `error::server_text`.

[minor] crates/vr-remote/src/search.rs:pump_search — `Done` counts after a cancel or cap
Scenario: once cancelled, the session replaces `SearchDone` with `Fail(Cancelled)`, so `Done.files` is 0 and the helper's `errors` are lost after a cap stop or Esc. A dropped receiver is only noticed at the next batch, so the doc line "dropping the receiver cancels it" holds only while hits keep coming.
Fix: accept it and note it, or check `tx` with a poll in the flag watcher.

## Checked, no defect
- Event order: every path out of `run_search` sends `Done` once (empty pattern, too-long pattern, no root, open error, spawn failure). `file_list` ends with exactly one `Ready` or `Error`, or nothing when the receiver is gone.
- Roots: `RootLease` closes on every path after `Done`; pre-lease returns hold no root. `canonicalize` closes after open. A failed `CloseRoot` costs one of 64 slots (documented).
- Cancel: `Canceller` holds a `Weak`, ids are never reused, `cancel_stream` does nothing for a removed or already-cancelled slot, so there is no double cancel and no cancel after end. Racing recv: the answer after a cancel becomes `Cancelled`, which maps to `Superseded` / `ShutDown` / loop exit. The registration-then-recheck in `run` closes the shutdown race.
- Git mapping matches the local runner: NoGit, Timeout (the helper's answer or the client deadline + 5 s), TooLarge (data over the cap or `truncated`), Refused, Superseded, ShutDown. `check_args` runs before sending. Probe chunks by GIT_PROBE_MAX, skips relative, over-long or NUL paths, and reads errors as missing.
- Byte-to-char range uses char boundaries and the caller's folder; `clean_rel` and the root-id check are applied. Caps on hits, bytes, deadline and files hold. D74: `from_listing` mirrors the tail of `walk_roots` and is accepted (BASE-1 passes with D74).
- Uncertain: none that needs an opus re-check.

## Rule check R19
| Rule | Status | Note |
|---|---|---|
| AC-R11 | pass | search/file-list mapping, cancel flag, caller folder + rel and char range (client part; end to end waits on R10b) |
| AC-R12 | pass | git runs and probes go through vr-git's seam; NoGit maps to GitNotFound |
| SEC-R23 | pass | client caps, deadline, query only as a field, cancel under 1 s (20 ms poll) |
| BASE-1 | pass | the two out-of-list files are accepted by D74 |
| BASE-2 | pass | plan signatures kept |
| BASE-9 | pass (minor gap) | stderr not sanitized, see finding 2 |
| BASE-16 | pass | reuses SearchMsg, IndexMsg, GitExec, server_text |
| BASE-4, BASE-23 | pass | notes carry command outputs and the paths covered |

APPROVED

## Re-check after quick pass 1 (uncommitted diff on f53dfe7)
Files read: git.rs, search.rs, session.rs diffs (read); tests/git.rs and tests/search.rs diffs (skipped, not opened).
- Finding 1 (per-root sort): fixed (`bucket.sort()` before the roots join).
- Finding 2 (stderr): fixed (`sanitized_stderr`, line by line through `server_text`, breaks kept).
- Finding 3: fixed. `Done.files` is `max(server count, distinct paths delivered)`. `gone` breaks the loop at once. A quiet run probes the receiver every 250 ms.
- Empty `Batch` / repeated `Progress` probes are no-ops for every consumer: `crates/vr-ide/src/commands/search.rs:755` loops over an empty batch (no group, no total change), `app.rs:1845` ignores Progress, `file_index.rs` consumers `continue` on it, and vr-server ignores it.
- Local end after Cancel: `CancelWatch` returns `Cancelled` 500 ms after `Cancel`. The stream's `Drop` calls `cancel_stream`, which does nothing for an already cancelled slot. Late frames are dropped because the slot is marked `cancelled`, and the slot is removed on the server's `Res`. This is the same bounded state as any earlier cancel and does not grow.
- `recv_within`: a tick shorter than the time left to the deadline gives `Ok(None)` without finishing the stream. Otherwise the deadline path is unchanged, so Timeout and its cancel still happen. `recv` keeps its old behaviour.
- Git: `is_shut` and the `Limits.cancel` flag are polled every 20 ms. Mapping to ShutDown / Superseded is unchanged. Nothing new opened.
No new findings.

APPROVED
