# Review P4-2a merge fix (round 3), commit 74bd5aa

Verdict: **APPROVED** (no blocker or major finding). The 3 round-2 minors are fixed. One minor finding remains: a narrow timing gap at the moment the window turns from remote to local. The spy's one-write claim also has a size limit (see the note below).

## Files read
- crates/vr-ide/tests/remote_guard.rs: read (whole 74bd5aa diff; followed `spawned`, `program_name`, `alarms`, `overlap`, `step_in`, `children_at`, `alarm`/`alarm_local`, `plugin_git`)
- Followed: crates/vr-ide/src/place.rs:139-186, the `become_local` callers (remote/lifecycle.rs:673, through commands/remote.rs:32 and commands/dialog.rs:281)
- Evidence: 04_dev_P4-2a.md "Merge fix (round 3)", qa-artifacts/P4-2a/merge-fix3/{one.sh, red1-3.log, guard1/2.log, guard.log, remote_guard.rs.keep}

## Answers to the brief
1. **Per-spawn index.** A spy line is exempt only when its index is at or above the last remote sample and the step ends local. Spawns that a remote window made and logged before a sample are reported. The "turned local" row proves this (red1.log: mutation, then `[] []`). A remote spawn is still exempt in two cases, both covered by Finding 1:
   - its line is logged after the post-act sample;
   - it is still alive at the end of the step and goes through `plugin_child`.
   Today only an act turns a window local (`become_local` is reached only from `remote.disconnect` and from a dialog answer). So the gap is a timing race, not a path that is open every time.
2. **Team names.** `own_team` requires `d == state` and a path under `<state>/team`. Config is never exempt, and the "team in config" row (a local window) proves it. A name seen at any remote sample goes into `team_remote` and is never accepted later. A name first written after the last remote sample of a step that ends remote is checked at the next step's `leftovers()`. At that point `local_from` is still `None`, so the name is reported. The residual gap is the same race as in item 1: a background write landing after the post-act sample of an act that ends local.
3. **Spy writes.** Measured with strace on dash (/bin/sh): `printf '%s\n' "$l" >> log` makes one `write(2)` for lines up to about 8 KiB (dash's BUFSIZ buffer). Above that, dash writes the text and then the `"\n"` in a separate call (9202 bytes gave 2 writes). PIPE_BUF does not apply here. My round-2 wording was wrong on that point: what keeps a single write whole is O_APPEND on a regular file (Linux holds the inode lock for the whole write). `remote_guard_spy_lines_stay_whole` (32 spies at once, about 850 bytes each) proves this for normal lines. red3.log shows the old spy failing it. It does not cover lines over 8 KiB. Such a line still tears in a fail-closed way: an empty line plus a merged line. An empty line or a line with no folder parses as cwd `""` and program `""` or `git`. Neither is `on_server` or under the plugin folder, and neither is in `ALLOWED_PROGRAMS`, so it raises the alarm. Both the remote and local rows of the new test assert this.
4. **BASE-45.** The `-` lines narrow the exemptions (`team` removed from `OWN_STATE`; the `local` flag replaced by an index). Only assertions were added. The plugin test only wraps `local_app` in `make_local`. No assertion was loosened.
5. **Red proofs.** There is one mutation per fix: red1 fails at :1896, red2 at :2052, and red3 at :2228 with torn lines. Each log ends with "restored". `remote_guard.rs.keep` is byte-identical to the file at 74bd5aa (`cmp` run by me). guard1 and guard2 both passed 13/13.
6. `git show 74bd5aa | grep -nE '\|\| true|&& false'` printed nothing (exit 1).

## Findings
1. [minor] crates/vr-ide/tests/remote_guard.rs:1043-1046 and :838-843: the remote-to-local turn is sampled without waiting for work still in flight.
   - Scenario: in an act that starts remote, a regression has the window `spawn` (no wait) git in `<state>/team` and then run `remote.disconnect`. The post-act `seen_remote` reads the spy log before the spy child has written its line. That line then lands at an index at or above `remote_upto`, and the step ends local, so `own_plugin_git` exempts it. If the child is still alive at the end of the step, `plugin_child` exempts it too, because it checks only "local now". The same applies to a `<state>/team` name that a remote-window thread writes just after the sample. The dev notes say "counts all its spawns as remote (fail closed)". That holds only for lines already written.
   - Fix: when `was_remote` is true and the act ended local, record the live `children()` PIDs before any `pump`. Wait, bounded by ANSWER, until those PIDs exit, then call `seen_remote`. No pump runs in between, so nothing the local window starts is mixed in.
   - Fix, continued: have `seen_remote` also keep the PIDs it saw, and let `plugin_child` exempt only PIDs never seen while the window was remote.
   - Hardening: apply the same `was_remote || is_remote()` rule after each SETTLE `pump`. A future pump that turns a window local would otherwise leave its remote part unsampled.

Note (no finding): the spy comment "the line is one append" holds below about 8 KiB. A `claude -p <prompt>` spawn (orch/worker.rs:461) could exceed that. The result is a fail-closed alarm with no program name, as in round 2. Optionally, state the limit in the comment.

## Rule check P4-2a (merge fix round 3)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only remote_guard.rs; production code untouched |
| BASE-3 | pass | red1.log (:1896), red2.log (:2052), red3.log (:2228) |
| BASE-45 | pass | only narrowed exemptions and added assertions |
| BASE-51 | pass | "restored" in each red log; .keep == 74bd5aa blob (cmp) |
| USER-13 | pass | exemption decided by code: spy index sampled at `is_remote()`, program, folder, first-seen place of a name |
| D125 | pass | the reviewer read no account, credential or state store |
