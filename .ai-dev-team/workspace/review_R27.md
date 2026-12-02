# Review R27 (git views from the server)

Tools: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
git.rs (diff + surrounding shutdown/discover/status paths), i18n/en.toml read, i18n/vi.toml read, lib.rs read, remote_git_tests.rs skipped (tests; behavior judged via notes + 7/7 green run).

## Findings
No blocker or major.

[minor] crates/vr-ide/src/git.rs:665 — M6 wiring untested
Scenario: parent label for a remote root uses `home_relative_to(.., Some(server home))`; replacing it with the local HOME stays green because the testkit server home equals local HOME. Only `home_relative_to` itself is unit-tested.
Fix: set a distinct server home in a test (HostInfo.home override) or accept as a known gap.

[minor] crates/vr-ide/src/git.rs:200s (sync_place no_git, hello `git: None`) — untested trigger
Scenario: it shares `notice_no_git` with the tested discovery trigger, 3 lines; a regression (e.g. wrong field inversion `is_none()`) would not be caught.
Fix: build a RemoteFs/App with HostInfo.git = None in a test, or leave as accepted.

[minor] crates/vr-ide/src/git.rs status_label — " · parent repo" English
Scenario: Vietnamese window shows English label. Pre-existing (I2 area), not introduced here; user decides.
Fix: move to i18n catalog in a follow-up.

## Checks
- No local git/watch/stat after remote: git.rs local fs touches are only `Watcher::new` (None arm) and `symlink_metadata` (None arm with server None); `/proc` reads in kill paths act on local threads only. All git (discover, probes, canonicalize via Options.exec, worker, status/blame/diff/log via the repo's exec) go through the server exec. OK.
- Fresh exec per discovery: `(server.exec)()` in each spawn_discovery; `kill_discoveries` calls exec.shutdown() on unfinished remote discoveries; shutdown() runs in sync_place first. OK.
- Watches: `s.fs.watcher(tx)` for remote; unborn `.git` uses the server probe. OK.
- Sanitizing: branch/detached (425, 1468), blame author/summary (1383, 1712), watcher error (875, 950), parent label (765), host (559, 590, cut 64). OK.
- Notice once: `no_git_noticed` flag in notice_no_git, both triggers. OK.
- `// place: guarded` lines (877 Watcher::new in `None =>` arm, 907 symlink_metadata in `None if server.is_some()`-excluded arm): both truly local-only. Honest.
- Local windows: sync_place returns early when `app.remote()` is None; `opts.exec` unset; local watcher/stat unchanged; `no_git` handling only with server set. Unchanged.
- Targeted run `cargo test -p vr-ide -- remote_git`: green (7 passed).

## Rule check R27
| Rule | Result | Note |
|---|---|---|
| AC-R12 | pass | server branch/ahead-behind/blame, no-git notice once; mutations M1-M5 red |
| SEC-R10 | pass | all server text sanitized, host capped |
| BASE-2 | pass | uses plan seams, no vr-git/vr-remote change |
| BASE-16 | pass | reuses sanitize, cut, git_exec, WorkspaceFs::watcher |

APPROVED

## Quick pass re-check
Diff in worktree r27q (remote_git_tests.rs, vr-remote testkit.rs) read.
- Testkit hook: `remote_with_info` is inside `pub mod testkit`, which is `#[cfg(feature = "testkit")]`; test-only. `remote_with` delegates with a no-op edit; the body is otherwise the same, and `Remote::start` is exactly `Session::start` + `Remote::new`, so existing behavior is unchanged.
- The three new tests cover the earlier minors (hello `git: None` once, parent label on a server home distinct from local HOME, hostile blame author/summary). No production code changed.
No new findings.

APPROVED
