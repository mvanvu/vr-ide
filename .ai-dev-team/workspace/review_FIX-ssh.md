# Review FIX-ssh (commit 87e1101a)

Verdict: **CHANGES_REQUESTED** (4 major, 2 minor). By reading only; no test was run by the reviewer.

The save conflict check is untouched: `sh.docs` is written only by `set_token`, `commit` and `move_docs`; `read_media` and `seen` never write it, and no save reads `sh.media`. No path was found on which a media read lets a stale text save pass or a good one fail.

Line numbers are those of the commit.

## Findings

[major] crates/vr-ide/src/place_jobs.rs:1822 - many changed pictures freeze the window after a reconnect
Scenario: 30 picture tabs, a job on the server rewrites all 30 while the link is down. The changed list now names pictures, so `files_changed` calls `recheck_at` for each. Each call is its own `run_on`, which waits up to `JOB_WAIT` (300 ms, line 298) on the UI thread for a hash of the whole file (up to 16 MiB). -> at 100 ms per answer about 3 s, at worst 9 s, without a key or a frame. `Reconnected` follows at once and asks for all of them again in one job, so these calls add nothing. Line 1801 has the same loop for files that are gone or back; after a manual connect it is the only route, so a deleted folder of 30 pictures freezes the window too. The 30-tab test has only unchanged files and cannot see it.
Fix: ask for the media paths of `files_changed` in one job (share the job of `recheck_media_tabs`), and confirm the marks of line 1801 in one job that holds those paths as keys. Test: 30 changed and 30 deleted pictures with held answers, both ways back, at most one job pending.

[major] crates/vr-remote/src/fs.rs:1230 (read at :808) - versions of closed pictures are kept for the whole connection and hold the reconnect back
Scenario: the user looks through 300 photos of 8 MB and closes them. `sh.media` drops an entry only in `set_token` or a rename, never when a tab closes. At each automatic reconnect `changed_docs` has the helper read and hash all 300 files (2.4 GB; `Hash` always reads the whole file), 8 at a time, before `resend_lost_saves` and `Reconnected`. -> held saves, the notice and the picture tabs wait for files nobody has open, again at every drop, longer the longer the window is used. The text map has the same growth, but of small files.
Fix: forget the entry when the media tab closes; or, in `changed_docs`, ask `Stat` first for media entries and hash only when the stamp differs from the noted one. Test: a closed picture is not asked for.

[major] crates/vr-ide/src/place_jobs.rs:1788 - a picture behind a link out of the folder stays "deleted" after its file is back
Scenario: `a.png` links out of the folder and the user said yes. Its target is missing when the tab reads it after a reconnect: marked deleted, last picture kept (`Failure::Gone`). The target comes back during the next drop. `recheck_media_tabs` does not set a deleted tab to read again, and `seen` always answers `OutsideRoot` for such a link, which `.ok()?` drops. -> mark and old picture stay after every later reconnect; opening the file again does not help either (`opened_again` reloads failed tabs only). Only Reload File from Disk does. The single check `recheck_media` handles this error with `checked(.., false, ..)`.
Fix: drop only disconnected errors; take every other error as "not known to be gone", as `recheck_media` does. Test: extend the link test with gone, then back, for both ways.

[major] crates/vr-ide/src/place_jobs.rs:1769 with places.rs:385 - the last picture is lost when its folder is gone at a manual connect (AC-11)
Scenario: the link gave up, the folder is deleted on the server, the user connects again and `refill_ssh` gets the folder in `missing`. The tab is set to read again; the read fails with `NotInRoot` (no open folder holds the path), which becomes `Failure::Other`, and `apply` keeps the picture only for `Gone` and `NotConnected`. -> the picture is replaced by an error text, without a deleted mark. Before this commit it stayed. AC-11: a deleted file "keeps the last picture and is marked as deleted".
Fix: for a tab outside every open folder of the place, do not set it to read; mark it deleted when its folder is in `missing`. Test: refill with the folder missing, shown and hidden tab.
Basis: read from the contract of `refill_ssh` and `Unplaced::NotInRoot`; its callers were not read (see Notes).

[minor] crates/vr-ide/src/place_jobs.rs:1769 - a link question the user declined comes back at each reconnect
Scenario: the user answers Cancel to "This link leads out of the workspace folder" and leaves that tab shown. The re-check sets it to read again, the read answers `Outside`, and `apply` opens the question again. -> on an unstable link a dialog opens with nobody asking and takes the keys, also from the terminal panel. Cancel is preselected, so nothing is read without a yes.
Fix: leave tabs whose failure is `Outside` out of the re-check; opening the file again already asks.

[minor] crates/vr-remote/src/fs.rs:1230 - the gap the notes name: a late picture read notes its version for a file that is text by then
Scenario: "Open as Text" while the picture is still being read, and the file changes between the two reads. `read_media` inserts after `set_token` removed the entry. If its version is the newer one and the link drops before the watcher tells, the text tab is not named or reloaded, at any later reconnect either, because the entry equals the server's version. If its version is the older one, the false "changed on the server" returns at each reconnect: `check_doc` answers `InSync` and leaves the entry. Window of milliseconds; a save still ends in a conflict, so no data is at risk.
Fix: a counter that `set_token` raises; `read_media` takes it before the read and inserts only when it is unchanged.

