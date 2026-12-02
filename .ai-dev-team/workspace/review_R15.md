# Review R15 — Server fs, write side + R5 rider (code + security)

Scope: worktree `.claude/worktrees/r15`, commit 0e584d9 on r15-task (`git show HEAD`). Notes: `04_dev_R15.md`.
Tools available: Read, Bash (read-only use), Write (this report only), Skill, SendMessage, SubagentHandback.

## Files read
- `crates/vr-server/src/fs_write.rs` — read
- `crates/vr-server/tests/fs_write.rs` — read
- `crates/vr-server/src/dispatch.rs` (rider) — read
- `crates/vr-server/src/conn.rs` (rider test + comment) — read
- Followed: `conn.rs` `on_msg` Cancel (793-800), `on_input` (814-882), Write reservation in `on_req` (966-998), `cancel_streams`; `resolve::walk` / `Walked.names`; `fs_read::Root::resolve`; `vr-proto` `Stamp`; `main.rs` umask 077.

## Findings

[major] crates/vr-server/src/conn.rs:793-800 + crates/vr-server/src/fs_write.rs:255-260 — a Write cancelled by the client after End answers `Cancelled` but the file is still replaced
Scenario: client sends Data…End, then `Cancel` (user presses Esc on a save stuck behind the 10 s dir lock, or closes the tab). `on_msg` answers `Res(Err(Cancelled))` immediately (`out.finish`), while the handler, past End, ignores the flag, takes the lock and renames. The client is told the save did not happen; the file on disk now holds that content. Its buffer stays dirty with the old token, so the next save is a spurious `Conflict` (and "Reload" there loads the bytes the user cancelled). The wire contract (plan §wire row 6) says `Cancelled` = not done; the deviation "Cancel after End completes" makes the answer false. Untested: only `cut()` is tested, no client `Cancel` before or after End.
Fix (preferred): for a Write stream whose End arrived, `on_msg` Cancel sets the flag but does not answer; `cancel_streams` on a drop leaves such streams un-flagged (keeps "cut after End completes"); the handler checks `is_cancelled()` after `DirLock::take` and just before the rename → `Cancelled` (temp removed), otherwise answers `Written`. The client then gets the true outcome. Alternative: keep the code and amend the wire contract so `Cancelled` on a Write after End means "outcome unknown, re-check the token", owned by R17 — a leader decision. Add tests for Cancel before End (temp gone, file untouched) and after End (answer matches the disk).

