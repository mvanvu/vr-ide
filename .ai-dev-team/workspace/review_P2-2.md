# Review P2-2 — orch board store (code + security)

Verdict: **CHANGES_REQUESTED** (1 blocker, 3 major, 4 minor)

Scope: branch team/p2-2, `git diff master...HEAD` (commit 6ce336b). Tests rerun in the worktree: `cargo test -p vr-ide --lib -- orch::store` 17/17 ok. Note: the root filesystem is at 100% (1.0 GB free); cargo printed "database or disk is full".

## Files read
- crates/vr-ide/src/orch/store.rs — read (whole file, tests included)
- .ai-dev-team/.gitignore — read
- Followed: orch/board_md.rs (render / render_table / read_mark / table_sha256 contracts), plan-p2 AC-O1/O2/O12, Board, Process supervision; threat model SEC-O6, SEC-O11.

## Findings

1. [blocker] store.rs:651-679 — the CAS check and the rename are two steps; a prose edit landing between them is destroyed (SEC-O11, AC-O2)
   Scenario: a prose leader (AC-O10 rows share the board) saves 02_tasks-<f>.md after `read_md()` at :652 hashed the old document and before `renameat` at :679 -> the rename replaces its file; the edit is lost with no notice. The notes call it a "known limit (microseconds)"; per the severity anchors a lost-write window is a blocker unless a stress test races a writer against the render many times and loses nothing — there is none (the hook test at :1429 fires before the check, not inside the window).
   Fix: replace the plain rename by `renameat_with(.., RenameFlags::EXCHANGE)`, then hash the displaced file (now at the temp name). If it equals `expected_md`, unlink it; if not, exchange back (or keep it as `02_tasks-<f>.prose-<secs>-<n>.md`, gitignored), re-import it and return `Diverged` with one notice. Nothing a rename-based writer saves is ever deleted, and an in-place writer that opens after the exchange writes into the new file, which the next hash check then re-imports. Add a test where a thread rewrites the markdown in a loop while the owner runs N updates, and assert that every prose write is either in the final markdown or in a kept copy.

2. [major] store.rs:620-631 with :514-517 and :671 — an unparseable prose markdown plus a row to reconcile makes `BoardStore::open` fail, and the notice is lost
   Scenario: vr-ide crashes with T5 `running`; a prose edit then breaks the table. On the next start, `sync_locked` swallows `Unparseable`, `reconcile_locked` -> `commit_locked` sees a hash mismatch -> `diverged_locked(&base)?` returns `Err(Unparseable)` -> reconcile only swallows `Diverged` -> `open` returns Err. The owner gets no board at all (instead of the board plus one notice, AC-O2), and the two queued notices go away with the dropped store.
   Fix: in `reconcile_locked`, treat `Err(Unparseable)` like `Diverged` (skip it, the next open reconciles), and queue the "unparseable" notice once per open (dedupe between `sync_locked` and `diverged_locked`). Add a test: an unparseable markdown plus a running row with a dead pid -> open is Ok, the markdown is unchanged, and there is exactly one notice.

3. [major] store.rs:1031-1048, :605 — pid liveness has no start-time check; a reused pid keeps a dead row `running` for good (AC-O12)
   Scenario: after a crash or reboot, the pid recorded for T3 now belongs to an unrelated process (pids wrap, and after a reboot they restart low) -> `pid_alive` returns true -> T3 stays `running`, is never paused or resumed, and keeps counting against the scheduler caps. `Err(PERM)` (:1039) also counts another user's process as live, although every supervised child runs as this user, so PERM always means a reused pid.
   Fix: store `{pid, start_time}` (field 22 of /proc/<pid>/stat, plus /proc/sys/kernel/random/boot_id) in `pids`. Alive = kill(0) Ok AND same boot id AND same start time AND not a zombie; treat PERM as dead. Test it with a fake start time.

4. [major] store.rs:335-338, :429-441 — reconcile runs on every owner `open`, not once at start, and status and pid cannot be set in one commit
   Scenario: the scheduler (or a P2-7 tool) does `update(status = running)` and then `set_pid(...)`: two commits. Any owner `open` of that feature in between (a tool call, the board tab, `open` per request) pauses the live row (`running` with no pid -> paused, :605) and drops its session, while the agent keeps working. The plan says "On start, reconcile".
   Fix: make reconcile an explicit `reconcile(alive)` that the runtime calls once per process start (or once per lock acquisition, with a flag kept on `OrchestratorLock`), not part of `open`. Also let `update` edit the pids in the same commit (for example `update_with(|board, pids| ..)`), so `running` and its pid land atomically. Add a test that opens a second owner store between the two writes.

