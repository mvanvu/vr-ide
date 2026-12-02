# Review R23: open / save / save as / reload / check through fs() with place jobs

Scope: `git -C .claude/worktrees/r23 show HEAD` (331b34a). Modes: code, security, design QA of the prompts.
Targeted run: `cargo test -p vr-ide --lib -- remote_file` gave `20 passed; 0 failed`.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/place_jobs.rs | read (whole) |
| crates/vr-ide/src/app.rs | read (diff, plus open_path and after_disk_check) |
| crates/vr-ide/src/commands/file.rs | read (diff, plus save_as, answer_close, external-change and deleted handlers) |
| crates/vr-ide/src/commands/dialog.rs | read (diff, plus DocRef) |
| crates/vr-ide/src/commands/explorer.rs | read (diff, plus answer_trash and finish_trash) |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/recovery.rs | read (diff, plus clean and write_entries) |
| crates/vr-ide/src/i18n/en.toml, vi.toml | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read (diff, plus scanner and ratchet) |
| crates/vr-ide/tests/remote_guard.rs | read (diff, plus Machine::new and Host) |
| crates/vr-ide/src/remote_file_tests.rs | read (the late-save, close and save-as tests) |
| snapshots/..remote_file_link_prompt.snap | read |
| callee followed: crates/vr-remote/src/fs.rs (RemoteFs open_doc / save_doc / commit / save_own / check_doc / send_write) | read |

## Findings

[blocker] place_jobs.rs:499-501, place_jobs.rs:485-490, explorer.rs finish_trash (`close_doc` loop after `tabs_under(app, &done)`): late answers close tabs without checking for edits typed while the job ran.
Scenario 1: close prompt, choose Save. The save takes longer than 300 ms, so the tab stays open and editable. The user types more. The answer arrives, `mark_saved_at(rev)` runs, then `close_doc(i)` runs with no `is_modified()` check. The text typed after the bytes went out is lost: it is not on the server and not in recovery.
Scenario 2: Save As over x.txt runs late while another tab on x.txt is unmodified (`check_other_tabs` passed before the job). The user edits that tab. `finish_save` closes it through `other_tabs_on`, and those edits are lost.
Scenario 3: remote delete. `keep_discarded` takes its snapshot before the job. Edits typed while the delete runs are closed away by `finish_trash`.
Fix: in `finish_save`, after `mark_saved_at(rev)`, close only when `!is_modified()`. Otherwise keep the tab and warn "changed while saving". Before closing the other tabs in Save As or the tabs in `finish_trash`, re-check `is_modified()` and refuse, or call `keep_discarded` on them first. Add a test that types during a late close-save.

[blocker] place_jobs.rs:822, place_jobs.rs:869-878 with vr-remote fs.rs `open_doc` (`set_token`), place_jobs.rs:117-122 and 158-170: a background read moves the version a save expects before the UI takes its bytes, and nothing serializes jobs per document. CWE-362.
Scenario: an unmodified tab gets a server watch event, and `recheck_remote` starts with `modified=false`. On a slow link it outlasts 300 ms. Its worker's `open_doc` reads the external version V2 and sets the RemoteFs token to T2. Before the answer is drained, the user types and presses ctrl+s. `disk_state` is still InSync, so a Checked save goes out, `save_own` reads `mine = T2`, and the write succeeds over V2. The recheck answer is then dropped because `revision != rev`. The external change is overwritten without any question, which breaks SEC-R14 and AC-R8. `reload_remote` has the same window, as does a second open of the same path while the first is in flight.
Related:
- `run` spawns one thread per job.
- `drain` applies any ready answer even when an older job for the same document is still pending, so answers for one document are not applied in order.
- Two saves of one document can both be in flight: ctrl+s twice, or Quit "Save all" retried after `SaveOutcome::Pending`. The write order on the server is not fixed, and the loser gets a false conflict prompt.

Deviation 4 covers only a document modified at the start of the job.
Fix: keep a FIFO of place jobs per path and start a job only after the previous answer for that path was applied. At minimum, do not start a Checked save while a read, check or save job for the same path is pending: queue it, or answer `Pending`. Also, a read whose bytes the UI does not take must not keep its token. One option: add a RemoteFs read that returns `(Document, Token)` and adopt the token on the UI thread only when `apply_fresh` runs. Another: set `ChangedOnDisk` on the tab when the job starts and clear it only when the fresh bytes are applied. Add a test that holds a recheck read across typing plus a save.