[major] crates/vr-server/src/fs_write.rs:532,536,559,458 — files and folders made on the host get 0600 / 0700, not the user's modes
Scenario: helper runs with umask 077 (main.rs:30, R5 hardening for its own files). `Create` uses 0o666 / 0o777, `make_parents` 0o777, so a file made from the explorer is 0600 and a folder 0700, where the same op locally (or in the user's shell, umask 022) gives 0644 / 0755. E.g. `public/index.html` created in a web root → the web server gets 403; a group-shared repo dir becomes private. Plan says Create works "as the local op does". `new_mode: None` → 0600 (deviation) has the same root cause.
Fix: in `main`, read the inherited umask before setting 077 (`umask(0o077)` returns the old value), keep it in `Ctx`/`ServeOptions`, and after `mkdirat`/`openat` `fchmod` to `0o777 & !user_umask` / `0o666 & !user_umask`; use the latter for `new_mode: None`. If the leader prefers private modes, record it as a decision (visible behaviour).

[major] crates/vr-server/src/fs_write.rs:315-353 (deviation "no temp sweep") — SEC-R14 verify line "no temp left after the next start" not met
Scenario: helper SIGKILLed (OOM, `kill -9` of the ssh session's processes) or host power loss after the temp was fsynced → `.<name>.vr-tmp.<hex>` (full unsaved content) stays forever beside the file; it shows in `git status`, in the explorer with hidden files on, and in search. The RAII guard covers cut and cancel, not a dead process.
Fix (no global scan needed): hold `flock(LOCK_EX)` on the temp fd for its life; on each Write, under the dir lock, remove siblings matching `.<name>.vr-tmp.*` that can be locked with `LOCK_NB` (a live save's temp cannot). Or route to R30 as an explicit decision amending the SEC-R14 verify line.

[minor] crates/vr-server/src/fs_write.rs:641-702 — `Copy` crosses into other mounted file systems and holds 2 fds per level
Scenario: a tree with a bind mount of an ancestor inside → copied 256 levels deep (size ×256) until cancelled; 256 levels × 2 fds per Copy, with several concurrent Copies/Deletes, can hit EMFILE for the whole helper (PTYs, saves). `Delete` already refuses other devices.
Fix: same `dev` check as `remove_entry` (refuse or skip a directory on another device); optionally cap concurrent deep walks.

[minor] crates/vr-server/src/fs_write.rs:212-214 — save through a dangling in-root link answers `NotFound`
Scenario: `l -> new/a.txt` (inside the root, target missing), Save on `l` → `NotFound`; a local editor creates the target. Fix: when the walk ends in NotFound for the last component only, place the save at the link's resolved parent + last name with `Expect::Absent` semantics, or document the limit for R17.

Accepted by design (not findings): an external writer that does not take the dir `flock` can still change the file between the re-check and `renameat` — inherent to rename CAS, listed as plan risk #2; helper-vs-helper is serialized by the lock and Rename/Delete/Create cannot clobber a save (NOREPLACE / O_EXCL).

## Deviations judged
- Dir lock instead of "flock on the target" (SEC-R14 wording): accepted — the plan (P-10, newer) says dir fd, and the target inode changes on every save, so a file lock would not serialize an old and a new helper. Each save opens its own dir fd, so two saves in one process conflict too.
- Cancel after End completes: not accepted as is — see the first finding.
- `BadRequest` for torn transfer / into-itself: accepted (frozen `RpcError`); R17 must map by text, note it in R17's brief.
- `new_mode: None` → 0600: tied to the second finding.
- No temp sweep: not accepted silently — third finding (fix or decision).

Verified good: temp `O_CREAT|O_EXCL|O_NOFOLLOW` 0600 in the target dir, name ≤ 255; size + sha256 before anything; input (and budget) dropped before fsync/lock; fsync → 10 s `LOCK_NB` retry → `Busy`; identical-bytes before expect; stamp then hash; `fchown` before `fchmod` (so fchown cannot re-clear bits after), `& 0o7777 & !0o6000`; `RENAME_NOREPLACE` for Absent, EBUSY/EXDEV → `Io`, no in-place write; dir fsync; `placed` set before the dir fsync (a fsync error leaves the file, resend dedups). `then(|| …)` fix of the `save_id` deadlock is correct. Delete: `O_NOFOLLOW|O_DIRECTORY`, swapped link unlinked not followed, dev check, depth cap, root → `BadPath`. Rider: `Input { rx, _reservation }` releases the budget only when the receiver drops; late Data after an early answer is counted against `left` and discarded, not queued.

## Rule check R15
| Rule | Result | Evidence |
|---|---|---|
| AC-R6 | pass | create/rename/copy/delete server side: tests 720-897; NOREPLACE/O_EXCL in code; Create modes see finding 2 |
| AC-R7 | pass | temp+rename (new inode test 265), mode kept & setid dropped (395, fs_write.rs:456), cap before data (conn.rs:974), FIFO fast (586) |
| AC-R8 | pass | `commit` 429-447; tests 296, 522 |
| AC-R14 | pass | identical-bytes rule fs_write.rs:422-427; test 339 (same conn + new helper, inode unchanged) |
| SEC-R12 (write) | pass | `place`/`save_target` resolve beneath root; test 631 covers Write/Create/Rename/Copy/Delete through `k`/`d`; delete never follows (770-775) |
| SEC-R14 | fail | CAS core passes (lock, re-check, temp, fsync, mode, EBUSY/EXDEV); verify line "no temp left after the next start" not met (finding 3); client Cancel after End answers falsely (finding 1) |
| SEC-R15 | pass | identical-bytes before expect; duplicate running id → `Busy` (State::begin, test 560) |
| Rider (budget ↔ Receiver) | pass | dispatch.rs `Input`; conn test `conn_input_kept_after_the_answer_still_holds_its_budget` red→green in notes |
| BASE-1 | pass | commit touches only the 4 listed files |
| BASE-2 | fail | `Cancelled` answered for a Write that then lands (finding 1) |
| BASE-3 | pass | rider red recorded; M1–M10 mutations log in notes |
| BASE-9 | pass | every rel through `check_rel` + beneath-root resolve; errors carry no paths |
| BASE-16 | pass | reuses resolve/token/rpc_io/random_id; fd-based ops justified vs path-based safe_replace |
| BASE-25 / BASE-38 | pass | guard as written, exit 0 (notes); rustfmt on 4 files |
| BASE-46 | pass | final test + guard logs after last change (15:37) |

CHANGES_REQUESTED

## Re-review — fix round 1

Scope: `git diff 0e584d9 2db10a1` (conn.rs, fs_write.rs, tests/fs_write.rs) + uncommitted part 2 over 8a9c9a5 (`git diff HEAD`: pty.rs, fs_write.rs, tests/fs_write.rs, dispatch.rs doc). `git diff f2e48da HEAD -- crates/` touches only the R15 files, so the master merge reverted nothing.

### Files read
- `crates/vr-server/src/conn.rs` (round-1 hunks) — read
- `crates/vr-server/src/fs_write.rs` (round-1 + part 2) — read
- `crates/vr-server/tests/fs_write.rs` (7 new tests; cancel and sweep tests line by line) — read
- `crates/vr-server/src/pty.rs` (getter + `run` signature) — read; followed `run`'s uses of `input` (598-642)
- `crates/vr-server/src/dispatch.rs` (doc only) — read

### Earlier findings
1. Cancel after End — **fixed**. `Entry::write_ended()`: a client Cancel past End sets the flag but sends no answer; `cancel_streams(false)` (drop) skips Writes past End; Shutdown still flags them all. `commit` checks the flag after lock, checks and fchmod, just before the rename → `Cancelled`, `Temp` drop unlinks (placed false), file untouched; after the rename the answer is `Written`. Races checked: Cancel before End → conn answers, End later sets `ended` but is not forwarded, handler times out → Cancelled (consistent); Cancel after the handler answered → no second answer; "input queue full" → Busy, End not delivered → nothing written. Test `client_cancel_after_end_answers_what_is_on_disk` asserts no early answer, `Cancelled`, original bytes, no temp.
2. Modes — **fixed**. Files `0o666 & !umask`, folders `0o777 & !umask` via fchmod on the fd (folders reopened `O_NOFOLLOW|O_DIRECTORY`); umask = `pty::child_umask()` (main's saved value), fallback the process umask; `new_mode: None` uses it too; explicit `new_mode & 0o777` unchanged.
3. Temp sweep — **fixed, and it cannot take a live temp**: every temp is created and `flock`ed while the save holds the dir lock, and the sweep runs only under that same lock, so no temp is ever visible to a sweep without its lock. The sweep takes `LOCK_NB` on its own open (separate OFD, so a held lock always refuses), only names exactly `.<prefix>.vr-tmp.<16 lowercase hex>`, only regular files (opened `O_NOFOLLOW|O_NONBLOCK`), and re-checks dev/ino by name before `unlinkat`. The temp fd is `CLOEXEC`, so no PTY child keeps a dead helper's lock past exec.
4. Copy across mounts — **fixed**. `same_mount` (statx mount id, else st_dev) is used by Copy (top entry included) and Delete.
5. Dangling in-root link — **fixed**. Relative link text only, folder walked `Policy::Beneath` (`..` cannot leave the root), last name `.`/`..`/empty refused. A chain ending in another link gets `NotRegular` from `check_replaceable` (never followed).

Merge fix: `pty::run(.., Option<Input>, ..)` — PTY streams have no reservation (`None`), the channel is still `sync_channel(INBOX_FRAMES)`, and dropping `input` still drops the receiver (conn sees Disconnected), so PTY input budget semantics are unchanged. Nothing else changed.

No new findings.

## Rule check R15 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-R6 | pass | user-umask modes for Create (test `new_entries_get_the_users_umask_modes`); Copy/Delete stay on one mount |
| AC-R7 | pass | `new_mode` None → `0o666 & !umask`; dangling-link save creates its target (test) |
| AC-R8 | pass | conflict path unchanged; Cancel answer matches the disk |
| AC-R14 | pass | resend test green; cut after End completes even while waiting for the lock (test) |
| SEC-R12 (write) | pass | dangling target walked Beneath; `out -> ../outside/x` → OutsideRoot (test) |
| SEC-R14 | pass | stale temps swept under the dir lock, live ones locked (test + M11/M12); Cancel stops only before the rename (M13) |
| SEC-R15 | pass | identical-bytes and duplicate-id paths untouched |
| Rider + merge fix | pass | `Input` wrapper kept; PTY `run` takes `Option<Input>`, no reservation |
| BASE-1 | pass | round-1 files as the leader allowed (conn, fs_write, tests, pty getter/type, dispatch doc) |
| BASE-2 | pass | `Cancelled` now only when nothing changed |
| BASE-3 | pass | 6 red runs before code, intermediate red for the conn half, M11–M16 caught |
| BASE-25 / BASE-46 | pass | guard2.log exit 0 and crate-test2.log after the last change (notes) |

APPROVED
