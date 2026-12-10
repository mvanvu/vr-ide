# Review FT-RMTEAM (commit 0861e99, code + security)

Tools available: Read, Bash (read-only git/grep), Write (this file), Skill, SendMessage, SubagentHandback.

## Findings

**F1 [blocker / security high] crates/vr-ide/src/team_data.rs:43-95, main.rs:172 — CWE-362: deletes `<state>/team` while running processes still use it**
Data path: start of any new vr-ide → `run(state)` → `fsx::drain(<state>/team)`. No team lock, no process scan.
Scenario: an older vr-ide window keeps running after the upgrade (D-WS2-25 sends only new launches to the new binary). In that version every local claude tab ran with `--plugin-dir <state>/team/snap/<commit>` (P4-2a), and a team run also used `team/run`, `team/logs` and `team/monitor`. The user opens a second window (or runs `scripts/bench-startup.sh`, which uses the real state folder). The new window drains the snapshot under those running sessions, so their skills, hooks and scripts disappear partway through. This team run is an example: `TEAM_BIN` points at `<state>/team/snap/facf5ed…`. The removed code avoided this on purpose: SEC-T7 took the exclusive `team/.lock` and scanned `/proc` for `--plugin-dir`, and the janitor's step (c) did the same.
Fix: before draining, take `flock(<state>/team/.lock, LOCK_EX|LOCK_NB)` and run `cleanup::procscan::scan(…).uses(&state.join("team"))`. The existing scanner covers cwd, argv, open files and mapped files. If the lock is busy, the folder is in use, or the scan is incomplete: skip, write no marker, show no warning, and retry at the next start. Run the scan and the drain on a detached thread, as `cleanup_at_start` did, so start-up never waits on `/proc`. Add a test where a live child holds a cwd or argument in `team/snap/x`, and assert that nothing is removed and no marker is written.

**F2 [major] team_data.rs:91, test `runs_once` (:181) — the marker ends the clean-up while an older vr-ide can still write the folder**
Scenario: the new window removes everything and writes `team-data-removed`. The still-running older window then writes `team/runs/…`, `team/monitor/monitor.json` and `ai-run-log/events.jsonl` again. Every later start returns `Done`, so this data stays for good. That breaks D-WS2-47's "xoá hết". The test assumes a later `team` folder is "someone else's", but only an older vr-ide writes these names.
Fix: write the marker only when the F1 scan found no process using the folder and no other vr-ide process of an older binary is alive. The other option is to drop the marker and run the guarded removal at every start. Rewrite `runs_once` to match.

**F3 [major] crates/vr-ide/src/slash_tests.rs:100, :183, :1500-1518 (file not touched by the commit) — `/team` is still asserted (AC-1)**
`registry_has_the_phase_1_commands_once` expects `"team"` once in `SLASH_COMMANDS`. `slash_lists_matching_commands_with_arguments_and_descriptions` expects `/team [@account]` among the `te` matches. `team_completion_lists_its_words` expects `/team bo`+Tab to complete to `/team board`. The command and its completion were removed, so all three fail at the gate.
Fix: remove `"team"` from the list, change the expected matches to `["/term right", "/term bottom"]`, and delete `team_completion_lists_its_words`.

**F4 [major] .ai-dev-team/workspace/04_dev_FT-RMTEAM.md:3, :86-188 — rule table not finished**
Status still says "BLOCKED: hand-off… does not compile". The table is developer 1's: BASE-13 and BASE-20 are marked `n-a, rule subject not exercised` on a data-deletion task, and AC-1 is `pass` although F3 exists. Developer 3's item 7c ("finish the table, run notes-table") is still open.
Fix: complete the table with real evidence and update the status line.

**F5 [minor] team_data.rs:82-86 — two new windows starting at once**
The second drain hits ENOENT on a folder the first one has already removed. It returns `Failed` and shows "not all removed", although everything is gone.
Fix: after `Failed`, check `symlink_metadata(path)` again and count `NotFound` as removed.

