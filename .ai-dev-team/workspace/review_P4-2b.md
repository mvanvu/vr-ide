# Review P4-2b: prefix rename and removal of the built-in team copy

Verdict: APPROVED (3 minor findings, no blocker or major)

Scope: `git -C .claude/worktrees/p4-2b diff master...HEAD` (commit ab183ec, 96 files).

## Findings

1. [minor] crates/vr-ide/src/orch/worker.rs:2071-2075 (test), path at worker.rs:1381: no test shows the monitor refusing to start without a pinned run.
   Scenario: D-P4-2b-1 says a monitor with no pinned run does not start. Today only the task-worker path is tested (`*lock(&fx.env.run) = None` followed by `Worker::spawn`). If someone later adds a monitor-only fallback in `launch`, for example the old `team::ensure_locked` arm, the monitor would start on a snapshot nobody chose, and no test would fail. In production `spawn_monitor` has no caller yet (M6b), and the base `WorkerEnv.run` is `Default` (None, runtime.rs:135). So this path is the one that will run first.
   Fix: in the same test, after `*lock(&fx.env.run) = None`, assert that `Worker::spawn_monitor(&fx.env, &monitor_spec(&fx, Stage::Scan), …)` returns `Err(WorkerError::Plugin(_))` and that `count` is unchanged.

2. [minor] crates/vr-ide/tests/no_vr_team.rs:39-45 and 02_plan-p4.md:28: the grep test exempts the name by a pattern, not by name.
   Scenario: every occurrence directly after a `.` passes. The plan row asks for an exemption "by name: the legacy-dir constant and its migration tests". The constant only arrives in P4-3, so the pattern is the right interim choice (D-P4-2b-4). But the P4-3 row does not say that it must narrow the test. After P4-3, any stray `.vr-team` literal outside the migration would still pass.
   Fix (leader): add to the P4-3 row: "narrow tests/no_vr_team.rs: flag `.vr-team` too, except `LEGACY_STATE_DIR` and its migration tests by name; testdata/run-heavy.sh to `.ai-dev-team/local.md`".

3. [minor] Leftovers handed to the leader, which need a row so they are not lost:
   - The i18n `commands.team`, `team.err_busy/switch_busy/err_failed/starting/restore_kept` still say "team built into vr-ide" or "team copies". The dev notes give the replacement table and the pinned tests (ai_team_tests.rs:402,403,925,1394,1399).
   - The docs/commands.md `/team` row is held to the registry text (D-P4-2b-8).
   - `target-p4-2b/` is untracked and not covered by `.gitignore` (`target/` only), so a broad stage would pull in the build tree.
   Fix: put these on one leader row (i18n + commands.md together). Stage only the listed paths, as the notes say.

## Judged points
1. Removed set: matches the row. Everything gone lives under `assets/team/**`, including CHANGES.md, IMPORT, .gitignore, LICENSE and THIRD-PARTY-NOTICES, which covered only that tree. `build.rs` on master held only the team embed: every `cargo:` line was `rerun-if-changed` for the team tree or a team `warning`, with no env or link directive. Its `[build-dependencies] sha2` went with it, and sha2 stays a dev-dependency. Also removed: team_manifest.rs, tests/team_content.rs, check-team.py, and the writer (`ensure*`, `install`, `verify*`, `move_aside`, `Node`). The `TeamError::Unverified` arm was removed in team.rs and in plugin_src.rs. No production reference is left: `team::ensure|content|hash|PLUGIN`, `team_manifest`, `MONITOR_AGENT` and `WorkerError::Team` have no hits. The remaining `check-team.py` and `assets/team` strings are test fixture text (mon_collect, mon_store, lifecycle glob cases, testdata boards). run-heavy.sh was moved, with one comment line changed (line 18), and is not removed.
2. Monitor launch (worker.rs:518-541): the argv is `--system-prompt MONITOR_PROMPT`, `--tools Read,Grep,Glob`, `--add-dir <snapshot>` followed directly by `--model`, so the variadic takes only the snapshot. There is no `--plugin-dir` or `--agent`. This matches P4-S1 (c) and D118-2: the prompt is vr-ide's own and the plugin is never used. The monitor refuses without a pinned run through `run_snapshot` (see finding 1 about the missing test). Argv size: the prompt is 7,047 bytes in one argument, far below MAX_ARG_STRLEN (128 KiB). It starts with `# Monitor`, never with `-`, and the test asserts that. `include_str!("../../../../assets/monitor/monitor.md")` resolves from src/orch to the repo root, and the argv test compares the full prompt through the NUL-separated record. Left for M5b:
   - (a) The init-event check that tools == {Read, Grep, Glob, report_findings} and that no `ai-dev-team@…` plugin loaded.
   - (b) Who pins the monitor's `PinnedRun`: the watched leader's run, since the base env has None (M6b wiring).
   - (c) The final choice between `--agents` JSON and `--system-prompt` (the spike).
   - (d) A real-claude QC run showing that SEC-M1 denials hold: Write, Bash and a Read of the credentials file.
   - (e) The leader tools `monitor_status` / `monitor_ack` and the rendering `untrusted monitor finding (evidence L<n>)`.
   - (f) M4's allowlist must match the prompt's plugin-root targets `skills/**` and `agents/**`.
   - (g) The brief must name the snapshot path the prompt refers to.