5. [minor] store.rs:686, :878-891 — a crash between the markdown rename and the JSON write loses runtime-only changes
   Scenario: an update that changes only runtime fields or pids crashes after :679 -> the next open sees a hash mismatch, re-imports the markdown and keeps the old JSON runtime -> that change is gone. The module doc (:13-14) says "never a lost change".
   Fix: either write the JSON first with a `pending_md_sha256` field and confirm it after the rename (on open, a markdown that matches the pending hash is not a divergence), or correct the doc comment to "table changes are not lost".

6. [minor] store.rs:692-716 — writes have no size cap; a board over 8 MiB is written and then can never be opened again
   Scenario: tool-supplied text (P2-7 briefs and verdicts) grows the JSON or markdown past MAX_FILE -> the write succeeds -> every later open returns `TooLarge` (the file is not moved aside), and the owner is locked out of that board.
   Fix: refuse a commit whose JSON body or rendered document is larger than MAX_FILE, before any temp file is written (error `TooLarge`, state unchanged).

7. [minor] store.rs:146-163, :712-714 — `/orchestrator.lock` is created on lock acquisition, but its ignore line is written only when the first board JSON is written
   Scenario: vr-ide takes the lock in a repo that has no board yet -> `.ai-dev-team/orchestrator.lock` shows as untracked in git status.
   Fix: call `add_lines(team, ".gitignore", &["/orchestrator.lock"])` from `try_acquire` when the lock file is newly created (or document that the runtime does it).

8. [minor] store.rs:168-173 — `Access::Owner` is not bound to a repo
   Scenario: an `Arc<OrchestratorLock>` taken for repo A opens repo B's store as owner, while another instance holds B's lock -> two writers on B. No caller does this yet.
   Fix: keep the canonical repo path (or the dev/ino of `.ai-dev-team`) in `OrchestratorLock`, and have `open_with` refuse an owner lock for another repo.

Also: there is no directory fsync after `add_lines` renames (:1021), and a crash leaves `.02_tasks-*.md.vr-tmp-*` files that are neither ignored nor cleaned. Cosmetic, not filed.

