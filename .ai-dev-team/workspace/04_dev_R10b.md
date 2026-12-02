# R10b Server root-table consolidation + review riders
Worktree: .claude/worktrees/r10b (branch r10b-task @ f2e48da, = master)

## Progress
- start: notes created; reading inputs
- read: reviews R10/R12/R13, QC R13, code (search/watch/git/pty/fs_read/resolve, vr-git exec/cmd), vr-remote ignored tests. Finding: blame.ignoreRevsFile is ALREADY blank in FIXED_CONFIG but git keeps the list sorted (string_list_insert), so '' resets before '/etc/passwd' is read -> config blanking cannot work; plan: --no-ignore-revs-file for blame when the repo config sets the key (red test first).
- vr-git riders: red first (qa-artifacts/R10b/red_vrgit.log: FIFO read Timeout; driver read 5.33 s; stderr "invalid object name: SECRET-LINE"), then exec.rs read_head (O_NONBLOCK|O_NOCTTY + fstat on fd), cmd.rs (driver read under caller timeout/cancel + shared deadline; --no-ignore-revs-file for blame when the key is set) -> green (green_vrgit.log). BASE-51 note: one perl bulk edit on cmd.rs mangled it; restored with cp from qa-artifacts copy + cmp, then redone with Edit.
- R10 riders: red first (qa-artifacts/R10b/red_resolve.log: target "c" instead of "b/../.."; testkit consented read returned SECRET-OUTSIDE from the real disk; step_resolve.log: probed-file read -> ChangedWhileReading). Code: resolve.rs (Step = component + origin link text, `up(from)`; Policy::AllowOutside.top re-anchor), fs_read.rs (Root.top = prefix fd; client_path as base_abs; open_regular reopens /proc/self/fd/<probe>, fallback = old re-resolve + dev/ino). Green: lib 58, fs_read 21 (green_fsread.log). A perl bulk edit attempt failed to compile (file untouched, cmp ok); edits done with Edit.
- R13 cwd rider: red (red_gitcwd.log: outer repo and base accepted) -> git.rs `parent_repo` (nearest ancestor of a root holding `.git`, not above the testkit prefix; root that is its own repo allows no ancestor) -> green git 18 (green_gitcwd.log).
- Consolidation done in code: search::root_dir = fs_read root server_path + dev/ino identity check (replaced folder -> NotFound); watch uses it; pty::root_dir = openat(root.fd(), ".") ; git::State stand-in removed, `run(prefix, roots, ..)`, handler passes `git::root_paths(ctx)`. Unknown root now BadRequest("unknown root") everywhere (fs_read's convention): tests search/watch/pty updated. tests/git.rs uses a test-local `Rooted` wrapper.
- New tests: tests/roots_e2e.rs (4 + 1 testkit), tests/pty.rs `pty_open_in_an_open_root_starts_in_that_folder_until_close`. Running (bg) -> qa-artifacts/R10b/step_e2e.log.
- TODO for handover: un-ignore vr-remote tests (git.rs `testkit_repo_state_comes_from_the_server`, search.rs `testkit_search_and_file_list_run_on_the_server`), rustfmt changed files, whole-package runs (vr-server with and without --features testkit, vr-git, vr-remote), guard, Reuse + Rule compliance tables.
- red proofs for consolidation tests: M1 (root_dir stubs back + git root_paths empty) -> 4 roots_e2e + pty test FAILED (mutation_M1.log); M2 (identity check off) -> replaced-root test FAILED (mutation_M2.log); files restored by cp + cmp. vr-remote 2 tests un-ignored -> pass (vrremote_unignored.log; red = R19 notes' --ignored run: OutsideRoot / not found). rustfmt on the 17 changed files. Final run (guard + packages) in background -> qa-artifacts/R10b/final.log
- final run 1: guard failed (clippy cloned_ref_to_slice_refs in tests/git.rs), conn_helper_source_opens_no_socket_or_fifo failed (banned word mknod in my fs_read unit test), vr-git security 2 blame-timeout tests failed (their shims match *blame* anywhere in argv, now also the driver-list regex). Fixes: from_ref; swap test uses a regular file (re-proved red: M3 reopen->None => ChangedWhileReading, mutation_M3.log); shims match the subcommand word *" blame "*. Rerun -> final2.log
- final run 2 (qa-artifacts/R10b/final2.log, summary final2.summary): guard exit 0, all packages green. DONE.

## Files changed
- crates/vr-server/src/resolve.rs — `Step` (component + origin link text), `up(from)` names the link whose `..` left; `Policy::AllowOutside { base_abs, top }` re-anchors at `top` (testkit prefix) instead of `/`; `Policy` no longer `PartialEq` (holds a fd).
- crates/vr-server/src/fs_read.rs — `Root.top` (prefix fd), consented reads use `client_path` below `top`; `open_regular` opens the read fd from the O_PATH probe (`reopen`, /proc/self/fd), fallback to the old re-resolve + dev/ino check when /proc is absent; test race seam `after_probe`.
- crates/vr-server/src/search.rs — `root_dir` reads fs_read's table (server_path) with a dev/ino identity check (replaced folder -> NotFound); `beneath` comment (why it stays).
- crates/vr-server/src/pty.rs — `root_dir` = openat(root.fd(), ".", O_RDONLY|O_DIRECTORY).
- crates/vr-server/src/git.rs — stand-in root list removed; `State::run(prefix, roots, ..)`; `root_paths(ctx)`; `parent_repo` (nearest ancestor holding `.git`, not above the prefix) in `check_cwd`.
- crates/vr-git/src/exec.rs — `read_head` opens O_NONBLOCK|O_NOCTTY, fstat on the fd, reads only a regular file.
- crates/vr-git/src/cmd.rs — driver-list read under the caller's timeout (min with the runner's) and cancel flag, one deadline for both reads; `blame.ignorerevsfile` read with the driver keys -> `--no-ignore-revs-file` added to `blame` when set.
- Tests: crates/vr-server/tests/roots_e2e.rs (new: 4 + 1 testkit), tests/pty.rs (+1), tests/fs_read.rs (+2), tests/git.rs (+1, cwd test tightened, `Rooted` wrapper), tests/search.rs / tests/watch.rs (unknown root = BadRequest), crates/vr-git/tests/exec.rs (+1), tests/security.rs (+1; two shims now match the `blame` subcommand word), crates/vr-git/src/exec.rs unit (+1), crates/vr-server/src/fs_read.rs unit (+1), crates/vr-remote/tests/{git,search}.rs (un-ignored only).

## Tests added (red -> green)
| Test | Red evidence |
|---|---|
| vr-git `exec::tests::head_read_never_blocks_on_a_fifo_swapped_in_after_the_type_check` | red_vrgit.log: Err(Timeout) |
| vr-git `the_driver_list_read_honours_the_call_timeout` | red_vrgit.log: 5.33 s > 2 s |
| vr-git `blame_ignore_revs_file_of_the_repo_is_never_read` | red_vrgit.log: stderr "invalid object name: SECRET-LINE" |
| `resolve_outside_target_names_the_link_whose_dotdot_left_the_root` | red_resolve.log: target "c" |
| `fs_read_fs_prefix_keeps_consented_outside_reads_beneath_the_prefix` (testkit) | red_resolve.log: read SECRET-OUTSIDE from the real disk |
| `fs_read::tests::fs_read_read_open_is_the_probed_file_even_when_the_entry_is_swapped` | step_resolve.log (FIFO swap) + mutation_M3.log (regular-file swap, reopen->None): ChangedWhileReading |
| `git_cwd_of_an_outer_repository_around_a_nested_root_repository_is_outside`, tightened `git_cwd_must_be_a_root_beneath_one_or_an_ancestor` | red_gitcwd.log: outer/base accepted |
| roots_e2e x4 + testkit, `pty_open_in_an_open_root_starts_in_that_folder_until_close` | mutation_M1.log (stubs back): 5 FAILED; mutation_M2.log (identity check off): replaced-root test FAILED |
| vr-remote `git::testkit_repo_state_comes_from_the_server`, `search::testkit_search_and_file_list_run_on_the_server` | 04_dev_R19.md (--ignored run on master: OutsideRoot / "not found"); now pass (vrremote_unignored.log) |

## Commands run + result (trimmed, final2.summary)
- guard `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` -> exit 0 (only the existing `unused dependency vr-term` note); clippy -p vr-server --features testkit -> exit 0
- `cargo test -p vr-server`: lib 57, conn 29, drop 3, fs_read 19, git 18, pty 13, roots_e2e 4, search 15, watch 13 — all ok
- `cargo test -p vr-server --features testkit`: lib 57, conn 29, drop 3, fs_read 21, git 18, pty 13, roots_e2e 5, search 15, watch 13 — all ok
- `cargo test -p vr-git`: lib 29, bench 0 (1 ignored, pre-existing), exec 6, fence 5, read 14, security 28, worker 9 — all ok
- `cargo test -p vr-remote`: lib 54, fetch 21, git 17, install 30, search 18, session 45, testkit 6 — all ok, 0 ignored
- First final run (final.log) failed 3 ways, fixed (see progress): clippy `cloned_ref_to_slice_refs`; source-scan meta test `conn_helper_source_opens_no_socket_or_fifo` (banned word in my unit test); two vr-git blame-timeout shims matching `*blame*` anywhere in argv (the driver-list regex now contains that word).

## Deviations from the plan (with reason)
1. `blame.ignoreRevsFile`: it was already blank in FIXED_CONFIG; blanking cannot work because git stores the values in a sorted string list and applies the empty reset before the repo's path. Fix = `--no-ignore-revs-file` on `blame` only when the config sets the key (git 2.23+; older git does not read the key, so it never gets the flag unless the key is set — then blame fails closed instead of reading the file).
2. Unknown / closed root ids for Search, FileList, WatchSet and PtyOpen now answer `BadRequest("unknown root")` (fs_read's existing answer) instead of the stand-ins' `NotFound`; no plan contract names this error. `NotFound` now means the root's folder was replaced (SEC-R16 identity check).
3. PtyOpen-with-root wire test lives in tests/pty.rs (needs the helper binary harness), not roots_e2e.rs.
4. vr-git security.rs: two existing shims changed from `*blame*` to `*" blame "*` (the subcommand word) — the test intent (the blame command hangs) is unchanged; the old pattern also matched the driver-list read's regex argument.
5. `search::beneath` kept (no-link path walk needed by search scopes and watch items; R10's resolver follows inside links and returns fds).

## Out-of-scope issues noticed
- QC R13 observation 2 (a `.git` file in a root pointing outside) is untouched (not on the board row).
- Driver-list read cache only works where `watch_config` is called; on the helper every GitRun re-reads it (pre-existing cost).

## New states
- Driver-list read now shares the caller's deadline: a hung `git config` ends the call with `Timeout(<cmd>)` at the caller's timeout; cancel -> `Superseded`. Test: `the_driver_list_read_honours_the_call_timeout` (both).
- Read fd via /proc: no /proc -> previous path (re-resolve + dev/ino), behaviour as before R10b.
- Root identity check: root folder renamed/replaced -> Search/FileList/WatchSet `NotFound`; PtyOpen still uses the held fd (the folder the user opened). Test: `roots_a_root_folder_replaced_by_another_is_not_searched`.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| root id -> folder | fs_read.rs `State::root/roots`, `Root::server_path/fd/dev_ino` | reused (the point of the task) |
| wire test client | tests/search.rs, tests/fs_read.rs harnesses | copied the small in-process client into roots_e2e.rs (test crates cannot share without a new common module in files other tasks edit) |
| PTY harness | tests/pty.rs `Helper`, `Place` | reused (test added there) |
| non-blocking open + fstat | fs_read `Open::Read` pattern | same flags in vr-git read_head (vr-git cannot depend on vr-server) |
| /proc reopen | capabilities.md, `grep -rn proc/self/fd crates` | none (only as text in resolve docs); new `fs_read::reopen` (private) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R6 | pass | Watch on an open root streams server changes: roots_e2e `roots_watch_set_on_an_open_root_streams_its_changes`; WatchSet after CloseRoot refused (same test) |
| AC-R11 | pass | Search + FileList run on the server in the opened root: `roots_open_root_then_search_and_file_list_run_in_it_until_close`, testkit `roots_testkit_prefix_search_and_git_use_the_server_paths`, vr-remote `search::testkit_search_and_file_list_run_on_the_server` (un-ignored, pass) |
| AC-R12 | pass | GitRun in root / parent repo: `roots_git_runs_in_an_open_root_and_its_parent_repository_only`; vr-remote `git::testkit_repo_state_comes_from_the_server` (discovery over the testkit, pass) |
| SEC-R12 | pass | OutsideRoot target names the escaping link: `resolve_outside_target_names_the_link_whose_dotdot_left_the_root` (both methods + wire); consented reads stay beneath the testkit prefix: `fs_read_fs_prefix_keeps_consented_outside_reads_beneath_the_prefix`; PTY `out` link refused (`pty_open_in_an_open_root_...`) |
| SEC-R13 | pass | read fd from the probe: `fs_read::tests::fs_read_read_open_is_the_probed_file_even_when_the_entry_is_swapped` (M3 red); vr-git HEAD read non-blocking + fstat: `head_read_never_blocks_on_a_fifo_swapped_in_after_the_type_check` |
| SEC-R22 | pass | cwd = root/beneath/nearest parent repo only: `git_cwd_of_an_outer_repository_around_a_nested_root_repository_is_outside`, `git_cwd_must_be_a_root_beneath_one_or_an_ancestor`, wire outer-repo refusal in roots_e2e; ignoreRevsFile never read: `blame_ignore_revs_file_of_the_repo_is_never_read` (control proves the trap); driver read bounded by the client timeout: `the_driver_list_read_honours_the_call_timeout` |
| BASE-1 | pass | `git status` = the brief's files + affected tests (17 paths listed above); fs_write.rs/conn.rs/dispatch.rs untouched |
| BASE-2 | pass | no vr-proto change; unknown-root error = fs_read's existing answer (deviation 2, no contract names it) |
| BASE-3 | pass | red table above, logs in qa-artifacts/R10b/ |
| BASE-4 | pass | Commands section (final2.summary) |
| BASE-5 | pass | package runs + clippy via run-heavy.sh (final.sh); nothing left running |
| BASE-6 | pass | English comments, why-only (e.g. cmd.rs IGNORE_REVS_KEY doc, fs_read `reopen` doc) |
| BASE-9 | pass | cwd/roots checked on resolved paths; root identity checked; no paths/secrets logged (git.rs log calls unchanged) |
| BASE-10 | pass | iteration used filters; whole packages once at the end per brief item 8 (merge-check rule) |
| BASE-14 | pass | final runs as background tasks b3gk8ps1j / bcfm0x9sz, turn ended, no polling |
| BASE-15 | pass | no process stopped; tests kill only their own PTY (PtySignal Kill) |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes created at start, progress line per step |
| BASE-20 | pass | `root_opened`/`root_closed`/`roots` removed after `grep -rn` over crates (only git.rs + tests/git.rs used them) |
| BASE-22 | pass | test names follow neighbours (`roots_*`, `fs_read_*`, `git_*`, `pty_*`); search test renamed to what it now asserts |
| BASE-23 | pass | wire + module paths per feature; testkit prefix path; PtyOpen with root and without (existing tests) |
| BASE-24 | pass | no git index/history command run |
| BASE-25 | pass | guard as written, exit 0 (final2.log `guard exit=0`) |
| BASE-32 | pass | D57 (HEAD 256 B server side) untouched; D59/D46/D47 unaffected; D69/D70 manifests untouched |
| BASE-38 | pass | `rustfmt --edition 2024` on the 17 changed files only; `cargo fmt --all --check` clean |
| BASE-51 | pass | M1/M2/M3 mutations from copies in qa-artifacts/R10b, restored with cp + cmp ("restored"); cmd.rs perl mishap restored the same way |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no sleep/pgrep loops in shell (test code uses thread sleeps inside Rust tests only) |
| COST-8 | pass | batched reads/edits; full runs once (twice after the fix of run 1) |
| COST-9 | pass | nothing left running: both background tasks completed; no server/watcher/browser started |
| COST-10 | pass | related set: tests naming the changed modules (fs_read/resolve/search/watch/git/pty, vr-git exec/cmd/security) all inside the package runs |
| COST-13 | pass | scripts in qa-artifacts/R10b (final.sh) |
| COST-16 | pass | full outputs in qa-artifacts/R10b/*.log, only summaries in context |

n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change; rustix fs flags already enabled workspace-wide) · BASE-11, BASE-12, BASE-13 (worktree only, no other repo, no untracked deletions) · BASE-18 (no agents started) · BASE-21 (no secrets in output) · BASE-26, BASE-28, BASE-36, BASE-39, BASE-44 (no rewrite / third-party / app scope / schema / fake-adapter change) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41, BASE-43 (no shared data, browser, container, outward write, credentials or access rules) · BASE-33, BASE-34, BASE-46, BASE-48, BASE-49 (no external system, blocked step, runtime walk or installed-program probing) · BASE-35 (no USER-n line for this area) · BASE-37, BASE-47 (not a runtime-defect fix / value-display fix) · BASE-42 (no test-runner settings changed) · BASE-45 (AC-R6/R11/R12 cited as in the spec) · BASE-50 (developer, not verifier) · COST-2, COST-4, COST-5, COST-6, COST-7, COST-11, COST-15, COST-17, COST-19, COST-20, COST-21 (no UI, browser, audit, e2e target, goldens or qc role) · COST-12, COST-14, COST-22 (leader / CI / disk items; target/ kept until merge) · COST-18 (no doomed full run)

## Capability index additions
- `vr_server::git::root_paths(ctx)` / `git::parent_repo(root, top)` — open roots' server paths; nearest parent repository of a root.
- `search::root_dir(ctx, id)` — root id -> server path with SEC-R16 identity check (watch uses it).

## Quick pass 1
- Worktree `.claude/worktrees/r10bq`. Findings fixed:
  - [low, SEC-R16] `Root::server_path_if_unchanged` (crates/vr-server/src/fs_read.rs) is the one dev/ino check; `search::root_dir` and `git::root_paths` both use it. A replaced root is left out of the GitRun root list, so GitRun answers `OutsideRoot`.
  - [minor] crates/vr-git/src/cmd.rs: the probe flags `--no-ignore-revs-file` only for a non-empty (or valueless) `blame.ignoreRevsFile`; the forced empty entry is skipped. Doc comment of `IGNORE_REVS_KEY` and the comment in crates/vr-git/tests/security.rs now describe that.
- Tests: new `roots_a_root_folder_replaced_by_another_is_not_a_git_cwd` (crates/vr-server/tests/roots_e2e.rs). Red: with `root_paths` mutated back to the plain path it FAILED; mutation undone by `cp` from qa-artifacts/R10bq/git.rs, `cmp` equal. Green after fix.
- `cargo test -p vr-server`: unit 62, conn 29, drop 3, fs_read 19, fs_write 27, git 18, pty 13, roots_e2e 5, search 15, watch 13, all ok. `cargo test -p vr-git`: unit 29, exec 6, fence 5, read 14, security 28, worker 9, bench 0 (1 ignored), all ok.
- Guard: `cargo fmt --all --check` ok; clippy `--workspace --all-targets -D warnings` finished (only 2 manifest warnings about vr-remote, not mine).

| Rule | Status | Evidence |
|---|---|---|
| SEC-R16 | pass | roots_e2e replaced-root git test red then green |
| SEC-R22 | pass | GitRun cwd still checked by `check_cwd` over the filtered roots; tests/git.rs 18 ok |
| BASE-25 | pass | guard run as written |
| BASE-38 | pass | rustfmt on changed files only |
| BASE-51 | pass | cp/cmp of git.rs |
| other BASE/COST | n-a | quick pass; nothing else exercised |

## Quick pass 2
Finding (low, CWE-367/SEC-R22): `--no-ignore-revs-file` depended on the cached driver probe, which does not track included config files.
- Fix (`crates/vr-git/src/cmd.rs`): every `blame` gets `--no-ignore-revs-file` when git >= 2.23; the version is read once (`git --version`, `OnceLock`) in `supports_no_ignore_revs`; unreadable version counts as supported (fail closed). Probe no longer carries `no_ignore_revs`.
- Test (`crates/vr-git/tests/security.rs`): `blame_ignore_revs_file_added_through_an_include_after_the_cache_loaded_is_never_read` — cache loaded via `watch_config`, key added later in an included file. Red before the fix (`fatal: invalid object name: SECRET-LINE`), green after.
- Runs: `cargo test -p vr-git` lib 29, exec 6, fence 5, read 14, security 29, worker 9, bench 0 (1 ignored) — all ok. `cargo test -p vr-server` lib 62, conn 29, drop 3, fs_read 19, fs_write 27, git 18, pty 13, roots_e2e 5, search 15, watch 13 — all ok. `cargo fmt --all --check` clean; clippy `-D warnings` finished (only pre-existing manifest warnings).
- Rule compliance (pass): BASE-25 guard as written; BASE-38 rustfmt on my two files only; BASE-51 pre-edit copies in `qa-artifacts/R10bq2/` (no mutation experiment); SEC-R22 pass; COST-9 nothing left running. Others n-a for this quick pass.
