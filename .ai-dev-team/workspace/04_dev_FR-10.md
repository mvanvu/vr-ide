# FR-10 Search / file-list root lease bound to one session (SEC-R16)
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/fr10 (branch fr10-task from master bf883cc)
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, Agent (not used), Artifact (not used), SubagentHandback

## Progress
- read: review_R21.md re-check finding 1 + minor 2, 04_dev_R21.md fix round 1, search.rs, fs.rs `Live`, remote.rs `live_session`, git.rs canonicalize (same open/close pair), tests/reconnect.rs harness
- red: testkit seam `search::add_lease_hook` / `LeaseStep` (no behaviour change) + 2 tests in tests/reconnect.rs → both FAILED on the old lease:
  - `reconnect_never_sends_a_search_of_the_old_helper_to_the_new_one` panicked at tests/reconnect.rs:754 `w2's hits listed under s: [ProjectMatch { path: "/tmp/.tmpaeJNIE/s/f.txt", line: 1, ... line_text: "needle" }]`
  - `reconnect_never_closes_a_folder_of_the_new_helper_for_an_old_file_list` panicked at tests/reconnect.rs:727 `the old run closed w2 on the new helper: [... Err(Io { ... InvalidInput, error: Remote(Rpc(BadRequest("unknown root"))) })]`
  (a first red run showed NotConnected because the helper stopped the supervisor before the assert, which drops the served helper; fixed the test so the supervisor lives to the end, then the red above is the right reason)
- green: `RootLease` keeps `remote.session()` taken before its first OpenRoot; OpenRoot, Search/FileList (`open_stream`) and CloseRoot (Drop) all go on it; `open_root`/`close_root` take `&Session`. Same pair fixed in pty.rs (start-folder lease) and git.rs (canonicalize) since the signature change reaches them and they had the same facade-per-call race
- `uid_shift` doc comment moved back onto `uid_shift` (tests/reconnect.rs TestConnector)
- related: `--test search` 18 ok, `--test pty` 16 ok, `--test git` 17 ok, `--test reconnect` 19 ok (one earlier run: `reconnect_through_ssh_into_another_home_reinstalls_once_and_refuses` FAILED once under parallel load, green alone and on the full-file rerun; fake-ssh path, no lease code)
- rustfmt --edition 2024 on the 4 changed files only
- whole crate via run-heavy (`--no-fail-fast`, log qa-artifacts/FR-10/test-vr-remote.log): lib 70, fetch 21, fs_conformance 51, git 17, install 30, pty 16, reconnect 19, search 18, session 50, testkit 6, doc 0 — all ok, `test exit 0` (no load flakes this time)
- guard as written: `cargo fmt --all --check && $TEAM_BIN/run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile ... in 1m 53s`, `guard exit 0` (log qa-artifacts/FR-10/guard.log)
- extra: `cargo clippy -p vr-remote --lib -- -D warnings` (lib without testkit, the no-op seam) → Finished, no warnings

## Files changed (repo-relative)
- `crates/vr-remote/src/search.rs`: `RootLease { session: Result<Session, RemoteError>, .. }` taken once before the first OpenRoot; `open_stream` for Search/FileList; Drop closes on that session only (a lease without a session closes nothing); `open_root`/`close_root` take `&Session`; testkit seam `LeaseStep` + `add_lease_hook` (`#[doc(hidden)]`, hook store and setter `#[cfg(feature = "testkit")]`, release `seam` is an empty fn)
- `crates/vr-remote/src/pty.rs`: why: `open_root`/`close_root` now take a session; the start-folder lease uses the `session` spawn_pty already snapshots (before: OpenRoot/CloseRoot went on the facade, PtyOpen on the snapshot — the same split)
- `crates/vr-remote/src/git.rs`: why: same signature change; canonicalize sends its OpenRoot and CloseRoot on one `remote.session()` (before: two facade calls, a CloseRoot could reach the next helper)
- `crates/vr-remote/tests/reconnect.rs`: helper `hold_a_lease_across_a_reconnect`, `assert_still_open`, 2 tests; `uid_shift` doc comment moved back onto its field