## Decisions asked to confirm
1. pids map in the board JSON: OK as storage. See 3 (needs start time) and 4 (needs atomic status+pid).
2. Divergence hash over the whole document, kept in the JSON (`rendered_sha256`): accepted. It is computed on the full rendered output, header included, so the header's own bytes are covered consistently. It is a superset of the header's `table_sha256` (which ignores preamble and notes, as board_md's test :1020 shows), so it detects every edit AC-O2 asks for and more. Markdown wins either way, and the header that `render` writes (`table_sha256` / `rev`, read by `read_mark`) stays valid for prose readers. The store does not need to consult the header itself.
3. Import never rewrites the markdown: accepted (AC-O1; the first later change renders it).
4. `/orchestrator.lock` ignore line: accepted. See 7 for when it is written.
5. `.claude/worktrees/` via `info/exclude`, resolving commondir for linked worktrees: accepted (local to the clone, skipped when already covered).
6. Reconcile rules: the rules themselves are right (`in progress` with no pid stays, which matches AC-O10). The trigger and the liveness check are wrong: 3 and 4.

Hunt items checked and found OK: the workspace flock is held across read-modify-render-write in `modify`, `create`, `import_markdown` and the open-time sync, on a fresh OFD per call, so it excludes threads and processes alike; NOFOLLOW + CLOEXEC on every open (lock, team dir, workspace, board files, temp, aside, ignore files); fstat checks for a regular file; NONBLOCK reads, so a FIFO cannot hang; temp with O_EXCL in the same dir, file fsync, rename, dir fsync; a symlinked `.ai-dev-team` or `workspace` is refused; the corrupt file is set aside with RENAME_NOREPLACE and secs plus a per-process sequence (a collision fails closed and the retry succeeds); the 8 MiB read cap is enforced both by st_size and by take(); the read-only handle has no reachable write path (no create or mkdir, no ignore lines, no aside); `decode` validates pid keys and the hash format; the concurrency test uses two real threads with stale retries.

## Rule check P2-2
| Rule | Result | Evidence |
|---|---|---|
| BASE | pass | diff limited to store.rs and .gitignore; test output in notes, rerun 17/17 |
| COST | pass | heavy commands via run-heavy.sh per notes; nothing left running |
| AC-O1 | pass | import on open/command tests; markdown not rewritten on import |
| AC-O2 | fail | finding 1 (prose edit can be overwritten), finding 2 (open fails, notice lost) |
| AC-O12 | fail | findings 3 and 4 (reused pid stays running; live row paused by a mid-sequence open) |
| SEC-O6 | pass | rows stored as data, pid keys validated in decode/set_pid, render via board_md escape |
| SEC-O11 | fail | finding 1: "rendered markdown never overwrites prose edits" not guaranteed |

## Round 1

Verdict: **APPROVED** (0 blocker, 0 major, 1 minor). Scope: commit caa1ecc (store.rs only).

| # | Status | Check |
|---|---|---|
| 1 blocker | fixed | `commit_locked` now pre-checks, then swaps with `RENAME_EXCHANGE` and hashes the displaced file. On a mismatch, `swap_back` exchanges again, so the save becomes the markdown again. Whatever the swap-back displaces that is not the render is kept as a `.prose-` file, and `lost_swap` re-imports and returns `Diverged`. A missing markdown is created with `NOREPLACE`, and EEXIST counts as diverged. A rename-based save can no longer be destroyed. The hook test now fires inside the old window, and the stress test does 120 rename saves against a looping owner: each save must reach the board before the next one is made, so a save replaced unseen fails the test. Remaining gap: an in-place writer that opened the old inode before the exchange and writes after the displaced-file check. That window is much narrower; not filed. |
| 2 major | fixed | open no longer reconciles. `reconcile_with` skips `Unparseable` and `Diverged` and stays due; `notice()` dedupes. Tested. |
| 3 major | fixed | `ProcStamp {pid, start (field 22, index 19 after ')' is correct), boot_id}`. `alive` treats any kill(0) error, EPERM included, as dead and needs the same boot, the same start time and a non-zombie state. `set_pid` refuses a dead pid. The decode bound on `boot` is 64 bytes. |
| 4 major | fixed | explicit `reconcile()`, once per lock and board, marked done only when it completes. `update_with(board, pids)` writes status and pid in one commit and drops unknown IDs. Tested with a second owner store opened in between. |
| 5 minor | fixed | module doc corrected (a runtime-only change of a crashed commit can be lost). |
| 6 minor | fixed | `commit_locked` checks the document size and `encode` the JSON size before any temp file is written; `write_json` also goes through `encode`. |
| 7 minor | fixed | `try_acquire` adds `/orchestrator.lock` to the ignore file (best effort). |
| 8 minor | fixed | `team_id (dev, ino)` on the lock; `WrongRepo` for another repo. |

`.prose-*.md` kept copies are visible to git. Accepted as designed: they hold a user's save, show up as untracked next to the board, and come with a notice. No code globs `02_tasks*.md` (only board_md's fixed testdata list), so a kept copy is never read as a board.

New finding:
R1-1. [minor] store.rs `keep_copy` fallback combined with `sweep_temps_locked` (open, line 437): when the `NOREPLACE` rename to `.prose-` fails, the displaced save stays under its temp name `.02_tasks-<f>.md.vr-tmp-*`. The notice says it was kept under that name, but the next owner open deletes it as a stale temp file, so the save is lost. Not reachable in practice (the name uses secs plus a per-process sequence, and only the lock holder writes). Fix: on a collision, retry with the next sequence number instead of falling back to the temp name, or make the sweep skip files a notice named.

Tests: `cargo test -p vr-ide --lib -- orch::store` with CARGO_TARGET_DIR=<wt>/target-rev at caa1ecc -> 23 passed, 0 failed; target-rev deleted.

## Rule check P2-2 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| BASE | pass | store.rs only; fmt/clippy/test output in notes |
| COST | pass | heavy commands via run-heavy.sh; target-rev removed |
| AC-O1 | pass | unchanged |
| AC-O2 | pass | exchange-and-check swap, swap-back test, stress test, unparseable open test |
| AC-O12 | pass | ProcStamp liveness, explicit reconcile once per lock, atomic status+pid |
| SEC-O6 | pass | pid keys and stamps validated in decode and update_with |
| SEC-O11 | pass | a prose save is never deleted by a render; size caps before writing; lock bound to its repo |