[blocker] commands/dialog.rs:12-37 (DocRef) as used by place_jobs.rs:475-496 and the other `then` closures: late answers find their tab by index plus path, not by document identity. Buffer revisions are per-buffer counters starting at 0, so a revision taken from one document often matches another.
Scenario: an untitled tab A at index 2 runs Save As "x.txt", and the job is late. The user closes A (Discard) and makes a new untitled tab B, which lands at index 2. `find` matches (`path == None`). `finish_save` gives B the path x.txt and calls `mark_saved_at(rev_A)`. When `rev_A == rev_B` (small counters on both), B shows as saved while the server holds A's text. B then closes with no prompt, and its text is lost. The same happens with a titled tab that is closed and reopened while its save is in flight.
Fix: give each tab a unique id (a global counter on the Document, or a tab generation in App) and carry it in the job. The `then` closures act only when the id matches.

[major] app.rs:2016-2020 (`after_disk_check`), reached from place_jobs.rs:904: a modified remote tab whose file changes on the server gets the local external-change prompt. Its `doc_version()` fails with `DocError::NotLocal`. The prompt shows "a.txt: <not a local document>. Keep mine writes nothing until the file can be read." That is a wrong error on a normal flow, it carries no server version, and no test covers it (only the `quiet` path is tested). No local file is touched, because `Document::local()` refuses first.
Fix: in `recheck_remote`'s `then`, for a modified tab in `ChangedOnDisk` with no dialog open, call `ask_change(app, i, false, None)` instead of `after_disk_check`. Add a test that changes the server file under a modified tab.

[minor] place_jobs.rs:263-271: place jobs are not dropped on `switch_workspace`, so a late open answer adds a tab of the old folder to the new workspace.
Fix: clear `place_jobs` in `switch_workspace`, or tag each job with a workspace generation.

[minor] place_jobs.rs:716-718: the untitled shadow path `<dir>/.vr-untitled` reaches `RemoteFs::commit`, which removes the RemoteFs metadata of that path. If a real `.vr-untitled` is open, its next save asks a false conflict.
Fix: use a path that cannot name a file, or give RemoteFs an untitled form.

[minor] place_jobs.rs:896: "reload failed" is English text built with `format!`, so a vi window shows English.
Fix: use `file.reload_failed`.

## Judgments asked
1. Local same-path: no remote open, save, save as, reload, recheck or recovery path reaches the local file. `is_own_path` compares lexically, `resolve` is lexical, and `event_loop.rs` uses `write_docs_at` and `publish_at` with `recovery_place()`. Recovery names are `stamp-` followed by `clean()` output. `clean()` keeps only `[alnum . - _]` and the stamp prefix rules out `..`, so neither the host name nor the file name can escape the recovery folder. The dot-dot test confirms it.
2. Save on a copy: the shadow is safe for the bytes, because RemoteFs keys tokens by path. Revision marking is safe for one save, but not across a closed tab (blocker 3) or a parallel read or save (blocker 2). `Pending`: Quit and workspace switch stop and lose nothing. A retried Quit starts a second parallel save (blocker 2). The link prompt, size refusal, FIFO refusal and "not saved: disconnected" are correct and tested.
3. D93: create, rename, copy, move (with `is_dir` in the same job) and delete run on place jobs. The UI waits at most 300 ms. Per-document order is not guaranteed (blocker 2).
4. Late answers: a closed tab is ignored for ordinary tabs. After a reconnect, an error comes back as "disconnected" and the tab stays modified. A different-revision answer is guarded only by revision compares that can collide (blocker 3).
5. remote_guard prefix: this does not weaken the sweep. The window never knows `prefix` (a testkit concept). A real leak names the decoy path, which stays outside the allowed directories and is still snapshot-checked. A narrower option is a test-only extra fence allowance for `prefix` alone instead of moving it under the state dir. It is equivalent in strength, so no change is required.
6. Baselines: by my scan, app.rs is 2 now (was 3) and explorer.rs is 11. explorer.rs was already 11 before R23, so 15 was a stale row. Both rows now equal the real counts, and place_jobs.rs has 0 hits.
7. Deviations: 3 is acceptable once blockers 1 and 2 are fixed. 4 is incomplete (blocker 2). 5: both riders are on the R29 board row (files_changed wiring, `remote::busy` counting place jobs). 6 and 7 are fine.

