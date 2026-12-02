# DC2 (= P4-5) — the team janitor (developer notes)

Worktree: .claude/worktrees/dc2, branch team/dc2 (from master 5f08202). Target dir: target-dc2. Logs: .ai-dev-team/workspace/qa-artifacts/DC2/. All changes unstaged.

## Progress
- step 0: read 02_plan-cleanup.md (all, rev 2.1, DC1 QC notes), 01_spec-p4.md (item 11, AC-T12), decisions D125-D129, D147-D154, 04_dev_DC1.md, review_DC1.md, USER-4/8/13/14. Free disk 38 GB. Process slip: one read-only status command was sent as a `;` chain (against the brief); no write involved, not repeated.
- step 1: read the DC1 engine (mod, fsx, procscan, registry, throttle, prio, log, tests helpers), team.rs/plugin_src.rs cleanup (reuse for (c)), watchdog Shimmed, i18n, App notices, place_audit list. Design: `cleanup/janitor.rs` (run → run_with(Env) for fakes), JanitorBody returns `janitor::Done` (PassReport.done, one notice in tick), fsx: `owner()` (seam) in aside/walk/drain + drain leaves files of another uid (DC1 QC note) + `unlist`. A second `;` chain slipped into one read-only grep; no write.
- step 2: tests first in crates/vr-ide/src/cleanup/janitor_tests.rs (AC-T12, in-use, floor, qa names, zero-commit, never-merged, 2 h quiet incl. admin index and M8 skips, >20k target, >20k sources, untracked keeps worktree, detached worktree, expired reflog, detached main (m13), open window, no team folder, foreign uid x3, user folders, hostile gitdir, .git pointing out, porcelain parse, git argv, size label, notice, default body). Then cleanup/janitor.rs, mod.rs wiring (JanitorBody -> Done, PassReport.done, notice, default body = janitor::run), fsx owner()/unlist()/drain foreign file, DC1 tests.rs 2 bodies return Done, i18n [cleanup] en/vi, place_audit row. Backups of fsx.rs, mod.rs, tests.rs (master state) in qa-artifacts/DC2/orig/. First build + `cleanup::` run in background (log qa-artifacts/DC2/t1.log). One inline python edit was refused by the guard (COST-8); redone with Edit.
- step 3: log lines show git results as `exit N` / error text only (helper `ended`), never the output. First run (t1.log) exit 101: the lib test target fails to compile on ONE error, janitor_tests.rs:217 `self.clock.now()` needs `use crate::cleanup::probe::Clock;` (trait not in scope). No other error was reported. No test has run yet. Stopped here on the leader's hand-over order (past 250k), no further edits.

- step 4 (session 2): read the hand-over, D155, plan rev 2.1 + DC1 QC notes, AC-T12. Free disk 35 GB. Added `use crate::cleanup::probe::Clock;` to janitor_tests.rs; `cleanup::` run in background (log qa-artifacts/DC2/t2.log).
- step 5: t2.log `cleanup::` 97 passed, 0 failed. The guard refuses any `git commit`/`commit-tree` command, even in a temp repo, so the three git facts are proven by a new test `git_behaves_as_the_janitor_expects` (temp repo, real git): oldest branch reflog subject starts "branch: Created from"; `worktree list` from a linked worktree names the canonical repo first; `worktree add --detach` leaves no "commit" line in admin logs/HEAD, a commit made in it does. t3.log: janitor 27 passed. All three hold; no code change needed.
- step 6: red proofs, sources backed up in qa-artifacts/DC2/red/ (janitor.rs, fsx.rs); each mutation is cp'd back and cmp'd.
  - red1 (merge-base `Ok((1,_))` → `{}`): a_never_merged_worktree_with_commits_is_kept + ac_t12 FAILED (red1-never-merged.log); restored, cmp clean.
  - red2 (`base == tip` → `&& base.is_empty()`): a_zero_commit_worktree_is_kept... FAILED (red2-zero-commit.log); restored, cmp clean.
  - red3 (`since = now - 2h` → `now + 2h`): a_merged_worktree_changed_within_2_h... FAILED (red3-quiet-2h.log); restored, cmp clean.
  - red4 (remove_item owner check and drain foreign-file check off): a_target_of_another_user_is_left_and_never_moved FAILED at the "another user" log assert (aside still refused it: defense in depth, nothing moved) + drain_leaves_a_file_of_another_user... FAILED (`Done { unlinked: 6 }`) (red4-foreign-uid.log); both files restored, cmp clean.
  - red5 (confinement `if !confined` off): user_folders_are_never_touched (outside/target removed) + a_hostile_gitdir_naming_a_home_folder_is_never_a_worktree (home/target removed) FAILED (red5-user-folder.log); restored, cmp clean.
