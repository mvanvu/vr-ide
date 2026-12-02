# Review R29a — remote title, status-bar link states, supervisor events, deleted-on-server wording

Verdict: APPROVED (0 blocker, 0 major, 3 minor)

Scope: `git -C .claude/worktrees/r29a diff master...HEAD` (964dcb2 + merge 230ef2f). Tools used: Read, Bash (git diff/grep, cargo test), Skill.

Merge/test check: `CARGO_TARGET_DIR=<wt>/target-rev cargo test -p vr-ide --lib -- remote_lifecycle status_bar remote_connect place` on the merged tree (230ef2f) → `test result: ok. 196 passed; 0 failed`. The merge builds clean; target-rev was deleted afterwards.

## Findings

1. [minor] `.ai-dev-team/workspace/qa-artifacts/R29a/tui_r29a.py:132-135` — the harness still continues when the picker never shows.
   Scenario: the picker check only prints `picker: False` after 40 s and then types the folder path, presses Enter and Ctrl+O anyway. The discarded vi run failed exactly this way (the wait string was English only) and opened a folder outside the temp tree. The vi wait string is fixed now, but any other delay (slow build, a changed picker title, a load-timing change) repeats it: the IDE opens whatever folder the picker shows, read-only, outside `/tmp/r29a-tui`.
   Fix: `if not waitfor(...): snap("01_no_picker"); os.kill(pid, signal.SIGHUP); sys.exit(1)`. Also check that the picker's path field shows `{base}/home/proj` before Enter, and do the same for the `remote:` check. It costs about 4 lines.

2. [minor] `crates/vr-ide/src/remote/mod.rs:742` — shutdown drops the supervisor without waiting for its thread.
   Scenario: Ctrl+Q while a reconnect launch is running (Reconnecting n, `SshConnector::launch` has an ssh child). `Drop for Supervisor` only sets stop, and the app then exits. The worker thread is killed at process exit before its cancel path kills and reaps the launch's ssh child. Usually this is harmless because `close_now` sends `-O exit` and the mux client ends with the master. With the user's own ControlPath (not closed), a half-started `ssh … helper` can outlive vr-ide for a short time. Marked uncertain: it depends on the launch's kill-on-cancel timing.
   Fix: call `life.supervisor.take().map(Supervisor::stop)` in shutdown (launch cancels "soon after stop"). Or join with the same `CLOSE_WAIT` bound the master close uses.

3. [minor] `crates/vr-ide/src/remote_lifecycle_tests.rs:443-452` — the reconnect test passes only because two notices have the same text.
   Scenario: the test drops the first `Life` and attaches a second one. The new `Life` starts with `down=false`, so `Reconnecting{1}` posts a second "connection … lost" notice. The "no stale drop notice" assertion then passes only because `say` removes every notice with equal text. If the old Life's `said` were lost (the real case a re-attach would hit), a stale "lost" warning would stay, and this test cannot catch that. Production code attaches once per window (`become_remote` refuses a second time), so users are not affected.
   Fix: start the test supervisor in the first `attach_with` (start it with a `Hold { free: 0 }` clock and then release it), or assert that the notice count is exactly 1 before the reconnect.

## Checked, no finding
- Supervisor lifetime: started once per window, in `take_place` after `become_remote` succeeded. A second start cannot happen because `become_remote` returns `AlreadyRemote` and a remote window stays remote until exit. Reconnects stay inside the supervisor, and a workspace switch inside a remote window does not re-attach. Shutdown drops it before closing the master. The old subscriber unsubscribes when its receiver goes (`retain` on a failed send).
- Validated data only: the segment, notices and deleted question use `shown_target`/`target_text`, which come from `remote_target()` (the connect's validator) and go through `sanitize`. The title tag uses the same target with control characters filtered. `FailReason::Version.server` is a `u16`, `Connect(e)` text is sanitized, and `Protocol` details are not shown. The helper's host name is never read (the `evil-host` assertion).
- FilesChanged → `place_jobs::files_changed`: only open docs, one sanitized notice, re-check per open file. The list is bounded by the open tabs, and the supervisor emits it once per reconnect.
- busy: `place_jobs::pending` (queued and running) keeps polling at 16 ms only while jobs exist, and every job has a call deadline.
- i18n: all 36 `[rlife]` keys exist in en and vi. Placeholders match.
- Snapshots: 120x40 and 80x24 in en and vi, connected and reconnecting. The tiers shrink to `SSH: đang kết nối lại (1)` at 80 cols and keep the file name. No clipping.
- Deleted question: Keep is the default (index 2), and the buttons are unchanged and match the text.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/commands/file.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/remote/connect.rs | read |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-ide/src/remote/mod.rs | read |
| crates/vr-ide/src/remote_lifecycle_tests.rs | read (key tests: reconnect, busy, connect/shutdown, helpers) |
| crates/vr-ide/src/ui/status_bar.rs | read |
| snapshots (8) | read, 4 bottom rows checked; generated |
| qa-artifacts/R29a/setup.sh, tui_r29a.py, logs | read |

Followed: vr-remote supervisor.rs (start/halt/run/adopt), remote.rs set_state, session.rs end, place.rs become_remote, app_workspace.rs switch_workspace, place_jobs.rs pending/files_changed/shown, event_loop.rs poll_interval.

## Rule check R29a
| Rule | Result | Note |
|---|---|---|
| REAL | pass | real Supervisor with test connectors. Real --tui logs show the segment states and the title |
| EASE | pass | 3 tiers, one current link notice, Keep is the default |
| AC-R5 | pass | title `vr-ide — [SSH: bob@h] /home/bob/proj` (test + tui), segment `SSH: host` |
| AC-R13 | pass | reconnecting(n), login needed, failed shown. Retry is deferred to R29b (in the notes) |
| AC-R14 | pass | test: a.txt reloaded, b.txt marked changed, one notice |
| AC-R8 (deleted wording) | pass | dialog and status flag name the target |
| SEC-R8 | pass | no local fs/process call added in the diff |
| SEC-R10 / SEC-R21 | pass | every server-named string is sanitized or a validated target |
| SEC-R17 | pass | the connector reuses the connect's endpoint, master and options |
| USER-2 | pass | code in English, vi catalog complete |
| BASE-3/51 | pass | red proof in the notes (11 failed) |
| BASE-10/25 | pass | guard output in the notes |
| BASE-16 | pass | reuses Supervisor, files_changed, error_text |