Design QA (prompts): the link prompt uses Title Case, names the file, target and host, sanitizes the target and cuts it at 120 characters, defaults to Cancel, has en and vi texts, and has a snapshot: pass. The change and replace prompts reuse the local texts and defaults: pass. The prompt in the major finding is wrong for remote.

## Rule check R23
| Rule | Status | Evidence |
|---|---|---|
| AC-R7 | pass | open, byte-exact save (BOM, CRLF, mode), non-UTF-8 read-only, 16 MiB and FIFO tests |
| AC-R8 | fail | conflict prompt works, but a background read lets a save overwrite an external change without asking (blocker 2) |
| AC-R13 | pass | `start_save` checks the link state; disconnected test |
| AC-R14 | pass | `files_changed` plus test; event wiring is a rider on R29 |
| AC-R20 | pass | no recent entry for a remote open; recovery names prefixed with the host |
| SEC-R8 | pass | all remote branches go through `fs()`; lexical own-path; guard sweep runs `file.open <path>`. The major finding goes through `Document::local()`, which refuses, so nothing local is touched |
| SEC-R9 | pass | `ssh-<host>-<fnv64>@` prefix on every write path (event_loop, keep_discarded); local file untouched (test) |
| SEC-R12 | pass | asked once per link, Cancel default, writes refused, target sanitized and capped |
| SEC-R13 | pass | 16 MiB, FIFO, round-trip tests |
| SEC-R14 | fail | blocker 2 (save over an unseen version) and blocker 3 (tab marked saved when it is not) |
| SEC-R27 | pass | `clean()` names, dot-dot test, 0600 asserted |
| REAL-1 | pass | ConfirmDialog, snapshot |
| EASE-1 | pass | "waiting for the server" notice; answers held while a dialog is open |
| EASE-2 | fail | the major finding: wrong "cannot read" error in the change prompt |
| BASE-3 | pass | red step in notes (15 compile errors) |
| BASE-4 | pass | trimmed outputs in notes |
| BASE-16 | pass | Reuse table; `run`/`drain` generalize `run_ws_job` |
| BASE-20 | pass | removed helpers have no callers left |

Round 0 verdict: CHANGES_REQUESTED

## Fix round 1 re-check
Scope: `git diff HEAD` in the r23 worktree (uncommitted, on top of 331b34a). Files read: place_jobs.rs, commands/dialog.rs, commands/explorer.rs, app.rs, app_workspace.rs, vr-core document.rs, i18n en.toml and vi.toml, and "## Fix round 1" in the notes. I ran `cargo test -p vr-ide --lib -- remote_file`: 31 passed, 0 failed.

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| B1 close or Save As or delete drops edits typed during the job | fixed | `finish_save` closes only when `!is_modified()`. Save As keeps an edited other tab and marks it ChangedOnDisk. `finish_trash` closes only unmodified tabs or tabs still at the `(id, revision)` snapshot. |
| B2 untaken read moves the token / no order per file | fixed | See "B2 airtightness" below. |
| B3 DocRef by index plus path | fixed | `DocRef.id` comes from `Document::id()`. `find` matches by id only, and id 0 is never assigned. |
| Major: local change prompt for a remote tab | fixed | `recheck_remote` calls `ask_change(app, i, false, None)`. The local `after_disk_check` reload branch can no longer be reached for remote, because an unmodified ChangedOnDisk tab returns to `reload_remote` first. |
| Minor: workspace switch | fixed | `PlaceJobs::clear` in `switch_workspace`. `drain` returns when the list shrank. |
| Minor: `.vr-untitled` | fixed | The shadow name holds a NUL byte. |
| Minor: English "reload failed" | fixed | `rfile.reload_failed` exists in en and vi. |

### B2 airtightness (the question asked)
Only three things commit a RemoteFs token outside a confirmed save: `open_doc` (open, reload, the fresh read inside a recheck), `check_doc` (only for a touch with the same sha256, which is harmless), and the supervisor's lost-save resend (the bytes are the tab's own). Each `open_doc` use is covered:
- **open:** an already-open path returns before any read. A tab that appears while the read runs is marked when its text differs or it is modified.
- **reload:** the bytes are always taken. When the recovery write fails, the tab is marked.
- **recheck:** a fresh read that is not applied gives `taken_back`. The state becomes or stays ChangedOnDisk on every branch: quiet, dialog open via `after_disk_check`, and ask.