**F6 [minor, uncertain] ai/spawn.rs:357-361, ai/mod.rs start_program — retired team variables now pass through to claude**
`AI_DEV_TEAM_WORKER`, `VR_TEAM_OVERRIDES` and `AI_DEV_TEAM_NATIVE` are no longer stripped. A vr-ide started from an older worker's shell passes them to plain claude sessions. Whether this matters depends on whether the plugin still reads them.
Fix: keep removing these three names as retired variables, the same way `RETIRED_HOOK_FLAGS` is handled.

## Checked, no finding
- `REMOVED` names only `team` and `ai-run-log`. Paths are joined only to the state folder. Links are refused (`symlink_metadata`), and the drain checks identity, uid, device and mount. The marker uses `O_NOFOLLOW|create_new|0600` and is written only when nothing failed. There is one notice, and a failure retries at the next start. Tests cover each of these, except for F1 and F2.
- Ordinary claude settings: `prepare_claude_granted(state, exe, roots)` writes the same body as the old `Kind::Ordinary` path did (`allow=[]`, `plugins_off=[]`, no deny). Plugin-tab sessions now drop `--plugin-dir` and `enabledPlugins`, which D-WS2-47 intends.
- Session files with `[view]` / `kind` / `run` still load: `Session` and `AiSession` have no `deny_unknown_fields`, and the fields are not written back.
- `carry_disk_floor` and `RETIRED_SETTINGS` behave as the D-WS2-49 tests describe.
- remote_guard: only exemptions were removed. The alarms and waits are stricter, and no assertion was weakened.
- switch.rs: the `move_on`/`run` paths keep the codex "new conversation" notice.
- README "Dev team" section is accurate. Docs and keymap greps are clean. USER-21: 0 hits on the added lines.