## Checked, no finding
- Rename moves both maps; delete is noted as `None` and named once; a manual connect starts with empty maps.
- Lock order: no two of `docs`, `media`, `lost` are held at once.
- Second drop: the look's errors are skipped and the next `Reconnected` asks again. The test drops the link before the look starts, not while an answer is held.
- Late answers: tabs are looked up again by place and path; a changed mark is asked again before it is set.
- Hidden tabs: only `load` is set; no read and no decode starts.
- SVG as picture: `checked` never touches text or `read_only`. SVG as text goes through the ordinary check.
- Names in the notice go through `shown` (`sanitize`).

## Files read
| File | Status |
|---|---|
| crates/vr-remote/src/fs.rs | read |
| crates/vr-ide/src/place_jobs.rs | read |
| crates/vr-ide/src/places.rs | read |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/media_reconnect_tests.rs | read |
| .ai-dev-team/workspace/04_dev_FIX-ssh.md | read |

Followed from the diff: vr-ide media.rs, vr-remote supervisor.rs (`adopt`), vr-server fs_read.rs and resolve.rs (`hash`, links).

## Rule check FIX-ssh
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | every hunk serves one of the two findings |
| BASE-2 | pass | no trait, event or wire change; the new map is private |
| BASE-3 | pass | redA, redB, redC logs: each of the 8 tests failed at least once. Not covered: findings 1 to 4 |
| BASE-6 | pass | the added comments: English, at most 3 lines, no history |
| BASE-7 | pass | author as the project asks, no attribution, imperative message, only task files |
| BASE-9 | pass | paths go through `locate`; a link out needs the earlier yes; no secret logged |
| BASE-16 | pass | `recheck_at`, `checked`, `move_entries` shared; no copy found |
| BASE-23 | pass | tests loop over both ways back; Retry runs the same `adopt` cycle |
| BASE-32 | pass | D-MP-3 the SVG stays a picture; D-MP-9 no new decode for a hidden tab; D-MP-12 `only_copy` still guards the switch, Go to Line untouched |
| BASE-42 | pass | no test setting changed; waits end on events, 30 s bounds a hang |
| BASE-47 | pass | own search for `seen`, `read_media`, `read_bytes`: same callers as the Readers list |
| BASE-56 | pass | one function, one map, one generic helper with two callers |
| USER-21 | pass | `bob@devbox`, `a.png` and the like only |
| AC-5 | pass | 30-tab test: one read; an unchanged file answers `Same` |
| AC-9 | pass | media tabs stay read-only and unmodified; no save path touched |
| AC-10 | pass | cover and player read the new version (video test, both ways) |
| AC-11 | fail | findings 3 and 4 |
| SEC-MP-12 | pass | one copy per version, asserted in the video test |
| SEC-MP-14 | pass | the media branch comes first in `recheck_at`; SVG test after six reconnects |

## Notes
- One read-only shell call was denied by the permission check and not repeated. It held searches for the callers of `refill_ssh` and, by the reviewer's mistake, a stray attempt to run a path `.ai-dev-team/x`. Nothing in it ran.

CHANGES_REQUESTED

## Re-check round 1 (commit f071c919)

Verdict: **APPROVED** (0 blocker, 0 major, 3 minor). By reading only; no test was run by the reviewer. The build and the tests are the leader's gate.

### The six findings
| # | Status | Evidence |
|---|---|---|
| 1 | closed | `files_changed` starts no job for a media tab; `recheck_media_tabs` starts one look and at most one confirming job, so at most two waits of 300 ms for media tabs. Test with 30 changed, deleted and returned pictures, both ways |
| 2 | closed | `changed_docs` compares text tokens only and leaves out paths of `sh.media`; the look asks for open tabs only; the map holds at most 4096 entries |
| 3 | closed | `look_at` drops only a disconnected error; any other means "not known to be gone". Test shown and hidden, both ways |
| 4 | closed | a tab below `ssh.missing` is marked without a read; a read already waiting gets NotFound through `gone_roots`. `h.fs`, which opened the folders, is the place's own `RemoteFs`, so the set is the right one |
| 5 | closed | `declined` keeps the tab out of the look and of the changed list; opening the file again asks |
| 6 | closed | entry made before the read, removed by `set_token`, noted only when still there |

### Minor findings (reported, not to be fixed now: D-MP-14)
[minor] crates/vr-remote/src/fs.rs:1330 - a picture read that starts after the text was read, but before the tab switched, puts the entry back
Scenario: "Open as Text" has its answer, which waits behind a dialog; the link comes back and the picture tab still shown starts a read. -> the text tab is left out of `changed_docs`, so at a later reconnect a change of that file is neither named nor reloaded, until a watcher event or a save. A save still ends in a conflict, so no data is at risk.
Fix: forget the entry when the text takes the tab.