The key property is that a keyed job stays in `place_jobs` until its answer is applied. A save on that file is therefore queued behind it. When it starts, `start_save` re-runs the ChangedOnDisk check, and the earlier answer has set the mark by then (FIFO). A job answered within JOB_WAIT is applied on the spot, so there is no window there. Every Checked save goes through `start_save`; OverwriteSeen and As carry explicit versions. A recheck can never lower ChangedOnDisk to InSync, and only `mark_saved_at` (an applied read, or a save the user confirmed) clears it. I found no path that sends a Checked save on a token the tab did not take. Airtight within the keyed jobs.

### FIFO deadlock (the question asked)
None. Neither check looks at a later job: `drain` checks only earlier jobs, and `blocked` checks the jobs before the one being applied plus the jobs its own answer already started. A follow-up on the same key therefore starts at once, or queues behind its own siblings, and is spliced in at the answer's position, before later jobs on that file. A queued `start` re-checks `blocked` when it runs, and that cannot be true then, so nothing re-queues itself forever. A hung worker holds only its own file's queue, until the RemoteFs deadline or a workspace switch.

### vr-core `Document::id` (the question asked)
Safe:
- `Document` is not `Clone`, so ids are never shared.
- No vr-ide code replaces a document in place: every path either pushes a new tab or mutates the existing one.
- The counter is a static `AtomicU64` starting at 1, and `Relaxed` is enough for uniqueness.
- For local dialogs, matching by id is strictly safer than matching by path, because a reopened tab is no longer taken for the old one.

### Deleted server file under a modified remote tab (the question asked)
This is not the same defect class as the major. The major read a local version (`doc_version`, refused with NotLocal) and showed a false error with no server version. `prompt_deleted` reads nothing from disk:
- Recreate goes through `save_doc`, then the remote save, which recreates the file with expect Absent.
- Close goes through `keep_discarded`, which writes recovery names with the host prefix.
- Keep writes nothing.

What is left is wording only ("deleted on disk", "File Deleted on Disk"), plus the unmodified-tab notice "was deleted on disk; the buffer is kept" built with `format!` in `after_disk_check`. Suggest a rider on R29, which owns the remote notices, rather than holding this round.

### New findings
[minor] commands/explorer.rs: the D93 jobs (rename, move, copy, delete) run through `run` with no `keys`, so they are not ordered against the file jobs.
Scenario: ctrl+s on a slow link, then delete the same file in the explorer. The delete answer closes the unmodified-at-snapshot tab. The save then lands, and `save_own` gets a conflict, sees the file absent, and recreates it, so the delete is undone without a word. With a rename instead, the late save treats the tab's new path as a Save As and recreates the old path.
No text is lost: the bytes are the user's own and recovery was taken.
Fix: pass the affected paths, plus the paths of open tabs under them, as `keys` to these jobs.

[minor] place_jobs.rs, the Save As branch of `finish_save`: a kept edited tab leaves two tabs on one path. `find`, the watch and the recheck reach only the first of them. The kept tab stays ChangedOnDisk, so its save always asks and nothing is lost.

## Rule check R23 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-R7 | pass | unchanged; tests green |
| AC-R8 | pass | B2 queue plus the sticky mark; test remote_file_save_waits_for_a_read_on_the_same_file_and_asks |
| AC-R13 | pass | unchanged |
| AC-R14 | pass | unchanged; quiet recheck keeps the mark |
| AC-R20 | pass | unchanged |
| SEC-R8 | pass | remote question via `ask_change`; the local reload branch cannot be reached for remote |
| SEC-R9 | pass | unchanged |
| SEC-R12 | pass | unchanged; vi 80x24 snapshot |
| SEC-R13 | pass | unchanged |
| SEC-R14 | pass | B2 and B3 fixed (see above) |
| SEC-R27 | pass | unchanged |
| REAL-1 | pass | vi link prompt snapshot wraps inside 80 columns |
| EASE-1 | pass | "waits for the earlier server call" notice on queued jobs |
| EASE-2 | pass | major fixed; new texts name the file and the reason |
| BASE-1 | pass | vr-core document.rs and app_workspace.rs listed as deviations, both needed |
| BASE-3 | pass | 11 new tests, red under mutation (notes F4) |
| BASE-4 | pass | trimmed outputs F3–F7 |
| BASE-16 | pass | no duplicated logic |

APPROVED
