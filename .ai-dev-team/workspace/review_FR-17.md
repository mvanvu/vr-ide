# Review FR-17: explorer place jobs keyed, Save As conflict name

Tools available: Read, Bash (read-only), Write (this file only), Skill, SendMessage, SubagentHandback.
Skills: code-review-checklist, security-review-checklist.
Scope: `git -C .claude/worktrees/fr17 show HEAD` (3e684de).
Command run: `cargo test -p vr-ide --lib -- remote_file` gave 37 passed, 0 failed.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/place_jobs.rs | read (whole diff, plus blocked/defer/drain/run_on, start_save, finish_save, ask_change, reload_remote, recheck_remote, save_as_remote, answer_replace) |
| crates/vr-ide/src/commands/explorer.rs | read (diff, plus answer_new, rename_then, retarget, check_tab_free, paste, copy_free, move_and_finish, plan_moves, answer_trash, finish_trash) |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/remote_file_tests.rs | read |
| crates/vr-remote/src/fs.rs (save_own, expect_of_token) | read to follow the contract only |
| crates/vr-server/src/fs_write.rs (commit) | read to follow the contract only |

## Answers to the brief

**Ordering holes.** I found none that loses data. All six explorer write calls (create_file/dir, rename, copy, move_to, delete) now go through `run_paths`, and no caller of the unkeyed `run` is left. `shares` uses `Path::starts_with`, which compares whole components, so `/a/b` does not match `/a/bc`.
- Folder operation with open tabs under it: the save key `F/a.txt` matches the folder key `F`, in both directions.
- Open in progress with no tab yet: the open job is keyed on `F/a.txt`, so the delete of `F` waits for it. The tab the open adds is not in `snap`. `finish_trash` closes it when it is unmodified, and keeps it with `kept_deleted` when the user typed into it.
- Rename or move after the job was asked: a later job on the target is refused at the server, because rename and move never write over an existing name.

**Deadlock or starvation.** No deadlock: `drain` and `blocked` look only at earlier jobs, so the wait graph has no cycles. Starvation is bounded by the earlier job's run time. A long folder delete that holds saves under that folder is acceptable: those files are being deleted in the order the user asked, the queued notice is shown, and a hung worker is cleared by the RemoteFs deadline or a workspace switch. The paste key is too broad; see m1.

**Path re-read in start_save.** I found no way it can send a save to a path the user did not mean. A tab's path changes only through `retarget` or Save As. `retarget` comes from rename or move, which `check_tab_free` and the server refuse over an existing name or a name a tab holds. A rename onto an existing file is therefore impossible. Even so, the save would expect the version of the new path, or expect it absent (FR-18), so it would ask before writing. The re-read is limited to `How::Checked && own == target`, so Save As, OverwriteSeen and Replace keep their explicit targets. One side effect is good: a ctrl+s queued on the kept tab behind the Save As now goes to `x (conflict).txt`. Before, it went to `x.txt` holding the Save As version. This path has no test; see m3.

**"(conflict)" name.** The name is checked against open tabs only. The server side has no race: RemoteFs knows no token for the new name, so `expect_of_token(None)` gives `Expect::Absent`. The server then places the file with `rename_noreplace` under the directory lock, and EEXIST becomes a Conflict. In `save_own`, `(None, _)` breaks out of the retry, so the result is ChangedOnDisk and the question. A file of that name with identical bytes counts as "Written", which is harmless. The user is told: the warning names `x.txt → x (conflict).txt` in en and vi. One small inaccuracy: the text says "saving it writes that new file". When a server file of that name already exists, saving asks first. This is wording only.

**R23 round-1 protections.** All still hold:
- `finish_save` Close keeps an edited tab, unchanged.
- `finish_trash` uses the snapshot, unchanged.
- The B2 sticky mark is unchanged.
- The kept Save As tab moves from ChangedOnDisk to InSync on a fresh path that has no token, so its first write can only create the file.
- `late_*` tests pass.

**Unkeyed `place_jobs::run`.** I recommend removing it; see m2.

**FR-18.** Out of scope, and it gives only a false question, never data loss. After a rename or move, `meta(new)` is None, which gives `Expect::Absent`. The file exists, so the result is Conflict, then `(None, _)` breaks, then ChangedOnDisk and the question. A stale token for the new path left from an earlier open asks too, because the sha differs. The only exception is identical bytes, where the write changes nothing.

## Findings

[minor] crates/vr-ide/src/commands/explorer.rs:1711 — the paste is keyed on the whole `dest` folder
Scenario: the user copies a large folder into the workspace root over a slow link. With the folder-aware `shares`, every open, save, reload and recheck in the workspace waits until the whole copy finishes. Quit save-all waits too. Each one shows "waits for the earlier server call on this file", which is not true for unrelated files. No data is lost.
Fix: key the copy on the sources plus `dest.join(name)` for each item (the n=0 name). The other "copy N" names need no key: `copy_free` creates them with an atomic no-replace on the server, and any later file job on that name finds the file there.

[minor] crates/vr-ide/src/place_jobs.rs:179 — `run` (unkeyed) has no callers left
Scenario: a future explorer or file call that uses `run` skips the per-path order, and the R23 re-check defect comes back (a late save undoes a delete).
Fix: remove `run`, or make it private behind `#[cfg(test)]`. Point the module doc at `run_paths` as the entry for server writes.

[minor] crates/vr-ide/src/remote_file_tests.rs — two of the asked states have no test
Scenario: (a) an open running, then a delete of its folder: the tab that arrives is closed, or kept if typed into. (b) a ctrl+s on the kept tab queued behind the Save As goes to `x (conflict).txt` and leaves `x.txt` alone. Both work by reading the code, but a regression in either would go unnoticed.
Fix: add these two tests with the existing cut/heal pattern.

[minor] crates/vr-ide/src/place_jobs.rs:1096 (reload) and :798 (ask_change) — a deferred job drops itself without a word when the tab's path changed
Scenario: a rename is running and the user presses Reload. The reload is queued, and after the rename the path check fails, so nothing happens and nothing is said. The tab keeps its state, and a ChangedOnDisk mark still makes the next save ask. Nothing is lost. FR-17 makes this reachable because explorer jobs now block.
Fix: re-read the path the way `start_save` does now, or show `rfile.stopped`.

## Rule check FR-17
| Rule | Status | Evidence |
|---|---|---|
| SEC-R14 | pass | Explorer jobs are ordered with file jobs by path and folder (place_jobs.rs:118-122, explorer.rs 5 call sites). The kept tab's first write expects Absent, enforced at the server (fs_write.rs:572-576, rename_noreplace). A save after a rename asks (test rename_then_save). |
| BASE-1 | pass | The diff touches only place_jobs.rs, explorer.rs, the tests and the en/vi `kept_changed` text (deviation listed). |
| BASE-2 | pass | No RemoteFs or protocol change. |
| BASE-3 | pass | 6 new tests and 1 changed test. M1 and M2 mutation reds are logged. Two gaps are noted in m3. |
| BASE-4 | pass | The notes have a "Commands (trimmed)" section. I reran the targeted command: 37 passed. |
| BASE-9 | pass | Keys are built from paths already checked by `below_root`/`within`/`ensure_within`. |
| BASE-16 | pass | Reuses blocked/defer/run_on. `conflict_path` is justified because `copy_name` probes the server. |
| BASE-20 | pass | `run` was kept, as the notes say (m2 recommends removing it). |
| BASE-50 | pass | Reviewer was read-only. Only the allowed command was run. |

APPROVED