3. Agent check (worker.rs:1389-1400): the role comes only from the fixed `Agent` enum (developer, reviewer, qc), so the path is `<snapshot>/agents/<fixed>.md` and cannot escape. A missing file, or a file whose frontmatter names another role, means refusal before any spawn (red-proved). A missing snapshot is refused earlier, by `run_snapshot`. A worker cannot start without its role.
4. `plugin_dir_args` (team.rs:325-349): any process of the user with `--add-dir` naming a snapshot or copy component keeps that directory, but only while the process runs. It is the same trust level as `--plugin-dir`: only same-user processes, and the 0700 team folder. The extra values (positional words after `--add-dir`) can only add keeps; they never remove anything. `cleanup_with` still skips the whole pass when the scan is incomplete, timed out, or the lock is held. It unlinks symlinks without following them (tested), and it touches only top-level `<hex16>`, `.bad-*` and `.tmp-<dead pid>`, never `src`, `snap` or `runs` (tested). USER-14 holds. An old vr-ide build that is still running is protected by its lock and cmdline, and it rewrites its copy if the copy is missing.
5. Prefix: worker `--agent` uses `ai-dev-team:<role>` (P4-2a). `mon_detect` uses `Agent[ai-dev-team:` and "ai-dev-team guard", which matches upstream leader-guard.py ("ai-dev-team guard (…)"). The stream fixtures, monitor fixtures, boards and session_tests are renamed. The only dotted forms left are the state folder (P4-3), see finding 2.
6. START_WAIT (team_native_tests.rs:26) = `FIRST_WAIT` (= `plugin_src::FETCH_TIMEOUT`) + `WAIT`. It is bounded, no assertion changed, and the notes say plainly that 7 load attempts never went red.
7. Suppression: no added line contains `|| true`, `&& false`, `#[ignore]`, `should_panic` or `if false`. The run-heavy.sh content matches its source apart from the one comment.
8. USER-13: code makes every deterministic decision: the snapshot choice, the role check, the monitor's argv, tools and settings, the keep and remove decisions in cleanup, and the refusal without a pinned run. The model only judges and writes text.

## Rule check P4-2b
| ID | status | evidence |
|---|---|---|
| USER-13 | pass | point 8; worker.rs `launch`/`monitor_claude_args`, team.rs `cleanup_with` |
| USER-14 | pass | team.rs:449-490; test `team_cleanup_removes_every_unused_old_copy_and_keeps_used_ones_and_snapshots` |
| USER-4 | pass | no settings, permission or account files in the diff |
| D125 | pass | the diff reads no account store; I read none either |
| BASE-10 | pass | lib-full.log: 2388/1 (commands.md row reverted, then rerun ok), related filters, no_vr_team, remote_guard |
| BASE-11/24 | pass | worktree index clean (`git status --porcelain`: only `?? target-p4-2b/` after commit) |
| BASE-16 | pass | `plugin_fixture`, `declares_agent`, `run_snapshot` reused |
| TEST red | pass | red-A.log (6 red), red-B.log (4 red), no_vr_team red; flake not red, as declared |
| guard | pass | guard.log: fmt + clippy `-D warnings` ok |

## Files read
- crates/vr-ide/src/orch/worker.rs, ai/team.rs, ai/plugin_src.rs, ai/spawn.rs, ai/team_native_tests.rs, ai_team_tests.rs, session_tests.rs, place_audit_tests.rs, orch/heavy.rs, orch/runtime.rs, orch/mon_detect.rs, orch/mon_collect.rs, Cargo.toml, build.rs (deleted), tests/no_vr_team.rs, assets/monitor/monitor.md, testdata/run-heavy.sh, docs/team.md, docs/keymap.md: read
- ai/team_tests.rs: read (test inventory compared with master; the cleanup, symlink and lock tests read)
- orch/mon_digest.rs, mon_model.rs, mon_run.rs, testdata streams, monitor and boards: read (rename-only hunks)
- assets/team/** and tests/team_content.rs, team_manifest.rs: skipped, whole-file deletions (only checked that nothing outside them references them)