## Tests added
- `reconnect_never_sends_a_search_of_the_old_helper_to_the_new_one`: search of `s` held after its OpenRoot (old helper: w=1, s=2, then w2=3 opened), helper killed, reconnect (new: w=1, w2=2), released → no hits (was: w2's `needle` listed under s), one Error, Done{matches:0}, w2 still usable on the new helper
- `reconnect_never_closes_a_folder_of_the_new_helper_for_an_old_file_list`: file list of `s` held at its CloseRoot after Ready, same id layout → after release, a delete in w2 still succeeds (was: `unknown root`, w2 closed on the new helper)

## Findings
| Finding | Reply |
|---|---|
| [minor/low] search.rs lease sends on whatever session is live | fixed as suggested: one session snapshot per lease (`remote.session()`, the same idea as `fs::Live`; the generation is not needed since nothing reads ids from shared state); OpenRoot, Search/FileList and CloseRoot go on it; a dead snapshot answers Disconnected and the close is a no-op. Also applied to the two other open/close pairs (pty.rs, git.rs) that use the same helpers |
| [minor] uid_shift doc comment above `hold` | fixed |

## New states
- The lease holds one `Session` clone for the run (search: up to SEARCH_DEADLINE + close calls). Reconnect mid-run: every later request fails at once with Disconnected (dead session ends its streams / refuses calls), search reports Error + Done, file list reports Error; CloseRoot is not sent anywhere (the dead helper's roots die with it). Cancel / receiver gone: unchanged (CancelWatch on the same stream). No new thread, no cached value beyond the run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| per-request session snapshot | fs.rs `Live`, remote.rs `live_session`/`session` | reused the pattern; `Remote::session()` is enough (no ids read from shared state, so no generation needed); `fs::Live` itself is private to RemoteFs roots |
| hold a run across a reconnect | tests/reconnect.rs `Hold`/`Opener` (R21) | reused; new seam `search::add_lease_hook` modelled on `RemoteFs::set_locate_hook` |

## Out-of-scope
- `reconnect_through_ssh_into_another_home_reinstalls_once_and_refuses` failed once in a direct `--test reconnect` run under parallel load, green alone, on the rerun and in the whole-crate run: not mine (fake-ssh path, no lease code); first error not captured (grep filtered it)

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R16 | pass | no lease request reaches a helper other than the one that issued its ids: search.rs `RootLease.session`; tests reconnect_never_sends_a_search…, reconnect_never_closes_a_folder… red before / green after |
| BASE-1 | pass | pty.rs/git.rs changes are forced by the helper signature and close the same race (reasons above) |
| BASE-3 | pass | red first (reconnect.rs:754 hits under s, :727 unknown root), then green |
| BASE-9 | pass | claims limited to what the 2 tests prove |
| BASE-10 | pass | related: --test reconnect/search/pty/git; whole crate once via run-heavy |
| BASE-11 / BASE-24 | pass | no checkout/stash/reset, no stage/commit |
| BASE-14 | pass | whole run + guard as background task b6wf02y3j, turn ended |
| BASE-15 | pass | stopped nothing of others; no pkill |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes from the start, progress per step |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-38 | pass | rustfmt on the 4 changed files only |
| BASE-51 | pass | no experiment mutations; originals copied first to qa-artifacts/FR-10/*.orig (red proof was the seam + tests on the old lease code) |
| COST-8 | pass | Edit/perl edits, no python heredocs |
| COST-9 | pass | nothing left running (b6wf02y3j finished; test helpers end with the tests) |
| COST-10 | pass | related set includes tests naming search/pty/git (search, pty, git, reconnect) |
| COST-13 | pass | throwaway files only in qa-artifacts/FR-10 |
