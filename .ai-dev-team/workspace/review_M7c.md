# Review M7c — monitor code→task path

Verdict: **CHANGES_REQUESTED** (one major: the stale-board retry has no test. Security: SECURE, no exploitable path found.)

Scope: `git diff master...team/m7c` (commit 8ba718d). Followed the calls into `store.rs` (`BoardStore::modify`, `read_team_file`, `write_team_file`, `read_no_follow`), `mon_validate.rs` (`content_hash`, `check_approval`, the control-character check) and `board.rs::valid_id`.

## Files read
- `crates/vr-ide/src/orch/mon_task.rs`: read
- `crates/vr-ide/src/orch/mon_task_tests.rs`: read

## Findings

[major] crates/vr-ide/src/orch/mon_task.rs:155-183 — The stale-board retry is untested
Scenario: the leader commits a board change between `BoardStore::open` and `board.update`. The window is the data-file write plus its fsync. `update` then returns `Stale`, and the loop has to rebuild the row on the newer board and commit it. The loop looks correct to me: `modify` stores the disk state in the handle, and the row is pushed only when it is still absent. But no test exercises this path and there is no red proof for it, while the notes claim it as behaviour ("stale board retried up to 3 times"). A regression here would either drop the row with a `Store(Stale)` error or loop with the wrong revision.
Fix: move the loop into `fn add_row(board: &mut BoardStore, row: &Row) -> Result<u64, TaskError>`. Test it by opening a handle, committing a change through a second `BoardStore` handle, then calling `add_row`. Assert that the row is added, the second writer's change survives, and 3 stale rounds return `Store(Stale)` with nothing pushed.

[minor] crates/vr-ide/src/orch/mon_task.rs:166-177 — The no-op path still bumps the board revision
Scenario: a concurrent call adds `MC-n` first. The closure pushes nothing, but `modify` still commits `revision + 1` and re-renders the markdown before `Exists` is returned. The result is a spurious revision with no change in it.
Fix: check the row under the lock without committing (`reload` and then `has_row`) before calling `update`, or accept this and say so in a comment.

[minor] crates/vr-ide/src/orch/mon_task.rs:102-110 — Wrong-repo rows are left entirely to the caller (D169 open note)
Scenario: M9 passes the watched project's repo. The row then lists `hooks/guard.py` and `skills/…` in Files on that project's board, and the developer it spawns creates or edits plugin files inside the user's project. P4 plan line 38 already decides this: the row goes on the work-clone board when a runtime orchestrates it, otherwise it becomes a user item. So "AC-M11 as written" is not the right resolution of the open note. Each target already exists on the base (AC-M7: `old` occurs in it), so code can check this deterministically (USER-13).
Fix: before the first write, `statat(…, SYMLINK_NOFOLLOW)` each target under `repo` and require a regular file, otherwise return `Invalid("targets are not in this repo")`. This reads no content. Add a test for it. Record in D169 that M9 must pass the work-clone path.

