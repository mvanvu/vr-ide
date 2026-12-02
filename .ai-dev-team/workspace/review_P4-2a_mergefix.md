# Review P4-2a merge fix (round 2), commit 6235bf1

Verdict: **APPROVED** (no blocker or major finding; 3 minor findings, the third recommended before merge)

## Files read
- crates/vr-ide/src/i18n/en.toml: read
- crates/vr-ide/src/i18n/vi.toml: read
- crates/vr-ide/tests/remote_guard.rs: read (whole diff, plus the Sweep, spy script, spawned/on_server, overlap, the home and session sweeps)
- Followed: crates/vr-ide/src/ai/team_start.rs:284-375 (needs_check, both plugin_source, plugin_tick, start_cleanup), crates/vr-ide/src/i18n_tests.rs:233-250
- Evidence: 04_dev_P4-2a.md "Merge fix (round 2)", qa-artifacts/P4-2a/merge-fix/{red.sh, red2.sh, red.log, red2.log, red3.log, guard-test2-red.log}

## Answers to the brief
1. **Guard allowance.** The exemption reads the real app state (`!app.is_remote()`, remote_guard.rs:1008), not a step label. It needs all three conditions: the window is local, the program is `git`, and the cwd is inside the canonical `<state>/team`. Every step that stays remote still raises the alarm. The self-test rows show it: remote git in the plugin dir is reported, local git elsewhere is reported. The value is read once, at the end of the step, not when each spawn starts. That gap is Finding 1. `team` in `OWN_STATE` is Finding 2.
2. **Red proofs.** Mutation A: red2.log stayed green because the state folder was 0775 and plugin_src refused the download. After the 0700 change, red3.log turned red ("a remote window downloaded: [git ... clone ... no-plugin ...]"), and the file was restored and checked with `cmp`. That shows the new test catches a remote-window download on the production (`cfg(not(test))`) build. Mutation B (red.log): the per-line assertion fails on the default repository URL. Both proofs are sound.
3. **BASE-45.** The session test is not in the diff. The only `-` lines in remote_guard.rs are the two `if self.m.on_server(..)` conditions, which gained `|| own_plugin_git`. No assertion was removed or loosened.
4. **Spy interleaving.** The explanation is plausible. See Finding 3.
5. **i18n.** The removal is safe. No source outside the .toml files names the 5 keys. `every_english_entry_is_used` scans keys statically, and the only lookups by name are `cmd.*` and `slash.*`.
6. `git show 6235bf1 | grep -nE '\|\| true|&& false'` printed nothing (exit 1).

## Findings
1. [minor] crates/vr-ide/tests/remote_guard.rs:1008: `local` is sampled once at the end of the step and applied to every spawn of that step.
   Scenario: a step starts remote and is made local before it ends (`remote.disconnect` in `sweep_commands`). A `git` the window started in `<state>/team` while it was still remote then passes with no alarm. In the same way, in `remote_guard_only_a_local_window_downloads_the_plugin`, a remote download that lands more than ANSWER late, during the local step, is counted as a local download and is exempt. The practical risk is low, because every step that stays remote still raises the alarm and the dedicated test covers the plain remote case.
   Fix: in the SETTLE loop of `step_in`, after each `pump` while `app.is_remote()`, record `remote_upto = m.spawned().len()`. Exempt only spy lines with an index at or above `remote_upto`. In the new test, also assert that no `<state>/team` git is in the spy log just before the local window is made.
2. [minor] crates/vr-ide/tests/remote_guard.rs:82 (applied in `overlap`, ~:836): `team` is exempt as a top-level name in both own folders (config and state), for every step, remote ones included.
   Scenario: in Layout::Home, a remote window's write meant for the server, such as a new file `~/.local/state/vr-ide/team/x` or `~/.config/vr-ide/team/x`, lands on the local disk. The server holds no such path, so the second loop cannot see it either, and nothing is reported. Remote-window git downloads stay covered by the spawn check, so the remaining exposure is non-git writes.
   Fix: exempt `team` only under the state folder, and only for names created while the window was local. Otherwise, at least restrict the exemption to `d == state`.
3. [minor, recommended before merge] crates/vr-ide/tests/remote_guard.rs:433: the spy writes one log line through 2+N separate `printf` calls, and `>>` appends each one as its own `write(2)`.
   Scenario: two spies start at once (the terminal and the AI session of one step). The writes interleave: A "cwdA\tprog", B "cwdB\tprog2", B "\n", A "\n". The log then holds "cwdA\tprogcwdB\tprog2" plus an empty line. That empty line is exactly the "started a local program:  (in )" seen in final3.log. B's spawn is merged into A's line and judged by A's cwd. Because both cwd fragments always come before the first newline, a fragment line without a tab always remains and raises an alarm, so the failure is fail-closed. But the alarm names nothing, which invites dismissing a real spawn as "the known flake".
   Fix: build the line first and write it with one call. For example, `l="$(pwd -P)	${0##*/}"; for a in "$@"; do l="$l $a"; done; printf '%s\n' "$l" >> log`, which is one write below PIPE_BUF. The `remote_guard` binary needs no other change.

## Rule check P4-2a (merge fix round 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = the 3 files listed; production code untouched |
| BASE-3 | pass | red3.log (mutation A), red.log (mutation B), guard-test2-red.log (OWN_STATE) |
| BASE-20 | pass | removed keys have no use (grep above) |
| BASE-45 | pass | no assertion removed or loosened; session test unchanged |
| BASE-51 | pass | red.sh/red2.sh copy to *.keep, cp back, cmp printed "restored" |
| USER-13 | pass | the exemption is decided by code from `app.is_remote()`, the program name and the cwd; no model or label involved |
| D125 | pass | no account, credential or state store read by the reviewer; test settings keep the default repo out |
