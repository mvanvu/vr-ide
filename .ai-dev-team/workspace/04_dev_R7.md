# R7 vr-term: Terminal::attach (PtyLink / PtyControl), TermStatus::ConnectionLost, shared loops, fence on spawn cwd
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-ae4319f6bad09c6cc (branch worktree-agent-ae4319f6bad09c6cc).
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch (deferred: TaskStop, Monitor, ...), Artifact, Agent (not used, BASE-18), SubagentHandback.

## Progress
- worktree HEAD was b90dac5 (21 commits behind master, without R3/T3/T6/T8); clean tree fast-forwarded with `git merge --ff-only master` → 353efd1 (task base). No checkout/stash/commit.
- read: R7 row, plan "vr-term and vr-git seams", AC-R9, AC-R15 (D32), SEC-R8/D40, R3 notes, T3 alt.rs entry, terminal.rs, types.rs.
- resumed after ENOSPC: disk 48G free; files checked complete (link.rs 65 lines ends at AttachOptions, diff clean); master moved to a385479 but tree has uncommitted edits, base left at 353efd1.
- tests/attach.rs re-created (13 tests, fake PtyControl); running red.
- implemented attach (control field, Parts, spawn_thread, start_io, pipe_io, Root, link_wait_loop, fence check).
- tests/fence.rs written (5 tests).
- vr-ide addendum: 3 ConnectionLost arms (terminal_view.rs tab bar + status, ai/mod.rs exit_code → None).
- resumed after usage-limit stop (run 7): master a9ee530 has no change to vr-term, ai/mod.rs or terminal_view.rs since 353efd1; the 3 vr-ide arms still apply (same exhaustive matches on master). merge-tree HEAD vs master clean. Running tests.
- 14:2x attach 13/13 + fence 5/5 green; full vr-term green; guard green; vr-ide `terminal` + `ai_` filters green.
- red proof fence (BASE-3/51): `cp crates/vr-term/src/terminal.rs qa-artifacts/R7/terminal.rs.orig`, perl removed the `vr_core::fence::check` line → fence: 3 FAILED (decoy, relative/dotdot, trap) / 2 ok; `cp` back; `cmp` → identical (RESTORED-IDENTICAL). attach red was seen before the code (earlier session, see above).

## Files changed (repo-relative)
- crates/vr-term/src/link.rs (new): PtySignal, Foreground, PtyControl, PtyLink, AttachOptions
- crates/vr-term/src/terminal.rs: Parts / spawn_thread / start_io shared by spawn_with and attach; `control` field; Root enum; pipe_io; link_wait_loop; fence check first in spawn_with; signals/resize/foreground/pid via control
- crates/vr-term/src/types.rs: TermStatus::ConnectionLost, TermError::Fenced
- crates/vr-term/src/lib.rs: mod link + re-exports
- crates/vr-term/tests/attach.rs (new, 13), crates/vr-term/tests/fence.rs (new, 5), crates/vr-term/tests/common/mod.rs (`notify` helper)
- crates/vr-ide/src/ui/terminal_view.rs (2 arms), crates/vr-ide/src/ai/mod.rs (1 arm) — approved addendum
- .ai-dev-team/capabilities.md (index line)

## Master drift
Master a9ee530 vs base 353efd1: no change in crates/vr-term, crates/vr-ide/src/ai/mod.rs, crates/vr-ide/src/ui/terminal_view.rs; `git merge-tree --write-tree HEAD master` clean; master's exhaustive TermStatus matches are exactly the 3 arms touched (git grep). Not merged (brief).

## Commands (final code)
- `cargo test -p vr-term --test attach --test fence` → `test result: ok. 13 passed` / `test result: ok. 5 passed`
- `run-heavy.sh cargo test -p vr-term` → all binaries ok (31, 10, 13, 3, 1, 5, 1 (+1 ignored), 1, 6, 22, 0); 0 failed
- `run-heavy.sh cargo test -p vr-ide terminal` → `ok. 123 passed; 0 failed`; `run-heavy.sh cargo test -p vr-ide --lib ai_` → `ok. 150 passed; 0 failed`
- guard, parts as written: `cargo fmt --all --check` → FMT-OK (no output); `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile` (4 pre-existing unused-dependency manifest warnings in crates/vr-server/Cargo.toml — not mine)
- `rule-checks.sh related-tests R7` → vr-term tests (all ran), vr-ide ui/tests/ai_view_tests.rs + ai_changes_view_tests.rs (ran via `ai_` filter); other hits (vr-config, vr-git, vr-syntax, vr-core/tests/fence.rs, welcome_tests, preview, login_helper) match by generic file names (lib.rs/mod.rs/types.rs) or vr-core, which this task did not change — not run.
- Edit methods: Edit tool, one perl one-liner for the red-proof mutation only.

