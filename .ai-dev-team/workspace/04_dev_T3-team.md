# T3 (team) Embedded copy: build.rs content table + hash, team::ensure, team::cleanup
Worktree: .claude/worktrees/team-t3 (branch team-t3, base b82e838). Side fe. Model opus.

## Progress
- read: board row T3, plan §2, threat model SEC-T1–T7/T16, spec AC-T4/T5 + edge cases, D100/D103, review_plan-team.md re-review notes.
- found: sha2 0.10.9 already in Cargo.lock (vr-server, vr-remote) → reuse as build-dependency + dev-dependency of vr-ide; rustix 1.1.6 with `fs` already a vr-ide dependency.
- state dir of this user: `~/.local/state/vr-ide` is 0700 (passes SEC-T2).
- code: build.rs, ai/team_manifest.rs, ai/team.rs, ai/team_tests.rs, Cargo.toml (sha2 build+dev dep), ai/mod.rs mod line, main.rs cleanup_at_start call; first build next.
- red→green: 37 team tests green; 20 red proofs (mutations of team.rs, restored + cmp) in qa-artifacts/T3-team/red.log; guard + whole vr-ide test running in background (run-heavy).
- fix: clippy (octal-looking `\0` escapes, a needless borrow in team_tests.rs) and place_audit (team.rs/team_manifest.rs added to LOCAL_STATE); guard + whole vr-ide test green.

