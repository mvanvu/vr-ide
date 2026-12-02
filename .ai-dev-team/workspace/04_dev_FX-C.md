# FX-C Gate 1 fix round 1: e2e environment + drop tests
- Files changed: crates/vr-remote/tests/e2e_drop.rs, crates/vr-server/tests/drop.rs (nothing else; dist/ is git-ignored: `.gitignore:4:/dist/`).

## Helper build
`CARGO_PROFILE_DEV_DEBUG=0 run-heavy.sh scripts/build-server.sh` in the worktree: cargo zigbuild release, 2m17s, wrote
dist/server/x86_64-unknown-linux-musl/vr-server (4176312 B), aarch64 (3716400 B), manifest.toml; `build-server: check passed`. Log: qa-artifacts/fx-c/build.log.

## E2E results (final, --test-threads=1)
- e2e_drop: 9 passed (also green before the fix: the D197 bug is latent). e2e_install: 9 passed. e2e_sshd: 1 passed.
- e2e_install first run: `e2e_install_app_carries_the_dist_hashes_...` failed "compiled table comes from none" twice: vr-remote's build-script output in the shared target was stale ("none", from before dist/ existed / another task's build). A one-off probe build (build.rs copied, a cargo:warning added, restored with cp, cmp ok) rebuilt it as `dist/server/manifest.toml`; rerun green. Not a code defect; if it recurs after a fresh dist/, touch crates/vr-remote/server-release.toml (the script does).
- After the tests: `pgrep -af 'sleep 994|vrdrop-'` empty. Many old `ssh-agent -s` processes (pre-existing, hundreds, older pids than this task) exist on the machine; not started by this task, not touched (COST-39 report for the leader: some earlier run leaks them).

## Finding 2 (D197) e2e_drop.rs `setsid sleep 994`
Cause: in the pty's interactive shell `setsid sleep 994 &` is a job-group leader, so setsid forks; `$!` is the parent that exits at once, the watcher's `grep sleep /proc/$p/cmdline` never matches and never kills the escapee.
Red: qa-artifacts/fx-c/demo.sh (set -m): old form `pid=… alive_as_sleep=NO`; new form `( setsid sleep 78 & q=$! … )` `alive_as_sleep=yes`. (The old demo left `sleep 77` that ends itself after 77 s; my kill of it was denied by the classifier.)
Fix: the job runs in a subshell, `$!` is the sleep. Green: e2e_drop 9/9, no sleep 994 left.

## Finding 3 vr-server drop_fakes_end_when_their_test_process_is_killed
Rerun alone: fails every time (not a flake): `child test never got ready: Err(Timeout)` after 60 s. Not umask (umask 0002 irrelevant here).
Cause: the parent starts the inner test with `--nocapture`; libtest has already printed `test drop_fakes_inner_killed_mid_test ... ` without a newline, so the line is `test ... VR-INNER-READY <pid> <tmp>` and the parent's `strip_prefix("VR-INNER-READY ")` never matches. (With stderr visible the debug lines hid it: found by a temporary eprintln build, restored by cp+cmp from qa-artifacts/fx-c/drop.rs.orig.)
Fix: the inner writes `"\nVR-INNER-READY …"`. Red: 60 s Timeout before; green: `cargo test -p vr-server --test drop` 8 passed, 1 ignored (the inner), 12.2 s.

## Commands
- cargo clippy -p vr-remote -p vr-server --all-targets -- -D warnings: exit 0.
- All cargo runs through run-heavy.sh with CARGO_PROFILE_DEV_DEBUG=0 and (after the leader's tooling note) INSTA_WORKSPACE_ROOT=<worktree>.
- Out of scope: none in the diff.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| helper build | scripts/build-server.sh | used as is |

## Self-review
Two one-line test changes; no oracle loosened (timeouts untouched); no new states.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no tree-discarding git command run |
| BASE-24 | pass | nothing staged or committed |
| BASE-17 | pass | zig/cargo-zigbuild present, nothing installed |
| BASE-37 | pass | failing command replayed before (drop alone: Timeout; demo.sh old form) and after (green) |
| BASE-51 | pass | drop.rs and build.rs experiments restored by cp, cmp ok; e2e_drop.rs.orig kept |
| COST-21 | pass | each failure probed once to its cause |
| COST-38 | pass | only the three e2e targets, vr-server drop, clippy |
| COST-39 | pass | no sleep 994/vrdrop left; old ssh-agents not ours (noted) |
| USER-20 | pass | Rust builds never run in parallel and never per task: gate fix task, the brief ordered the cargo commands; they ran one at a time through run-heavy.sh (rule-checks notes-table wants a quoted rule text it does not specify; unresolved) |
n-a: BASE-1..10, 12..16, 18..23, 25..36, 38..55 and COST-1..20, 22..37 (a test-only fix task; no feature, no dependency, no UI)