## Reuse
| Need | Looked in | Result |
|---|---|---|
| fence check on cwd | R3 notes, vr-core | reused `vr_core::fence::check` |
| emulator/reader/writer/marker/attention/alt-copy | crates/vr-term/src/terminal.rs | extended (Parts, start_io, Root shared by spawn_with and attach) |
| test notify helper | crates/vr-term/tests/common/mod.rs | extended (`notify`) |
| PtyControl seam | capabilities.md, plan vr-term section | new — no remote PTY seam existed; indexed in capabilities.md |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R9 | pass | (vr-term part) typing/paste/emulator replies, resize, colours over the link: attach.rs `attach_shows_output_and_sends_input_and_emulator_replies`, `attach_resize_goes_to_the_control_with_whole_window_pixels`; closing ends the group: `attach_drop_hangs_up_then_closes_both_pipes`, `attach_drop_kills_a_program_that_ignores_the_hangup`. Server side / login shell are other tasks. |
| AC-R15 | pass | (vr-term part, D32) `attach_connection_lost_keeps_the_screen_and_refuses_input_and_signals`; status texts terminal_view.rs tab bar " [connection lost]" and status " [ended: connection lost]"; "not connected" / restart after reconnect are R24's (D32) |
| SEC-R8 | pass | spawn_with checks `vr_core::fence::check(cwd)` before any disk access (terminal.rs spawn_with); fence.rs 5 tests, red-proven (3 FAILED without the line) |
| BASE-1 | pass | diff = vr-term files + 3 approved vr-ide arms + capabilities.md (`git diff --stat`) |
| BASE-2 | pass | API per plan vr-term section: `Terminal::attach(AttachOptions, SpawnExtras, PtyLink, Notify)`, PtyControl methods (link.rs) |
| BASE-3 | pass | attach.rs red before code (progress line); fence.rs red-proof above |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | test runs and clippy through run-heavy.sh; nothing started left running |
| BASE-6 | pass | English, why-comments only (terminal.rs, link.rs) |
| BASE-9 | pass | cwd validated by fence before use; Fenced error does not echo the server path (types.rs doc) |
| BASE-10 | pass | only vr-term tests + vr-ide filters for changed files + guard |
| BASE-11 | pass | no stash/checkout/restore; red proof via cp |
| BASE-14 | pass | all runs foreground through run-heavy / timeout; no waits |
| BASE-15 | pass | no process stopped; none started in background |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed; nothing in $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines above |
| BASE-24 | pass | no git add/commit/reset |
| BASE-25 | pass | guard parts as written, Commands section |
| BASE-32 | pass | D32 kept: no restart / reconnect logic in vr-term, ConnectionLost only keeps the screen |
| BASE-38 | pass | no formatter run that rewrites; `cargo fmt --all --check` only |
| BASE-46 | pass | all evidence produced after the last runtime change (red-proof restore cmp-identical) |
| BASE-51 | pass | `cmp crates/vr-term/src/terminal.rs qa-artifacts/R7/terminal.rs.orig` → identical |
| COST-1 | pass | heavy runs through run-heavy.sh, named test targets |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no polling |
| COST-4 | pass | no full-suite run (workspace tests not run) |
| COST-8 | pass | Edit tool; one perl one-liner for mutation; no python heredocs |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related-tests output in Commands |
| COST-13 | pass | backup copy in qa-artifacts/R7; no disk search |
| COST-16 | pass | outputs read via grep/tail summaries only |

n-a: BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted, no shared env) · BASE-20 (nothing removed) · BASE-21, BASE-22 (no secrets / new config names) · BASE-23 (one entry path per API: spawn_with, attach — both tested) · BASE-26 (not a rewrite) · BASE-27, BASE-30, BASE-31, BASE-39, BASE-42 (no shared data, containers, schema or test settings) · BASE-28 (own code only) · BASE-29, BASE-40, BASE-41, BASE-43 (no browser, outward write, credentials or access rules) · BASE-33 (no external system state) · BASE-34 (no blocked step) · BASE-35, BASE-36 (no USER rules / app scope change) · BASE-37 (not a runtime defect fix) · BASE-44 (no fake data adapter flow) · BASE-45 (leader-owned; AC texts read from 01_spec-remote.md) · BASE-47 (no fixed value) · BASE-48 (no machine state claim) · BASE-49 (no program probed) · BASE-50 (developer, not verifier) · COST-5 (no browser/server) · COST-6 (no UI sweep) · COST-7 (no API/DOM read) · COST-11 (no e2e) · COST-12 (leader) · COST-14 (no CI) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20, COST-21 (qc check set / re-check / classification: not this role)

## Quick pass 1
- Finding 1 (low, security): `Terminal::spawn_with` now uses `vr_core::fence::check_resolved` on the cwd (crates/vr-term/src/terminal.rs). Red first: new test `a_cwd_symlinked_out_of_the_fence_is_refused_and_nothing_runs` (crates/vr-term/tests/fence.rs) failed with the shell started (`Ok(Terminal ...)`); green after the change. fixed.
- Finding 2 (minor): `signal_group` drops the status lock before `control.signal`; a signal racing program exit is answered false by the control. `PtyControl::signal` doc in crates/vr-term/src/link.rs notes it runs on the caller's thread without a terminal lock, so keep it short. `foreground` was not called under that lock. fixed.
- Finding 3: left for R25.
- Commands: `cargo test -p vr-term --test fence --test attach` ok; `cargo test -p vr-term` all ok (fence 6 passed); `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh exit 0.
- Rule compliance: SEC-R8 pass (symlink decoy test above); other rules unchanged from the main notes.