## Files read
- read: crates/vr-ide/src/team_data.rs, main.rs, cli.rs (diff), ai/usage.rs (diff), ai/spawn.rs (diff), ai/switch.rs (diff), ai/mod.rs (start_program/usage_files diff), ai/restore.rs (added lines), session.rs, session_tests.rs, cleanup/janitor.rs (diff), cleanup/fsx.rs (drain), cleanup/procscan.rs (API), commands/completion.rs, commands/slash.rs (diff), ui/status_bar.rs, ui/ai_view.rs (diff), tests/remote_guard.rs (diff), vr-config settings.rs / cleanup.rs / defaults/settings.toml (diff), i18n `[team_data]`, README Dev team section, CLAUDE.md, 04_dev_FT-RMTEAM.md, slash_tests.rs (unchanged, leftover lines)
- skipped — deletions (orch/**, ai team files, ui/orch_*, vr-git-write, docs/team.md, snapshots); Cargo.lock; capabilities.md; i18n bulk key removals (checked by grep only); remaining test-only diffs (ai_switch_tests, place_*, remote_ai_tests, janitor_tests, dialog_tests) checked by grep only

## Rule check FT-RMTEAM
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | fail | F3: slash_tests.rs still asserts `/team` |
| AC-2 | pass | README:1315-1328; grep of docs/README/CLAUDE.md is clean |
| AC-3 | fail | scope, no-follow, marker and notice are correct; F1 deletes folders in use, F2 marker |
| AC-4 | n-o | no cargo for reviewers; F3 predicts 3 test failures at the gate |
| BASE-13 | pass | exactly `<state>/team` and `<state>/ai-run-log`; accounts and siblings kept (test :161) |
| BASE-16 | pass | reuses `fsx::drain`; F1's fix should reuse `procscan::scan` |
| BASE-20 | fail | removal leaves the F3 references; notes mark it n-a |
| USER-4 | pass | nothing outside vr-ide's state folder is touched |
| USER-13 | pass | removal and retry are decided by code |
| USER-21 | pass | added lines vs `local.md` private terms: 0 hits |

CHANGES_REQUESTED

## Round 1 (commit 6009c19; dd8b80b skimmed)

### Earlier findings
- F1 fixed. The team lock is now taken exclusive and non-blocking, using the same file and mode as the old `TeamLock`, so it conflicts with the old shared lock. `/proc` is scanned only while that lock is held. Detection of `--plugin-dir <abs>` (separate argument) and `--plugin-dir=<abs>` was checked against `procscan::arg_path` and `cmdlines`. A busy lock, a folder in use, or an incomplete scan leads to `Kept`, which removes nothing. The work runs on the `vr-team-data` thread, and `tick` (event_loop.rs:320) shows the notice once through `take()`. Tests use a live child for both the cwd case and the argv case.
- F2 fixed. There is no marker any more. `/proc` is read only when a folder exists (the test's scanner panics otherwise). The old marker file is removed.
- F3 fixed. The 3 slash tests were updated. The two snapshot changes are expected: the palette's detail area was as tall as the longest description, which was `/team`'s, so the box is now one row shorter and shows the calendar row behind it.
- F4 fixed. The status line and the rule table were rewritten with evidence.
- F5 fixed (team_data.rs:172). If a drain fails and the folder then reports `NotFound`, it counts as gone.
- F6 fixed. `RETIRED_TEAM_VARS` is part of `internal_vars`, and every caller strips it: `start_program` (covers new sessions, restart, switch and restore), account creation (ai/mod.rs:1876), login.rs:158 and remote/connect.rs:235. Remote sessions are unaffected because `wire_env` passes only an allowlist (`COLORTERM`, `LANG`, `LC_*`).
- dd8b80b: compile and clippy fixes only; it removes test helpers that nothing used. No finding.

### New findings

**R1-1 [blocker / security medium] team_data.rs:131-178 — CWE-362: the lock file is unlinked part-way through the drain, which reopens the race F1 closed**
The lock is `team/.lock`, inside the folder being drained. `fsx::drain` lists the root's names once and unlinks `.lock` whenever it reaches that name, which can be early. It lists each sub-folder only when it enters it (fsx.rs:637-690).
Scenario: an older window starts a claude tab while the drain is running. This needs no user action: an account auto-switch or a root-change restart is enough. The older code's `export_checked` opens `team` and calls `openat(".lock", O_CREAT)`. This creates a new inode, so the shared lock is granted at once. It then writes `snap/<commit>` into the folder that is being drained. Two outcomes are possible:
- If the drain enters `snap` after that, it deletes the fresh export after the older window has verified it, and the older window's claude starts with missing plugin files.
- If not, removing `snap` or `team` fails with ENOTEMPTY, which gives a `Failed` warning and leaves a half-removed folder.
The window lasts from the unlink of `.lock` to the end of the drain. No stress test covers it.
Fix: while holding the lock, move `team` aside in one step (`fsx::aside` / `renameat` into the state folder, e.g. `.team-removed-<pid>-<n>`), then drain that aside folder and keep the lock fd until the drain ends. `fsx::drain` is documented for exactly this case ("the folder that was moved aside").
- An older launcher that opens `team` after the rename gets a new folder of its own, which a later start removes once it is unused.
- An older launcher that opened the old `team` before the rename waits on the held inode and gets Busy after its 2 s.
Also include the aside-name pattern in the next start's removal, so that a folder left behind by a quit mid-drain is still removed. Add a test in which a writer creates `team/snap/new` with its own `.lock` after the lock is taken: the new folder must survive, and the run must end `Removed` or `Kept`, not `Failed`.

**R1-2 [minor] team_data.rs:151-156, README:1322-1327 — a scan that is never complete keeps the data forever, with no notice**
If one of the user's processes can never be read at any start (a kernel-marked process whose argv proves nothing, D149), or `/proc` cannot be listed at all, the old data is never removed and only `tracing::info` records it. The README only names "something uses them" as the reason the data stays. The cost of each option is small; the user decides between them:
- (a) add the incomplete-scan case to the README;
- (b) show one info notice per start when the scan is incomplete.

### Checked, no finding
- TOCTOU: open with `O_NOFOLLOW|O_DIRECTORY`, then a dev/ino check against `symlink_metadata`, then `openat` on that fd. The lock must be a regular file owned by this uid. The drain checks root dev/ino again and checks the mount and owner of each folder.
- Own-lock filter: only this process's own lock path is dropped from `paths`.
- The lock file left behind after `Kept` is harmless, because the older versions create it too.
- `start()` never blocks start-up. If the app quits mid-drain, the rest is removed at the next start. A disconnected channel shows no notice.

### Files read (round 1)
- read: `git show 6009c19`: team_data.rs (full), main.rs, app.rs, event_loop.rs, ai/spawn.rs, slash_tests.rs, both slash snapshots, README. Also the notes `## Fix round 1`, `### New states (round 1)`, `### Self-review` and the rule table; `git show dd8b80b -- crates`; procscan.rs (`InUse::uses`, `scan`, `arg_path`); fsx.rs (drain traversal); vr-remote pty.rs `env_allowed`; `internal_vars` callers; d9359b8 `TeamLock` and `plugin_src::export_checked`
- skipped: capabilities.md (one line); 04_dev_GATE-FIX-1.md (notes only)

## Rule check FT-RMTEAM (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | `/team` is gone from slash_tests; snapshots updated as expected |
| AC-2 | pass | README:1322-1330 matches round-1 behaviour (R1-2: the incomplete-scan case is not mentioned) |
| AC-3 | fail | lock, scan, no marker, link refusal and F5 are correct; R1-1: the lock file is unlinked mid-drain, so a concurrent older launch can be drained |
| AC-4 | n-o | gate running on 6009c19 (qc); the notes report check, clippy and team_data+slash_tests 87/0 |
| BASE-13 | pass | scope is exactly `<state>/team` and `<state>/ai-run-log`; tests use tempdirs only |
| BASE-16 | pass | reuses `procscan::scan`, `fsx::drain`, and the old lock file and mode |
| BASE-20 | pass | marker, `notify` call and `/team` tests removed; grep clean |
| USER-4 | pass | nothing outside vr-ide's state folder is touched |
| USER-13 | pass | lock, scan, retry and notice are decided by code |
| USER-21 | pass | round-1 added lines vs private terms: 0 hits |

CHANGES_REQUESTED

## Round 2 (fresh reviewer)
Commit 21d03d2: team_data.rs (whole file), README "Dev team" paragraph. Tools available: Read, Bash (read-only git/grep), Write, Skill, SendMessage, SubagentHandback.

### Earlier findings
- R1-1 fixed. Order is lock (`team/.lock` exclusive, non-blocking, dir fd dev/ino checked) → `/proc` scan (own lock fd filtered) → `renameat2(RENAME_NOREPLACE)` of each folder to `<name>.removing-<pid>-<16hex>` inside the state folder (dir opened `O_DIRECTORY|O_NOFOLLOW`) → dev/ino of the moved entry compared with the one checked → `fsx::drain` of the aside, lock fd held until every drain ends (:249-313). An older launcher (d9359b8 `export_checked`: `open_team` then `TeamLock::shared` with a 2 s wait, lock held until claude is spawned) that opens `team` after the rename gets a new folder that nothing here enters; one already waiting on the old lock inode gets `Busy` or an ENOENT on the deleted folder: a visible launch error, no silent loss. Already-running `--plugin-dir` sessions keep everything (`Kept` before any rename).
- R1-2 fixed per D-WS2-51 (README only); README text matches the code (incomplete scan keeps silently, rename aside, leftover removed later).

### New findings
**R2-1 [minor] team_data.rs:251-258, :337-343 — two new windows at once: the second reports "not all removed" although everything goes**
Scenario: window B lists `team` (:235) just before window A renames it; B's `lock_team` then opens `team.path` → ENOENT → `Locked::Failed` → `Outcome::Failed` → warning notice. B can also list A's in-progress aside as a leftover (:226) and drain it without a lock alongside A, which can end in another spurious `Failed` (or `Kept`, if B's scan still sees A's lock fd under the aside). Same class as F5; no data at risk.
Fix: in `lock_team`, map ENOENT on the folder open to "gone" (drop `team` from `present`, go on); for a `team.removing-*` leftover, flock its `.lock` exclusive non-blocking when it exists and treat Busy as `Kept` (see R2-3).

**R2-2 [low] team_data.rs:171-178 — a mismatched move is left aside, not put back**
Scenario (needs R2-3's stall plus a second new window and an older launch): B holds a lock that lives in A's aside, an older window has made a new `team` and started claude with `--plugin-dir <state>/team/snap/X`, B renames that new `team` → dev/ino mismatch → `Failed`, but the folder stays renamed. The claude's path no longer exists, and a later start drains the aside as a leftover: its user names `team/…`, not the aside, so the scan does not see it.
Fix: on mismatch, rename the entry back to `p.name` with `RENAME_NOREPLACE` before returning the error.

**R2-3 [low] team_data.rs:283-285 — the documented residual is narrow (confirmed)**
It needs an older launcher to stall between two consecutive syscalls (`open_team` and `openat(".lock")` in `export_checked`) for the whole scan, rename and part of the drain. Its export then goes into the aside, while the claude it starts names `team/snap/X`, which no longer exists. So the tab is broken by the rename whatever the drain does. Leftover asides are drained with no lock at all. Optional hardening (shared with R2-1): take the aside's own `.lock` exclusive when it exists.

**R2-4 [minor] team_data.rs tests — the move's own guards are not asserted**
No test hits the dev/ino mismatch in `move_aside` (:173) or the EEXIST retry and the no-NOREPLACE fallback (:153-166). The writer test proves the rename comes before the drain and that the new folder survives.
Fix: a unit test calling `move_aside` with a `Present` whose `ino` is wrong (expects `Err`, plus the folder back under its name once R2-2 is done); make the name source injectable so a test can pre-create the first candidate and assert the retry.

### Checked, no finding
- No replace: NOREPLACE; the fallback stats the candidate first and fails on any existing entry; 4 fresh names. Aside names live only in vr-ide's own state folder; `checked` refuses links, non-folders and entries of another uid, both for `team`/`ai-run-log` and for leftovers. The prefix match is exact (`team.removing`, `teamwork.removing-1-1` are kept, test :796).
- The scan for a leftover aside: `/proc` cwd, fd and map links show the renamed path, so `uses(<aside>)` (component-wise `starts_with`, plus a cmdline match bounded by `/`) sees a process working under it. Every present folder must be unused, otherwise nothing is renamed (all-or-nothing).
- `ai-run-log` takes no lock, but the old team run that writes it always holds a `--plugin-dir` claude, so `team` in use keeps both.
- `start` runs on the `vr-team-data` thread (main.rs:172); `tick` (event_loop.rs:320) `take()`s the answer once; `Kept` is only logged; tests :927.
- Scope: only `state.join("team"|"ai-run-log"|aside)`; accounts/siblings test :541; 4 link tests + linked aside test :830.

### Files read (round 2)
- read: `git show 21d03d2` (team_data.rs, README.md); team_data.rs at 21d03d2 in full; procscan.rs `uses`/`names`/`arg_path`; d9359b8 `ai/team.rs` TeamLock and `plugin_src.rs` `Snapshot`/`export_checked`; notes `## Fix round 2`; D-WS2-47, D-WS2-51
- skipped: capabilities.md (one line), 04_dev_FT-RMTEAM.md rule table beyond the rows below, ai_switch_tests.rs (one blank line)

## Rule check FT-RMTEAM (round 2)
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | lock → scan → NOREPLACE rename → dev/ino → drain (:249-313); new `team` from an older window survives (test :752); leftovers under the same checks (:796, :816, :830); R2-1/R2-2/R2-3 are minor/low |
| BASE-13 | pass | only `<state>/team`, `<state>/ai-run-log` and their `.removing-` asides; tests use tempdirs |
| BASE-16 | pass | reuses `procscan::scan`/`uses`, `fsx::drain`/`euid`, the old lock file/mode; own rename instead of `fsx::aside` is justified (that one enrolls the folder in Disk Cleanup's trash list, drained without the in-use check) |
| BASE-20 | pass | README paragraph and capabilities line updated; no leftover reference to the round-1 flow |
| USER-4 | pass | nothing outside vr-ide's state folder is touched |
| USER-13 | pass | lock, scan, rename, retry and notice are all decided by code |
| USER-21 | pass | added lines of 21d03d2 (README, crates) vs local.md private terms: 0 hits |

APPROVED