[minor] crates/vr-remote/src/fs.rs:289 - a second drop before the look can cost one changed notice
Scenario: the shown tab read the new version, the link drops again before the look asked for that file. -> `before` becomes the new version and the file is not named. The new picture is already on the screen.
Fix: replace `before` only once a look has told it.

[minor] crates/vr-ide/src/place_jobs.rs:1807 - a picture in a folder that is no longer open, whose read was cut by the drop, is replaced by an error
Scenario: the drop cuts a read (`load` stays set), then a saved connection fills the place again with its one folder and the tab lies in another. -> the read fails with `NotInRoot`, `Failure::Other`, and the old picture goes. The file is not touched, and nothing says that it was deleted.
Fix: keep the picture for `NotInRoot` as for `NotConnected`.

### Points asked about
- Save conflict check: untouched. `sh.docs` keeps its writers (`set_token`, `commit`, `move_docs`); `read_media`, `seen` and `note_viewed` write `sh.media` only; no save reads it. `read_max` and `hash_on` take the live session before the root ids, as before.
- Locks: `media`, `docs`, `lost`, `roots`, `gone_roots` are each held for one statement or block, never two at once, never across a request.
- The hang of the tests: the product cannot get there. `cycle` runs only for a link that is Stalled or Failed. Those states come from a session that already left `Connected` (or from the supervisor after that), and `Shared::end` sets the session's state before it tells the watchers. So the drop inside `replace_session` returns at once. A manual connect makes a new `Remote` and does not call it.
- The look and the confirming job: tabs are looked up again by place, path and kind; a wrong mark is asked again under the file keys; a job waits only for earlier jobs, so no circle; the keys go with the job. A lost link leaves its files to the next reconnect.
- Text tabs in `files_changed`: same `recheck_at(.., true)` and the same notice as before.

### Known limits
- A hidden tab behind a link out loses its mark until shown: acceptable. The tab's own read puts the mark back; no content is lost.
- One waiting look per reconnect behind an open dialog: acceptable. Each is small, and all are applied once the dialog closes.

### Files read
| File | Status |
|---|---|
| crates/vr-remote/src/fs.rs | read |
| crates/vr-ide/src/place_jobs.rs | read |
| crates/vr-ide/src/media_reconnect_tests.rs | read |
| .ai-dev-team/workspace/04_dev_FIX-ssh.md | read (Round 1) |
| .ai-dev-team/workspace/04_dev_FIX-ssh-A.md | read |
| .ai-dev-team/workspace/04_dev_FIX-ssh-B.md | read |

Followed from the diff, in parts: vr-remote remote.rs, session.rs, supervisor.rs; vr-fs place.rs; vr-ide media.rs, places.rs, remote/mod.rs, remote/lifecycle.rs, ssh_conn/registry.rs, ssh_conn/attempt.rs.

### Rule check FIX-ssh, round 1
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | each hunk serves one of the six findings |
| BASE-2 | pass | no trait or wire change; one new public function, `take_changed_away` |
| BASE-3 | fail (minor) | place_jobs.rs: each guard proved red. The six tests of fs.rs have no red run of their own (part A says so); two of its guards were proved through the vr-ide tests. By reading, the tests for findings 4 and 6 fail without their fix |
| BASE-6 | pass | comments English, at most 3 lines, no history |
| BASE-9 | pass | paths go through `locate`; a link out is read only after a yes |
| BASE-16 | pass | `look_at` and `recheck_media` shared; `run_on`, `defer`, `find`, `checked` reused |
| BASE-23 | pass | tests loop over both ways back, shown and hidden |
| BASE-32 | pass | D-MP-3 an SVG stays a picture; D-MP-9 a hidden tab only gets `load`; D-MP-12 `only_copy` untouched; D-MP-13 a hidden tab is read again when shown; D-MP-14 minors reported only |
| BASE-42 | pass | no test setting changed; 30 s and 60 s only bound a hang |
| BASE-47 | pass | own search for `read_media`, `files_changed`, `recheck_media_tabs`, `replace_session`: every caller looked at |
| BASE-56 | pass | one struct, one set, one job function per step; no option |
| USER-21 | pass | neutral names only |
| AC-5 | pass | only the shown tab reads; the 30-picture test |
| AC-9 | pass | media tabs stay read-only; no save path touched |
| AC-10 | pass | `read_media` returns the bytes and the version read |
| AC-11 | pass | findings 3 and 4 closed, with tests |
| SEC-MP-12 | pass | the copy of a video is untouched |
| SEC-MP-14 | pass | the media branch comes before the text path in `recheck_at` and `files_changed` |

APPROVED

## Gate round
c4f3ce8e (test and notes only): confirmed by reading. supervisor.rs:627-630 emits Reconnected unconditionally after FilesChanged; lifecycle.rs:183 is the only caller of files_changed, and lifecycle.rs:179 runs recheck_media_tabs on Reconnected. No other emitter of either event in the product. Both asserts of the test are unchanged.

Verdict: APPROVED
