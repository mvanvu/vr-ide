# Handoff — 2026-12-02 16:22 (stopped by user, D212)

Plugin ai-dev-team 1.0.51, batch build mode (COST-38, USER-20 amended): tasks write code + one queued `cargo check` in their own target; reviewers read only; one build + test gate per batch, one heavy command at a time (heavy_slots 1).

## Branches (all pushed)
- master 530c68e — unchanged code; only team files committed on top.
- team/batch (worktree .claude/worktrees/batch) 9dd045f = master + AW-3, W1b, M11, M6b, FL14, AW-4, M9, AW-5. Reviewed, NOT built or tested.
- team/ssh-ws (worktree .claude/worktrees/ssh-ws) dba29f4 = S10a, S10a2, S10a3, S11, S12, S10b, master sync (d7ff9cd), S15, S13a. Reviewed, NOT built or tested.
- Other team/* branches are the merged task branches (kept for history).

## Next session, in order
1. Gate 1 (D206): merge team/ssh-ws into team/batch (AW-5 deleted ai_away_auto_tests.rs which S13a/S15 edited — keep the deletion; check `git grep -n 'app.away\|ai::away'` is empty after the merge). Then on team/batch, one at a time via run-heavy, target qa-artifacts/gate1/target:
   - `cargo fmt --all` then `cargo fmt --all --check` (D208)
   - `cargo build --workspace --all-targets`
   - related sets first: remote_guard (`--test-threads=1`, hang suspect `session_saves`, run it first alone), place_audit, remote_lifecycle, forget, monitor_approve, team_cmds, claude_screen, roots, run_log, orch_monitor, `-p vr-remote -- forget_uninstall`, `-p vr-config`, `--test hook_roots`
   - then the full `cargo test --workspace` once, then `cargo clippy --workspace --all-targets -- -D warnings`.
   - Expected reds: ~20 snapshot .snap.new from W1b + master sync (list qa-artifacts/W1b-merge/snap-new.txt), the AW-5 hand-edited vi palette snapshots.
   - Flake watch: M9 F4 `monitor_approve_quit_stops_the_check_and_joins_the_landing` (5 s QUIT_WAIT); FL13/FL14 dialog race tests.
   - Never-run steps (S13a): LOCAL delete (trash), LOCAL move prompt, LOCAL AI start keys in the mixed sweep.
2. Gate 1 fix round (one developer, fixes only), carrying: D197 (vr-remote e2e_drop.rs:186 `setsid sleep 994` watcher kills the setsid parent — subshell-job form), D213 (rforget.helper_in_use text en+vi), S13a optional doc of `ssh_step_may_start` ("only while a LOCAL AI session exists (D160)"), every gate failure.
3. QC walks after the gate (qc agent), then fast-forward master to team/batch.
4. Batch 2 (gate 2, final): S13b (call-site list in 04_dev_S13a.md), DC6 (needs S10a, now in batch), DC7, S14 (docs, threat model SEC-S1..S9, docs/remote.md:230 fence text), M12 (real-build P3 QC + docs), Q1 (quit asks one question, D199).
5. End of run: push master and team/*; Phase 5 final review; report.

## Held for the user
- Project CLAUDE.md still lists "answering or refusing prompts while the user is away" as a vr-ide code decision; away mode now belongs to the plugin (D203/D204). The leader does not edit CLAUDE.md.
- D126: should Forget SSH Target also touch known_hosts / keys? Code never touches ~/.ssh today.
- vr-ide install (not approved), D178 SEC-M1 live check, `cargo clean gc` probe, plugin change for a deterministic hang-up command (other repo).
- DC3 confirm-on-return: one real-docker BUILDX_BUILDER check.

## Decisions this segment
D185–D213 in decisions.md (key ones: D193/D194 batch mode + per-task targets, D202/D203 away mode removed from vr-ide — only the ai-dev-team shortcuts stay, D206 gate order, D212 stop + push).