[low, uncertain] crates/vr-ide/src/orch/mon_task.rs:347-350 — The doc comment claims more than the code does
`serde_json` escapes only U+0000–U+001F, `"` and `\`. It does not escape U+2028 or U+2029, and `mon_validate::is_format_char` (Cf) does not cover those two either, because they are Zl/Zp. A renderer that breaks lines on them could show proposal text at the start of a line. This only matters in a tool that renders the data file. Fix: reject Zl/Zp in validation, or escape them in `data_file_body`.

## Adversarial checks (no finding)
- **Can proposal text reach the row, brief or a cell?** No. The only proposal-derived values are: targets in `[A-Za-z0-9._/-]` with no empty, `.` or `..` segment, no leading `-` and at most 200 bytes, so no pipe, backtick, newline or space can get in; `P-<n>` and `F-<n>` with strict digits; and packs taken from a fixed list. `read_back` re-parses the rendered table and refuses the row if the row count or id changes. A target can still be an instruction-like name made of words (`a.b-c`), but the content hash binds it and it must exist on the base.
- **Binding without re-validation (DM7c-2): accepted.** `content_hash` covers kind, targets, findings and blobs, and the hash is compared stored = recomputed = approved. M7c checks every value it uses itself, and no target is written, so base staleness does not matter.
- **Data file:** opened no-follow (`ELOOP` → refuse). The write is temp + `renameat` under the flock. If a file with identical bytes exists it is reused; any other content refuses. The read-then-write window can only replace a file planted in between with vr-ide's own bytes. The body is deterministic and hash-bound, so retries are idempotent.
- **Nothing else is written:** confirmed by the snapshot test over repo + plugin copy, and by reading the code.
- **DM7c-1 and DM7c-3:** accepted. A hostile `rule_ref` can only lose a pack, never add text.
- **USER-13:** every field, the id, the time format and the retry are chosen by code. **D125:** tests use tempdirs only and never touch HOME.

## Rule check M7c
| ID | Status | Evidence |
|---|---|---|
| AC-M11 | pass | row fields and brief exact (test l.191); data file uses the P4 path |
| SEC-M6 | pass | snapshot test l.295; `NotCode` refusal |
| SEC-M16 | pass | tests l.231, l.266, l.282; alphabets checked in code |
| USER-13 | pass | see above (open-note fix strengthens it) |
| D125 | pass | tempdir fixture; target dir kept |
| BASE-10 | pass | notes: suite, full lib, guards; flakes in untouched files 3/3 |
| BASE-16 | pass | reuses BoardStore, store team-file I/O, board_md, content_hash |
| BASE-14/15/17/18/19, USER-16, COST-9 | pass (self-attested) | notes |

---

# Re-review round 1 (8ba718d..5e3a3b0)

Verdict: **APPROVED**

## Files read
- `crates/vr-ide/src/orch/mon_task.rs`: read
- `crates/vr-ide/src/orch/mon_task_tests.rs`: read
- `crates/vr-ide/src/orch/store.rs` (`is_regular_file_in`): read

## Earlier findings
| # | Status | Evidence |
|---|---|---|
| 1 major: stale retry untested | fixed | `add_row`/`add_row_with` seam. The tests cover a retry that keeps the other writer's change (start+2) and giving up after 3 tries with nothing added. Mutation `STALE_TRIES = 1` turns all three `add_row_*` tests red (fix1/red-stale.log). |
| 2 minor: no-op commit | fixed | The row is checked on the handle's board before each `update`. A stale handle is refreshed by `modify` without committing, so `Ok(_)` with nothing added is no longer reachable on a normal board. Covered by a test for both cases (own handle, late handle). |
| 3 minor: targets under `repo` | fixed | `check_in_repo` runs before any write. `is_regular_file_in` opens each directory step with `O_PATH\|O_DIRECTORY\|O_NOFOLLOW`, so a symlinked parent gets ENOTDIR, and checks the leaf with `statat(SYMLINK_NOFOLLOW)`, accepting only a regular file. It never opens the file. The test covers a plugin-only file, a missing file, a directory, a leaf link, a parent link and a file used as a directory. D169 is amended in the doc. |
| 4 low: U+2028/2029 | fixed | Both are escaped after serialization. They can only occur inside JSON strings, and ` ` parses back to the same value; the round-trip test asserts this. |

## New (non-blocking)
[minor] crates/vr-ide/src/orch/store.rs:1350 — `is_regular_file_in` is `pub`, but it trusts the caller to reject `..` segments. Its only caller, `checked_targets`, already refuses `.`/`..`/empty segments, so this cannot be reached today. A future caller passing `../x` would get a `..` lookup that climbs above `repo`. Fix: return `false` for any `.`, `..` or empty segment inside the function, or make it `pub(crate)` and state the precondition.

## Rule check M7c (round 1)
| ID | Status | Evidence |
|---|---|---|
| AC-M11 / SEC-M6 / SEC-M16 | pass | 16/16 tests; targets bound to the repo; separators escaped |
| USER-13 / D169 (amended) | pass | repo-membership check made in code |
| BASE-10 | pass | fix1 gate: suite, full lib (1 flake in an untouched file, passed 3/3 alone), guards |
| BASE-16 | pass | helper in store.rs, where place_audit allows local disk calls |