## Files changed (repo-relative, worktree team-t3)
- `crates/vr-ide/build.rs` (new) — walks `assets/team/vr-team` through `team_manifest::walk`, modes from `git ls-files -s -z` (exec bit of 100755; disk exec bit only when there is no git index, with a cargo warning), one blob per file in `OUT_DIR/team/<i>.bin`, `OUT_DIR/team_content.rs` = `CONTENT` table + `HASH`. Fails on a symlink (root included), FIFO/special file, non-UTF-8 name, untracked file, tracked-but-missing file, git mode 120000/160000. `rerun-if-changed` on the tree, build.rs and team_manifest.rs. No network crate.
- `crates/vr-ide/src/ai/team_manifest.rs` (new) — shared by build.rs and the tests: `walk`, `parse_ls_files`, `hash` (sha256 over "vr-team manifest v1\n", count, then per sorted entry path len+path, mode u32 LE, len+bytes).
- `crates/vr-ide/src/ai/team.rs` (new) — `content()`, `hash()`, `hash_name()`, `ensure(state_dir)`, `cleanup(state_dir, &RunningDirs)`, `cleanup_at_start(state_dir)`, `running_plugin_dirs()`, `plugin_dir_args()`, `TeamError` (Display = the one notice text, English; i18n is T4a's), `CLAUDE_WRITES` (SEC-T16 allow list, empty).
- `crates/vr-ide/src/ai/team_tests.rs` (new) — 37 tests + seams (`seam::{set_euid, crash_after, fail_after, on_before_rename}`).
- `crates/vr-ide/src/ai/mod.rs` — the one line `pub mod team;`.
- `crates/vr-ide/src/main.rs` — one call `vr_ide::ai::team::cleanup_at_start(&vr_config::state_dir())` right after `recovery::install_panic_hook` (the editor process only; the statusline/notify/launcher/desktop helper forms exit before it). It does nothing (no /proc scan) when `<state>/team` does not exist.
- `crates/vr-ide/src/place_audit_tests.rs` — `ai/team.rs` and `ai/team_manifest.rs` added to `LOCAL_STATE` (vr-ide's own state dir with its own root checks / build-time only). Needed because the R34 audit counts every `fs::` line; not in the board's file list.
- `crates/vr-ide/Cargo.toml` + `Cargo.lock` — dependency decision below.
- `assets/team/**`: untouched (T1b owns it). After T1b lands: merge master and re-run `cargo test -p vr-ide team` (hash tests compare against the tree and its git modes; plugin-src.sh leaving the exec set is fine — the test reads git, it does not pin names except run-heavy.sh / rule-checks.sh).

## Dependency decision
`sha2 = "=0.10.9"` (workspace dep, already in Cargo.lock for vr-server and vr-remote) added to vr-ide as **build-dependency** (hash at build time) and **dev-dependency** (tests recompute the hash through the shared `team_manifest.rs`). The runtime binary does not link it: verification compares bytes to the embedded bytes directly. Cargo.lock change: one line (`sha2` in vr-ide's dependency list). No new crate.

## SEC-T16 finding (claude writes into a --plugin-dir folder?)
Answer: **no — claude 2.1.332 writes nothing into the `--plugin-dir` folder; the allow list stays empty** (`team::CLAUDE_WRITES = &[]`, pinned by `team_claude_write_allow_list_is_pinned_empty`).
How (once, sandboxed, no account): copy of `assets/team/vr-team` in `qa-artifacts/T3-team/sec-t16/rw/`, run
`env -i PATH=/usr/bin:/bin HOME=<tmp home> CLAUDE_CONFIG_DIR=<tmp config> CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 DISABLE_TELEMETRY=1 DISABLE_AUTOUPDATER=1 timeout 60 strace -f -e trace=%file claude-2.1.332 --plugin-dir <copy>/vr-team -p "say ok"` → exit 1 `Not logged in · Please run /login`.
- The plugin was fully loaded before the login check: strace shows reads of `.claude-plugin`, every `skills/*/SKILL.md`, `hooks/hooks.json` and `hooks/leader-guard.py` in the copy.
- File listing before/after identical (`sec-t16/before.txt` = `after.txt`, 81 lines, `diff` empty).
- strace: zero calls with O_WRONLY/O_RDWR/O_CREAT, mkdir, rename, unlink, rmdir, chmod, utime or link on any path in the copy; no `in_use` anywhere in the trace.
- Where claude writes for an inline plugin instead: `$CLAUDE_CONFIG_DIR/plugins/data/vr-team-inline` (CLAUDE_PLUGIN_DATA, in the throwaway config). `.in_use` belongs to the installed-plugin cache (`plugins/cache/...`), not `--plugin-dir`.
- Limit: not logged in, so no model turn ran (no hook process). The hook runs `python3 -I -S leader-guard.py` (a script is never byte-compiled, `-I` keeps the script dir off sys.path) and a write into the copy would fail anyway (dirs 0500) and be harmless for the session — the guard writes its cache to /tmp. T6 (real claude, scratch repo) can confirm with `find <copy> -newer <copy>/.claude-plugin/plugin.json` after a turn.
- Throwaway HOME/config/copy deleted after the run; kept: `before.txt`, `after.txt`, `out.txt`, `strace.txt`.

## Deviations
- Moved-aside name: `<hex16>.bad-<unix secs>-<pid>-<rand8>` (plan/brief `<hash>.bad-<time>`; the pid + random suffix keep two processes in the same second apart; matches the plan's `<hash>.bad-*` cleanup pattern). The threat model text `.bad-<h>-<pid>-<n>` was superseded by the plan re-review (item 6).
- Symlink inside the copy (any level, a file included) → refuse (`TeamError::Symlink`, team does not start, nothing moved) per AC-T4 / SEC-T1; other mismatches (extra/missing/bytes/mode/FIFO/owner of an entry) → aside + rewrite per SEC-T4. Root owner/mode (state, `<state>/team`) → refuse per SEC-T2.
- "Ordinary session start still succeeds in the same test app" (SEC-T5 proof) — n-a for T3: nothing is wired into the app yet (T4a); ensure errors are values, nothing global changes.
- Concurrency proven with threads (barrier race + a deterministic lost-rename seam); no separate-process test (same code path: unique temp names + NOREPLACE rename).
- Build reruns on content changes (cargo scans the tree's mtimes); a mode-only change (`chmod`/`git update-index --chmod`) does not bump mtime → touch a file or `cargo clean -p vr-ide` to re-embed. Documented here for T5 docs.

## Residual risks (accepted by the threat model)
- TOCTOU between the start check and claude reading a file (same-uid attacker out of scope).
- Cleanup race: another vr-ide of a *different* build that ensures its copy between our /proc scan and our removal (before its claude starts) could lose its dir; window is milliseconds at our start only. A later T4a start re-ensures (rewrites) it.

## Commands run + result (trimmed)
- `cargo test -p vr-ide --lib team` → `test result: ok. 37 passed; 0 failed; ... 1564 filtered out; finished in 0.23s`
- Red proofs: `qa-artifacts/T3-team/red.sh` (one perl mutation of team.rs at a time, run the named tests, restore by cp, cmp → `RESTORED`) → every mutation turns its test red (log `qa-artifacts/T3-team/red.log`):
  symlink-file-not-refused → team_symlink_in_place_of_a_file FAILED; symlink-hash-not-refused → team_symlink_as_hash_dir FAILED; symlink-team (both layers: lstat check + O_NOFOLLOW) → team_symlink_as_team_dir FAILED (one layer alone stays green: defence in depth); group-writable-allowed → team_group_writable_team_dir + _state_dir FAILED; owner-not-checked → team_root_owned_by_another_user FAILED; extra-file-allowed → team_extra_agent_file FAILED; missing-not-seen → team_missing_script FAILED; bytes-not-compared → team_changed_byte FAILED; mode-not-compared → team_changed_mode FAILED; fifo-accepted → team_fifo FAILED; files-left-writable → team_ensure_writes_a_read_only_copy FAILED; lost-rename-fails → team_lost_rename_uses_the_winners_copy + _to_a_bad_copy FAILED; no-retry-after-loss → team_lost_rename_to_a_bad_copy FAILED; in-place-rewrite → team_tampered_copy_is_moved_aside FAILED; cleanup-ignores-running → team_cleanup_removes_unused_old_dirs_and_keeps_used FAILED; cleanup-ignores-unknown → team_cleanup_with_an_unreadable_process FAILED; cleanup-follows-link → team_cleanup_unlinks_a_symlink FAILED; proc-unreadable-ignored → team_proc_reader_marks_an_unreadable FAILED; temp-left-on-error → team_write_error_midway_removes_the_temp FAILED. team.rs after restore = the tested file (later only rustfmt; compared ignoring whitespace/commas/braces/semicolons: identical).
- Guard (exact, via run-heavy): `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` → `Finished dev profile ...` / `guard exit=0` (first run failed on clippy octal_escapes + needless_borrow in team_tests.rs — fixed).
- Whole vr-ide once: `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` → lib `test result: ok. 1594 passed; 0 failed; 7 ignored`; integration tests 3/4/7/4 passed; `test exit=0` (first run: place_audit_no_file_rises_above_its_baseline failed on the new files — fixed via LOCAL_STATE).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| sha256 | Cargo.lock, workspace Cargo.toml | reused workspace `sha2 =0.10.9` (build + dev dep only) |
| fd-based fs ops | vr-ide deps, `grep rustix::fs` | reused `rustix` 1.1.6 (`fs`, `process`, `rand` already enabled) |
| create the state dir 0700 | `recovery.rs` | reused `recovery::create_private_dir` (above the state root only) |
| NOREPLACE rename fallback | `ai/changes.rs::create_store` | same pattern (INVAL/NOSYS → renameat) |
| manifest walk for build + tests | — | new `ai/team_manifest.rs`, added to capabilities.md |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (pack) | pass | scope = board files + place_audit LOCAL_STATE line (explained); no commits; notes from start; red proofs with cp/cmp restore (BASE-51); scratch only in qa-artifacts/T3-team and the worktree target (BASE-54); formatter only on my files (BASE-38: `rustfmt` on build.rs, team*.rs); guard exact (BASE-25); background tasks for long runs, no sleep/poll (BASE-14); nothing pkill'ed (BASE-15); no sub-agents (BASE-18) |
| COST (pack) | pass | related run `cargo test -p vr-ide --lib team` direct; heavy (guard, whole vr-ide) once via run-heavy; no server/watcher/browser left; throwaway claude dirs deleted; 30 MB strings dump deleted |
| AC-T4 | pass | team_ensure_writes_a_read_only_copy_with_manifest_modes (0500/0400/0500, team 0700, owner, content); aside+rewrite: team_extra_agent_file_is_moved_aside, team_missing_script_is_moved_aside, team_changed_byte_is_moved_aside; refuse: team_symlink_* (4), team_root_owned_by_another_user_is_refused, team_group_writable_team_dir_is_refused — one `TeamError` each |
| AC-T5 | pass | team_scripts_run_from_the_written_copy (`run-heavy.sh --status` and `rule-checks.sh guard-line` run from the copy, copy still verifies after). TEAM_BIN derivation itself is T1b's (skill base dir) |
| SEC-T1 | pass | team_symlink_as_team_dir_is_refused_and_target_untouched, team_symlink_as_hash_dir_…, team_symlink_as_plugin_dir_…, team_symlink_in_place_of_a_file_…; grep check team_module_makes_no_path_based_fs_call_below_the_state_root; build side team_build_walk_refuses_symlinks_special_files_and_untracked_files |
| SEC-T2 | pass | team_relative_state_dir_is_refused, team_group_writable_team_dir_is_refused, team_group_writable_or_symlinked_state_dir_is_refused, team_root_owned_by_another_user_is_refused (`check_root` with fake values + euid seam) |
| SEC-T3 | pass | team_different_content_gets_a_different_dir, team_tampered_copy_is_moved_aside_and_the_old_inode_kept (held fd's inode found under `.bad-*`), team_hash_changes_with_one_byte_or_one_mode, team_content_hash_matches_the_manifest_of_the_embedded_table |
| SEC-T4 | pass | team_extra_agent_file_is_moved_aside, team_extra_hooks_json_in_a_sub_dir_is_moved_aside, team_missing_script_is_moved_aside, team_changed_byte_is_moved_aside, team_changed_mode_is_moved_aside, team_fifo_in_place_of_a_file_is_moved_aside, team_entry_of_another_owner_is_moved_aside, team_content_equals_the_tree_with_git_modes |
| SEC-T5 | pass | team_two_threads_ensure_the_same_copy, team_lost_rename_uses_the_winners_copy, team_lost_rename_to_a_bad_copy_moves_it_aside_and_retries_once, team_write_failure_leaves_no_copy_and_no_temp, team_write_error_midway_removes_the_temp, team_interrupted_write_leaves_only_a_temp_dir (+ stale temp removed by cleanup once its pid is dead) |
| SEC-T6 | pass | team_ensure_writes_a_read_only_copy_with_manifest_modes (every entry's mode = manifest; append to a rule file and creating `hooks/__pycache__` → PermissionDenied); exec set from git: team_content_equals_the_tree_with_git_modes |
| SEC-T7 | pass | team_cleanup_removes_unused_old_dirs_and_keeps_used_and_current, team_cleanup_with_an_unreadable_process_keeps_everything, team_cleanup_unlinks_a_symlink_and_leaves_its_target, team_cleanup_refuses_a_bad_team_dir_and_a_missing_one, team_plugin_dir_args_are_read_from_a_cmdline, team_proc_reader_marks_an_unreadable_own_process_as_unknown; called once at start: `crates/vr-ide/src/main.rs` after install_panic_hook |
| SEC-T16 | pass | trace above (`qa-artifacts/T3-team/sec-t16/{before,after,strace}.txt`); team_claude_write_allow_list_is_pinned_empty |
| SEC-16 | pass | no account folder read: the probe used a throwaway HOME + CLAUDE_CONFIG_DIR; team.rs has no `accounts`/`CLAUDE_CONFIG_DIR` (grep in team_module_makes_no_path_based_fs_call_below_the_state_root) |
| BASE-54 | pass | scratch only in `.ai-dev-team/workspace/qa-artifacts/T3-team/`, tests use tempdirs, builds in the worktree's own target; never wrote under real ~/.local/state/vr-ide |

Counts: 15 pass, 0 n-a, 0 fail. Nothing left running (all background tasks finished; no server, watcher or browser started).
- fix round 1 started: review_T3-team.md (1 major, 4 minor).

## Fix round 1 (review_T3-team.md; tree = 6234471, master with T1b merged in by the leader, plus these edits)
Files changed: `crates/vr-ide/build.rs`, `crates/vr-ide/src/ai/team_manifest.rs`, `crates/vr-ide/src/ai/team.rs`, `crates/vr-ide/src/ai/team_tests.rs`, `crates/vr-ide/src/main.rs`. Not staged.

| # | Finding | Reply |
|---|---|---|
| 1 | [major] untracked file (even an ignored one) breaks every build | fixed. `team_manifest::git_index(tree)` reads `git ls-files -s -z` (tracked set + exec bit) and `git ls-files -o -i --exclude-standard -z` (ignored untracked files). `walk` embeds exactly the tracked set. Ignored untracked entries are left out whatever their type (pyc, swap file, a cache symlink), and build.rs reports each one as a `cargo:warning`. A non-ignored untracked file still fails ("git add it, delete it or ignore it"), and so does a tracked file missing on disk. The no-git fallback skips `__pycache__/` dirs and `*.pyc` files. Tests: team_build_walk_leaves_out_ignored_untracked_files, team_build_walk_without_git_leaves_out_python_caches_only, team_build_git_index_reads_tracked_and_ignored_files_of_a_real_repo (real `git init` in a temp dir with a `.gitignore`), team_build_walk_takes_modes_from_git_and_fails_on_untracked_files. End-to-end on the real tree (`r1/e2e.log`): an ignored `hooks/__pycache__/leader-guard.cpython-312.pyc` builds with `warning: ... left out (ignored)`; an untracked `hooks/forgotten.py` fails with `not tracked by git`. Both scratch files were removed and `git status assets/` is clean. |
| 2 | [minor] /proc scan on the main thread | fixed. `cleanup_at_start` spawns the detached thread `team-cleanup` and returns `Option<JoinHandle<Cleaned>>`. main.rs drops the handle, so start never waits. It never removes the current hash. Test: team_cleanup_at_start_runs_on_its_own_thread. |
| 3 | [minor] exec-bit-only change is not re-embedded | fixed. build.rs adds `cargo:rerun-if-changed=<git rev-parse --git-path index>` (`team_manifest::git_index_file`). Blobs and `team_content.rs` are written only when their content changes, and stale `<i>.bin` beyond the file count are removed (no more `remove_dir_all`). Measured: touching the index re-runs build.rs, and cargo re-invokes rustc for vr-ide with no source change, so `Finished in 3.14s` (incremental, no real recompile). The index changes on `git add` and on some `git status` refreshes, so the cost per such build is about 3 s. Test: team_content_equals_the_tree_with_git_modes checks that `git_index_file` points to an existing file. |
| 4 | [minor] cleanup race between two builds | fixed. `flock` on `<state>/team/.lock`, opened 0600 with O_NOFOLLOW and O_CLOEXEC, regular file of this uid; a symlink there is refused with its path. `ensure_locked(state_dir) -> Result<(PathBuf, TeamLock), TeamError>` holds it shared. `ensure` keeps the plan signature and releases the lock on return. Cleanup takes it exclusive and non-blocking, skips the whole pass when it is busy, and reads `/proc` only after taking the lock: every launch that held the lock shared has spawned its claude by then, so its `--plugin-dir` shows in /proc. A launch waits up to 2 s for a running cleanup, then returns `TeamError::Busy` (one notice). It never waits forever, even if the scan hangs in D state. On a read-only disk an existing lock file is opened read-only. Lock errors from a read-only or full disk map to `TeamError::Write`. **Contract for T4a:** call `team::ensure_locked`, keep the `TeamLock` until the `claude --plugin-dir <path>` child has been spawned (exec done), then drop it. The fd is close-on-exec, so the child never holds it. Tests: team_cleanup_skips_while_a_launch_holds_the_lock, team_cleanup_reads_processes_only_under_the_exclusive_lock, team_ensure_reports_busy_while_cleanup_holds_the_lock, team_lock_is_shared_between_launches_and_not_inherited, team_symlink_as_lock_file_is_refused_with_its_path. |
| 5 | [minor] notice shows the literal `<state>/team/…` | fixed. `TeamError::Symlink` carries the real absolute path (`<state_dir>/team/<rel>`). I kept refuse (AC-T4) rather than moving the copy aside. The four team_symlink_* tests now assert the exact path, and one also checks that the Display text contains it. |

## New states (round 1)
- Team lock held shared by a launch:
  - Quit or crash: the kernel releases the lock.
  - Second launch: the shared locks coexist.
  - Cleanup at the same time: skips its pass.
  - Hung holder: cleanup skips; no data at risk.
- Team lock held exclusive by cleanup:
  - A launch waits at most 2 s, then gets `Busy` (team_ensure_reports_busy_while_cleanup_holds_the_lock).
  - The /proc scan hanging under the lock gives the same bounded result.
- Cleanup thread:
  - vr-ide quits while it runs: the thread dies with the process. Removal is per entry and fd-based, so a half-removed old dir stays an old dir, and the next start removes the rest.
  - It never touches the current hash, so a team start racing it in this same process is safe.
- `.lock` file: never matched by cleanup (classified Other). A planted symlink there is refused with its path.

## Commands (round 1, trimmed)
- `cargo test -p vr-ide --lib team` (merged tree with T1b, includes the hash tests team_content_equals_the_tree_with_git_modes and team_content_hash_matches_the_manifest_of_the_embedded_table) → `test result: ok. 47 passed; 0 failed; ... 1587 filtered out`.
- Red proofs `qa-artifacts/T3-team/r1/red.sh` → `r1/red.log`. Before each mutation the file is copied to r1/, then restored with cp and cmp → `RESTORED team.rs`, `RESTORED team_manifest.rs`. Every mutation turned its test red:
  - ignored-not-skipped
  - caches-not-skipped-without-git
  - ignored-list-not-read
  - no-index-rerun-path
  - cleanup-without-lock
  - scan-before-lock
  - launch-ignores-lock
  - lock-inherited
  - placeholder-path (5 symlink tests FAILED)
  - cleanup-inline
- Guard exactly, via run-heavy: `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` → `Finished dev profile ... in 12.48s` / `guard exit=0`.
- Whole vr-ide once, via run-heavy: `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` → lib `test result: ok. 1627 passed; 0 failed; 7 ignored`; integration suites 3/4/7/4 passed; `test exit=0`.

## Rule compliance (round 1 rows touched)
| Rule | Status | Evidence |
|---|---|---|
| SEC-T1 | pass | real paths in Symlink notices; `.lock` opened O_NOFOLLOW (team_symlink_as_lock_file_is_refused_with_its_path); the grep test still passes |
| SEC-T4 | pass | exactly the tracked set embedded; ignored files left out at build time, never in the copy (team_build_walk_leaves_out_ignored_untracked_files) |
| SEC-T6 | pass | exec bits from git, re-embedded when the index changes (rerun on the index file) |
| SEC-T7 | pass | flock contract plus scan under the exclusive lock (team_cleanup_skips_while_a_launch_holds_the_lock, team_cleanup_reads_processes_only_under_the_exclusive_lock); start thread (team_cleanup_at_start_runs_on_its_own_thread) |
| BASE-51 | pass | r1 copies, cp restore, cmp (`r1/red.log`) |
| BASE-25 / COST | pass | guard exact via run-heavy; whole crate once; nothing left running |