- step 7: gate. fmt --check failed on janitor.rs (3 hunks, fixed by Edit) and janitor_tests.rs (layout only: `rustfmt --emit stdout` of that one file into the scratchpad, header stripped, diff read = whitespace/line breaks only, cp'd in); fmt --check clean. clippy.log: collapsible_if (janitor.rs (c) block → let-chain) and unnecessary_cast (fsx.rs owner seam); fixed, fmt clean, clippy rerun (clippy2.log). `|| true`/`&& false` grep: empty on `git diff -U0` (170 lines) and on janitor.rs, janitor_tests.rs.

- step 8: lib.log full `-p vr-ide --lib`: 2687 passed, 3 failed, 15 ignored (ai::usage::tests::status_command_quotes_paths_for_the_shell, blame_column_tests::a_file_over_the_cap_says_too_large_once, syntax_tests::a_frame_cut_by_the_query_budget_asks_for_one_follow_up); none of them or their subjects is in the DC2 diff; each green alone 3/3 (flake1-3.log) → load flakes per gate 34. vr-config.log 45+31+8+0 passed. integ.log hook_roots 9, no_vr_team 2, remote_guard 15 passed. Free disk 30 GB. Nothing left running.

## Gate

| Check | Command (all via run-heavy.sh except fmt and grep; logs in qa-artifacts/DC2/) | Result |
|---|---|---|
| fmt | `cargo fmt --manifest-path …/dc2/Cargo.toml --all --check` | clean (after the layout fixes of step 7) |
| clippy | `cargo clippy --manifest-path … --target-dir …/target-dc2 --workspace --all-targets -- -D warnings` | clippy2.log: `Finished` 0 warnings |
| cleanup tests | `cargo test … -p vr-ide --lib cleanup::` / `cleanup::janitor::` | t2.log 97 passed; t3.log 27 janitor passed (incl. git_behaves_as_the_janitor_expects) |
| lib | `cargo test … -p vr-ide --lib` | lib.log 2687 passed / 3 failed (load flakes outside the diff, 3/3 alone: flake1-3.log) / 15 ignored |
| vr-config | `cargo test … -p vr-config` | vr-config.log 45, 31, 8, 0 passed, 0 failed |
| integration | `cargo test … -p vr-ide --test remote_guard --test hook_roots --test no_vr_team` | integ.log 15 / 9 / 2 passed |
| disabled-condition grep | `git diff -U0 --output=<scratch>` then `grep -nE '\|\| true\|&& false'` on it and on janitor.rs, janitor_tests.rs | empty |
| red proofs | red1-5 logs (step 6) | 5/5 red then restored, cmp clean |

### Rule compliance (per ID)

| ID | Rule text (quoted) | Status | Evidence |
|---|---|---|---|
| AC-T12 | "with a merged worktree holding a 1 GB target, a fresh qa-artifacts target older than 2 h and a dirty unmerged worktree, one janitor pass removes the first two, keeps the dirty worktree and its target, logs both removals and shows one notice; a target with a running process inside is kept; below the floor the young qa target goes too." | pass | ac_t12_one_pass_removes_the_merged_target_and_the_old_qa_target_and_keeps_the_rest (64 MiB stand-in for 1 GB), a_pass_that_freed_something_shows_one_notice, a_target_with_a_running_process_inside_is_kept, below_the_floor_the_young_qa_target_goes_too; plan B2 "zero-commit worktree in AC-T12 tests": a_zero_commit_worktree_is_kept_although_master_contains_its_tip (red2) |
| D127 | "Phần dọn dẹp ổ đĩa nên để vr-ide tự watch và tự làm trong lúc ide đang sử dụng chứ không phải nhờ AI" | pass | default body `janitor::run` in cleanup/mod.rs, run by the DC1 tick gate; the_janitor_body_of_every_window_is_this_one |
| D128 | "the auto/ask/off split per category and thresholds 7 d / 14 d / 30 d" (confirmed) | pass | team category is auto|off (`cleanup.team`); DC1 test input_within_30_s_defers_the_janitor_and_off_turns_it_off; no system category touched by DC2 |
| D129 | "Automatic = only the team's output (P4-5). System categories: welcome-screen Disk Cleanup view ... removal only after confirm" | pass | janitor targets only `<repo>/.claude/worktrees/*` targets/worktrees, `qa-artifacts` target folders and `<state>/team/.tmp-*`; user_folders_are_never_touched (red5) |
| D147 | "a process of another uid does not count; a same-uid process whose cwd, root or fds cannot be read makes every candidate target incomplete, so nothing is removed for that target" | pass | `used()` = procscan InUse with `complete` (DC1 procscan); janitor keeps on incomplete: a_target_with_a_running_process_inside_is_kept; DC1 procscan tests in t2.log |
| D148 | "the janitor accepts a same-uid /proc refusal only when /proc/<pid>/status shows the kernel's own reason ... AND the command line is readable" | pass (DC1 code reused unchanged) | production `run` uses `procscan::scan`; DC1 tests procscan_counts_* green in t2.log |
| D149 | "a kernel-marked same-uid process ... counts as not using a target only when argv[0] is absolute, or a bare name resolved under /usr, /bin, /sbin or /lib*" | pass (DC1, unchanged) | plain_start_needs_an_absolute_or_system_program_and_no_relative_argument green |
| D150 | "(a) ... single "(word)" ... (b) An unknowable cwd makes the whole scan incomplete ... (c) The registry write retries every 5 s. (d) Only windows with a local root write the shared input stamp." | pass (DC1, unchanged) | a_systemd_helper_counts_only_under_a_plain_parent, a_registry_entry_that_failed_to_write_is_written_again green; janitor keeps when registry incomplete: `open.complete` check in check_worktree |
| D151 | "S10a split by size ..." | n-a | not a cleanup decision |
| D152 | "D-R1-4 no disk-cleaned section until cleanup records exist (DC2+)" | n-a | DC2 writes the log lines R1 may read later; no report change here |
| D153 | "a window holding an SSH session is local in the new model and its janitor serves only local roots (D127). DC2 keeps the janitor to local roots." | pass | `team_repos(ctx.roots)` gets the window's local roots only; a_remote_window_tick_does_nothing green |
| D154 | "the run report covers this run only ..." | n-a | report row, not DC2 |
| D155 | "DC2 may touch cleanup/mod.rs, fsx.rs, DC1 tests.rs and place_audit_tests.rs beyond its row ... Plugin clone leftovers use team::cleanup_with ... git status in team worktrees runs the repo own filters" | pass | files changed are exactly these plus the row's files; (c) = `team::cleanup_with` in `run` |
| USER-4 | "vr-ide stays self-contained — never change other applications or system settings ... vr-ide adapts instead" | pass | no settings/config file edited; git called with `-c` flags per call, `.git/info/exclude` never edited |
| USER-8 | "the team ... checks for and cleans leftover build output by itself ... Only the team's own build output and worktrees are removed, never user data or caches outside the project." | pass | worktree confinement + `.ai-dev-team/` repo test: a_repo_without_the_team_folder_is_not_looked_at, user_folders_are_never_touched (red5), a_hostile_gitdir_naming_a_home_folder_is_never_a_worktree (red5) |
| USER-13 | "vr-ide code is the primary decision maker. Every decision that code can make deterministically ... is made by vr-ide code" | pass | every keep/remove decision is code (reflog, merge-base, 2 h walk, procscan, owner); no prompt, no model |
| D125 | "A task keeps its target dir until it is merged or abandoned, unless free disk is below the 20 GB floor ... QC and reviewers never read the user's real vr-ide account, credential or state stores" | pass | worktree targets only after merged + ≥ 1 own commit (red1, red2); tests use temp dirs/repos only; this session read nothing under accounts, ~/.claude or ~/.ssh (run-heavy.sh only executed) |
| SEC-C1 | "data loss: ... B2 janitor rules; ignored-only worktree removal; ... in-use and open-root (both ways) blocks; rename aside" | pass | B2: red1/red2/red3 tests; m8: a_merged_worktree_with_untracked_files_loses_only_its_target; open root: a_worktree_open_in_a_window_is_kept; no `rm`/`--force` argv (grep empty); removal = fsx aside + drain |
| SEC-C2 | "privilege: allowlist; sudo/doas/pkexec/setuid refused" | pass | git found only on absolute PATH entries (`find_git`); no sudo string; child via prio at nice 19 |
| SEC-C3 | "injection: argv only; leading `-` paths rejected; ... strict capped parsing; cwd = state dir; M5 env" | pass | argv only, no shell; ref args are shas checked by `is_sha` or `refs/heads/…` names from git's own output, paths are absolute (confined under the repo), so none starts with `-`; `-z` porcelain parse (worktree_list_porcelain_is_parsed_with_odd_paths), stdout cap 1 MiB, cwd `<state>/cleanup`, `dropped_env` |
| SEC-C4 | "symlinks/TOCTOU: NOFOLLOW, same device; dev/ino/uid compare then rename aside NOREPLACE; drainer never follows links" | pass | targets must be real folders (lstat); linked target in user_folders_are_never_touched untouched; owner checks: red4 (a_target_of_another_user_is_left_and_never_moved, drain_leaves_a_file_of_another_user_and_reports_the_folder_left) |
| SEC-C5 | "concurrent instances: run.lock flock, registry, dead-pid trash recovery" | pass (DC1) | janitor runs inside the DC1 pass under run.lock; `fsx::unlist` after a done drain |
| SEC-C6 | "hostile repo: no repo file configures cleanup; worktrees confined to .claude/worktrees/; git without hooks/fsmonitor, GIT_* cleared; test: .git/worktrees/x/gitdir → $HOME" | pass | every_git_call_turns_off_hooks_and_fsmonitor_and_takes_no_optional_lock; a_hostile_gitdir_naming_a_home_folder_is_never_a_worktree; a_worktree_whose_git_file_points_out_of_the_repo_is_kept |
| SEC-C7 | "remote docker: endpoint unix:// via `docker context inspect` only" | n-a | no docker in DC2 |
| SEC-C8 | "children: no SIGSTOP ...; wall limits, PDEATHSIG via shim, procscan deadline" | pass | `Pass::git` via prio/watchdog shim, wall min(10 s, child wall), no SIGSTOP |

Counts: pass 20, n-a 4.

## HAND-OVER (1)

### Builds?
- The vr-ide lib target compiled up to the test module; `cargo test --lib` fails on the single E0599 above. Fix: add `use crate::cleanup::probe::Clock;` to the imports of crates/vr-ide/src/cleanup/janitor_tests.rs. Not yet seen: clippy, fmt, a green test run.

### Done, file by file (all unstaged; master backups of the three changed DC1 files in qa-artifacts/DC2/orig/)
- crates/vr-ide/src/cleanup/janitor.rs (new): `Done {freed, removed, left, log}`; `Env {in_use, plugin_tmp}` (fakes in tests); `run` (production: real `procscan::scan`, `team::cleanup_with` for `<state>/team/.tmp-*` leftovers = (c)); `run_with` order (a) worktree targets, (b) QA targets, (c) plugin leftovers, (d) `git worktree remove`; `team_repos` (nearest ancestor with a `.git` folder that also holds `.ai-dev-team/`, no links); `find_git` (absolute PATH entries only); `git_argv` (`-c core.hooksPath=/dev/null -c core.fsmonitor=false --no-optional-locks`); `dropped_env` (GIT_*, CARGO_TARGET_DIR, ... per plan §2/m12); `parse_worktrees` (`--porcelain -z`); `Pass::git` (prio::command at nice 19 below the shim, cwd `<state>/cleanup`, stdin null, stdout through `std::io::pipe` capped at 1 MiB, wall min(10 s, child_wall)); `Pass::worktrees` (main = `symbolic-ref -q HEAD`, detached → keep all, logged once (m13); first list entry must be the repo); `check_worktree` (not bare/locked/prunable; parent exactly `<repo>/.claude/worktrees` with no link; `admin_dir` must be a real folder in `<repo>/.git/worktrees/` (SEC-C6); branch: `has_own_commit` via `reflog show --format=%H%x09%gs`, oldest must be "branch: Created from" (else expired → keep, m11), tip ≠ base (zero-commit kept); detached: `detached_commit` needs a "commit" line in admin logs/HEAD; `merge-base --is-ancestor tip main`; registry incomplete or an open root inside → keep; `quiet` 2 h walk, 20k budget, skips top-level `target*` folders and the QA folder (M8), plus admin HEAD/index/logs/HEAD; process scan last, taken once per pass, lazily); `targets_of` (top-level real `target*` folders); `qa` (`<task>/`, `<task>/qc/`, `<task>/merge/`, names `target` / `target-*`, age from walk newest + own mtime, partial = young, below floor any age); `remove_item` (owner ≠ euid → Left, in use → Kept, walk foreign → Left, plan line, aside + drain, `fsx::unlist` after Done, Stopped → ends the pass); `remove_worktree` (`status --porcelain --ignored -z` must be empty, plan line with quoted argv, `worktree remove` without --force); `size_label`.
- crates/vr-ide/src/cleanup/janitor_tests.rs (new): 27 tests listed in step 2 (fixtures: temp git repos only, `git` helper clears GIT_*, `age()` sets mtimes 3 h back).
- crates/vr-ide/src/cleanup/mod.rs: `pub mod janitor;`; `JanitorBody` returns `janitor::Done`; `no_janitor` returns Default; `PassReport.done`; `janitor_pass` stores it; `Cleanup.notice` set in `finish` when `done.removed > 0`; default body `janitor::run`; `tick` calls `finish` first, then `show_notice` (one info notice, key `cleanup.janitor_freed`), returns `shown` instead of `false`.
- crates/vr-ide/src/cleanup/fsx.rs: `pub fn owner(&Stat)` (test seam OWNERS), used in aside (replaces the inline seam), walk foreign flag, drain `open_own`; drain leaves a file of another uid (`Failed "a file of another user inside"`, DC1 QC note default); `pub fn unlist(state, path)`.
- crates/vr-ide/src/cleanup/tests.rs (DC1): `endless` and `counting_body` return `janitor::Done::default()`.
- crates/vr-ide/src/i18n/en.toml, vi.toml: `[cleanup] janitor_freed`.
- crates/vr-ide/src/place_audit_tests.rs: `"cleanup/janitor.rs"` row with reason (deviation, like DC1).

### Half-done
- janitor_tests.rs: missing `Clock` import (above). The test expectations rest on assumptions not yet seen running: the `worktree add -b` reflog subject starts with "branch: Created from"; `git worktree list` prints the canonical repo path first; a `git worktree add --detach` leaves no "commit" line in admin logs/HEAD.

### Left
1. Fix the import; run `cleanup::` (janitor tests + DC1 tests; DC1 tick tests now run the real body, which returns at once without a team repo).
2. Red proofs (copy, mutate, cp back, cmp) for: never-merged with commits kept (drop the merge-base check), zero-commit (drop `base == tip`), 2 h quiet (QUIET→0 or the `> since` test), foreign uid (drop the owner check in `remove_item` / the drain file check), user folder never touched (drop the confinement check).
3. Gate: fmt --check, clippy -D warnings, `-p vr-ide --lib`, `-p vr-config`, `--test remote_guard`, `--test hook_roots`, `--test no_vr_team`, the `|| true` / `&& false` grep on the diff and on the new untracked files, flakes per gate 34.
4. Per-ID rule table (AC-T12, D127–D129, D147–D153, USER-4/8/13, D125, SEC-C*).

### Open points for the leader
- Deviations from the row's file list: mod.rs (JanitorBody signature, notice), fsx.rs (owner/unlist/drain foreign file), DC1 tests.rs (2 bodies), place_audit_tests.rs.
- (c) reuses `team::cleanup_with` (`<state>/team`), not `plugin_src::cleanup` (that one needs the run pins to keep snapshots); snapshot `.tmp-*` stays with the existing start-time cleanup.
- Residual: git `status` may run clean filters a repo config names (same trust as the user's own git); `--no-optional-locks` keeps it from writing the index.
- Nothing left running (the background test run exited).

## Fix round 1

Findings: review_DC2.md (1 blocker, 2 major, 6 minor). Logs and red-proof copies: qa-artifacts/DC2/fix1/.

### Progress
- f1: read review_DC2.md, HAND-OVER + Gate, D153/D155/D157, janitor.rs, janitor_tests.rs, the mod.rs/i18n diff, team.rs lock + cleanup_with, fsx aside/drain, procscan uses, registry OpenRoots. Free disk 25 GB (at the floor of the brief, not below; target-dc2 is 6.8 GB and only grows incrementally). Plan: head-log reach check (blocker) in check and again in (d); fresh process + window check (Env.open_roots seam) right before every aside and every `worktree remove`; team/ branch only (D157), detached never; `commit` subject; quiet() refuses foreign; notice by freed/no-bytes keys; (c) via new `team::cleanup_by` (lock held only for scan + move aside, bounded, stop-aware, plan line first; drain after the lock is released); fixture git isolated from user config.
- f2: code + tests written. team.rs: `cleanup_with` now calls new `cleanup_by(…, go, remove_one)` (same behaviour for start cleanup), `ASIDE_HOLD` 1750 ms. janitor.rs: D157 branch rule, `head_log_held` (rev-list of every sha in admin logs/HEAD, both columns, `--not --branches --tags`), `head_state` snapshot rechecked in (d), `has_own_commit` needs a `commit` subject, `quiet` refuses `sum.foreign`, `busy()` = fresh `open_roots` + fresh process scan right before every aside / `worktree remove` (scan no longer cached), `leftovers()` for (c) (skip < 3 s left, plan line, aside under the lock, drain after), `drain_aside` helper; `detached_commit` removed (detached never team output). mod.rs/en/vi: notice keys `janitor_freed`/`janitor_removed` + plural `janitor_items_one`/`janitor_items`. Tests: fixture git with HOME=<tmp>/git-home, GIT_CONFIG_GLOBAL=/dev/null, GIT_CONFIG_NOSYSTEM=1, XDG_CONFIG_HOME dropped; 15 new tests. First run in background (fix1/t1.log).
- f3: STOPPED on the disk rule. Free disk dropped to 24 GB (24057 MB) while my run was still queued in run-heavy (both slots held by other agents: s10a lib test, r1 clippy); my run never started compiling (t1.log shows only the slot wait; target-dc2 still 6.8 GB). Background task stopped by its id. Nothing compiled or run for fix round 1 yet; no red proof taken yet.

- f3b: process slip: one no-op `python3 -` command (empty stdin, file path as argv; nothing read or written) was sent while editing team.rs; not repeated.
- f4 (resume): leader cleared space, free disk 29 GB; D158 confirms the team.rs change. `cleanup::` run in background (fix1/t1.log).
- f5: t1.log one compile error (`VecDeque::last` → `back`), fixed. t2.log `cleanup::` 113 passed, 0 failed. Free disk 26 GB. janitor.rs backed up to fix1/red/janitor.rs.orig; red1 (head_log_held returns Ok when the log names commits) running → fix1/red1-head-log.log.
- f6: red1: a_commit_left_behind_by_a_detached_head_keeps_the_worktree FAILED (41 passed, 1 failed); restored, cmp clean. red2 (scan and open list cached per thread, as the old once-per-pass capture): a_build_started_in_a_second_worktree…, a_process_started_between…, a_window_opened_mid_pass… FAILED (+ a_target_with_a_running_process_inside_is_kept, whose later passes reuse the cache); restored, cmp clean. red3 (any refs/heads/ branch accepted) running.
- f7: red3: only_a_worktree_on_a_team_branch_is_team_output FAILED (41/1); restored, cmp clean. red4 (process line of `busy` off): a_build_started…, a_process_started_between…, a_target_with_a_running_process_inside_is_kept FAILED (39/3); restored, cmp clean. red5 (window line of `busy` off) running.
- f8: red5: a_window_opened_mid_pass…, a_worktree_open_in_a_window_is_kept FAILED (40/2); restored, cmp clean. red6 (`admin_dir` parent check off): a_gitdir_outside_the_admin_folders_keeps_the_worktree FAILED (41/1); restored, cmp clean. All mutations used Edit; every restore was a cp from fix1/red/janitor.rs.orig plus cmp. fmt --check: 6 layout hunks (team.rs 1, janitor.rs 2, janitor_tests.rs 3) fixed with Edit, then clean (fix1/fmt2.log). Free disk 35 GB. clippy running (fix1/clippy.log).
- f9: clippy.log: type_complexity on `Env::plugin_tmp` → `PluginTmp` alias; fmt clean (fmt3.log); clippy2.log `Finished`, 0 warnings. lib.log: 2701 passed, 4 failed, 15 ignored. Mine: i18n_tests::every_english_entry_is_used + every_key_a_call_site_names_has_an_english_entry ("cleanup/mod.rs line 490: the key is not a string literal"), fixed: `show_notice` now calls tf with literal keys in each branch; fmt clean (fmt4.log). Not in the diff: orch::watchdog::tests::stall_tick_kills_only_the_silent_child_and_leaves_others, remote_lifecycle_tests::remote_lifecycle_disconnect_ends_terminals_helper_and_master_and_goes_local, rerun alone with i18n_tests + cleanup:: (fix1/rerun1.log).
- f10: rerun1.log 133 passed, 0 failed (i18n_tests, cleanup::, both outside-diff tests). vr-config.log 45/31/8/0 passed. integ.log hook_roots 9, no_vr_team 2, remote_guard 15 passed. lib2.log (after the i18n fix): 2702 passed, 3 failed, 15 ignored; i18n green; failures outside the diff: blame_column_tests::a_file_over_the_cap_says_too_large_once, git_tests::git_never_runs_on_the_ui_thread, orch::tools::tests::agents::agent_views_never_wait_for_a_reader_or_a_send. Grep `\|\| true|&& false` on `git diff -U0` (fix1/diff-U0.txt, 1173 lines): empty. No RED marker left in janitor.rs. Flake check of the 5 outside-diff failures (lib + lib2) running ×3 (fix1/flake1-3.log). Free disk 32 GB.
- f11: flake1/2/3.log each 5 passed, 0 failed → load flakes per gate 34 (none is in the diff, none touches cleanup or team). Gate complete. Nothing left running.

### Gate (fix round 1; logs in qa-artifacts/DC2/fix1/)

| Check | Result |
|---|---|
| `cargo fmt --all --check` | clean (fmt4.log, after the layout fixes of f8/f9) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clippy2.log `Finished`, 0 warnings |
| `cleanup::` | t2.log 113 passed; rerun1.log 133 passed (with i18n_tests) |
| full `-p vr-ide --lib` | lib2.log 2702 passed / 3 failed (load flakes outside the diff) / 15 ignored; lib.log's 2 other outside-diff failures also flakes; flake1-3.log 5/5 ×3 |
| `-p vr-config` | vr-config.log 45 / 31 / 8 / 0 passed |
| `--test remote_guard --test hook_roots --test no_vr_team` | integ.log 15 / 9 / 2 passed |
| `\|\| true` / `&& false` grep on `git diff -U0` | empty (diff-U0.txt, 1173 lines) |
| red proofs | red1–red6, each red then restored from red/janitor.rs.orig, cmp clean |

### Findings → fix → proof

| Finding | Fix | Test (red proof) |
|---|---|---|
| blocker: reflog-only commits lost | `head_log_held` in check and in (d); `head_state` snapshot in (d) | a_commit_left_behind_by_a_detached_head_keeps_the_worktree (red1); a_worktree_whose_head_log_commits_are_all_held_is_removed; a_left_behind_commit_held_by_a_tag…; a_worktree_without_a_head_log_is_kept |
| major: stale process/window snapshot | `busy()` fresh before every aside and `worktree remove`; (d) = HEAD check → reflog → status → busy → remove | a_build_started_in_a_second_worktree…, a_process_started_between…, a_window_opened_mid_pass… (red2); an_unreadable_window_list_keeps_everything |
| major: D157 user worktrees | `refs/heads/team/` only; detached never | only_a_worktree_on_a_team_branch_is_team_output (red3); a_detached_worktree_is_never_the_teams… |
| minor: fast-forward only | `commit` subject required | a_branch_only_fast_forwarded_is_not_own_work |
| minor: foreign file in worktree | `quiet()` errs on `sum.foreign` | a_worktree_holding_a_file_of_another_user_is_kept |
| minor: "freed 0 B (1 items)" | `janitor_freed` / `janitor_removed` + plural `janitor_items_one` / `janitor_items` (en, vi) | the_notice_never_reads_freed_0_b_and_counts_items_properly |
| minor: (c) lock | `team::cleanup_by` (D158): lock only for scan + move aside, `ASIDE_HOLD` 1750 ms, stop/box aware, skipped < 3 s, plan line first, drain after release | plugin_leftovers_are_moved_aside_under_the_lock_and_drained_after_it (a launch gets the shared lock before any drain), plugin_leftovers_wait_when… |
| minor: fixture git config | HOME=<tmp>/git-home, GIT_CONFIG_GLOBAL=/dev/null, GIT_CONFIG_NOSYSTEM=1, XDG_CONFIG_HOME dropped | all fixtures |
| minor: missing red proofs | process (red4: 3 tests), open window (red5: 2 tests), admin folder (red6) | a_gitdir_outside_the_admin_folders_keeps_the_worktree (new, red6) |

### Rule compliance delta (fix round 1)
| ID | Status | Evidence |
|---|---|---|
| B2 (plan) | pass | red1, red2, red4 |
| D127 / D129 / USER-8 / D157 | pass | red3; user worktrees kept |
| D155 / D158 | pass | team.rs `cleanup_by` confirmed by D158; `cleanup_with` behaviour at start unchanged (team tests in lib2 green) |
| SEC-C1 | pass | red1, red2, red4, red5; foreign file test |
| SEC-C6 | pass | red6 |
| USER-13 | pass | every new keep/remove decision is code |
| D125 | pass | nothing read under accounts, ~/.claude or ~/.ssh (run-heavy.sh only executed) |
Counts this round: pass 7, n-a 0.

Changed files this round (unstaged): crates/vr-ide/src/cleanup/janitor.rs, crates/vr-ide/src/cleanup/janitor_tests.rs, crates/vr-ide/src/cleanup/mod.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml, crates/vr-ide/src/ai/team.rs.

### HAND-OVER (fix round 1)
- Code and tests for all 9 findings are written, unstaged, NOT yet compiled. Files: crates/vr-ide/src/cleanup/janitor.rs, crates/vr-ide/src/cleanup/janitor_tests.rs, crates/vr-ide/src/cleanup/mod.rs (`show_notice` keys), crates/vr-ide/src/i18n/en.toml, vi.toml (4 keys in `[cleanup]`), crates/vr-ide/src/ai/team.rs (new `cleanup_by` + `ASIDE_HOLD`; outside D155's list: leader to confirm).
- Next: once free disk ≥ 25 GB, run `cleanup::` (expect compile fixes), then red proofs into fix1/red/ by copy → Edit mutation → cp back → cmp: (1) `head_log_held` call in check_worktree and (d) off → a_commit_left_behind_by_a_detached_head_keeps_the_worktree; (2) cache the scan / open list once per pass → the three mid-pass tests; (3) D157 match arm accepting any branch → only_a_worktree_on_a_team_branch_is_team_output; (4) `busy` process line off → a_target_with_a_running_process_inside_is_kept; (5) `busy` window line off → a_worktree_open_in_a_window_is_kept; (6) `admin.parent() !=` check off → a_gitdir_outside_the_admin_folders_keeps_the_worktree. Then the full gate.
- New tests: a_detached_worktree_is_never_the_teams…, only_a_worktree_on_a_team_branch_is_team_output, a_commit_left_behind_by_a_detached_head_keeps_the_worktree, a_worktree_whose_head_log_commits_are_all_held_is_removed, a_left_behind_commit_held_by_a_tag…, a_worktree_without_a_head_log_is_kept, a_branch_only_fast_forwarded_is_not_own_work, a_worktree_holding_a_file_of_another_user_is_kept, a_build_started_in_a_second_worktree…, a_process_started_between_the_targets_and_the_worktree_removal…, a_window_opened_mid_pass…, an_unreadable_window_list_keeps_everything, plugin_leftovers_are_moved_aside_under_the_lock_and_drained_after_it, plugin_leftovers_wait_when…, the_notice_never_reads_freed_0_b…, a_gitdir_outside_the_admin_folders_keeps_the_worktree; git_behaves_as_the_janitor_expects facts 3–4 rewritten.
- Nothing left running.

## QC adoption and merge check
- Merge of master (c0191a8) into team/dc2: i18n conflicts resolved in vi.toml AND en.toml (both were UU) by keeping the `[cleanup]` block and master's `[run_report]` block; no markers left. `git add` / `git commit` were REFUSED by the ai-dev-team guard hook ("only the leader commits"), so the merge is still in progress: the leader must `git add crates/vr-ide/src/i18n/vi.toml crates/vr-ide/src/i18n/en.toml` and commit. Step 3b (vi wording) is in vi.toml and so goes into that merge commit.
- QC's 9 tests adopted into crates/vr-ide/src/cleanup/janitor_tests.rs (`#[ignore]` and `qc_dc2_` prefix removed, assertions kept, QC-FRESH debug block and the other QC eprintln lines dropped; `qc_counting_body`/`QC_RUNS` renamed `counting_body`/`BODY_RUNS`). The vi assertion is now `(2 mục)`.
- (a) `plugin_leftovers_wait_when…`: `go` is now `held < team::ASIDE_HOLD` (as in production); the removal sleeps past the hold so the cutoff is what stops the second removal (calls == 1, removed 1, kept 2 incl. this process's own `.tmp-`).
- (b) vi: `janitor_items_one` = "1 mục", `janitor_items` = "{count} mục"; the notice keeps the single "đã xoá"/"đã giải phóng". Test `the_notice_never_reads_freed_0_b…` updated (one "đã xoá" in the sentence). en.toml unchanged in wording.
- Residual: `own_refs_none` in janitor.rs runs `git -C <wt> for-each-ref refs/worktree refs/bisect` after `head_log_held`; anything printed keeps the worktree. Test `a_worktree_holding_a_ref_of_its_own_is_kept` (refs/worktree/keep and refs/bisect/bad). Red proof: green copy at qa-artifacts/DC2/merge/janitor.rs.green; call removed by Edit -> test FAILED ("refs/worktree/keep keeps it", worktree removed); cp back, cmp clean; green in `cleanup::` run.
- Merge check (target-dc2): `cargo fmt --all --check` clean (after hand-fixing 4 spots in the new code); clippy `--workspace --all-targets -D warnings` exit 0; `cleanup::` 123 passed; `-p vr-ide --lib` 2736 passed, 1 failed = blame_column_tests::a_file_over_the_cap_says_too_large_once (gate 34 flake: passes 3/3 alone; `git diff master...HEAD` does not touch that file); vr-config 45+31+8 passed; remote_guard 9, hook_roots 2, no_vr_team 15 passed; grep `\|\| true|&& false` on `git diff -U0 master...HEAD` and on `git diff -U0 master` both empty. changed.txt in qa-artifacts/DC2/merge/.
- Nothing left running.
