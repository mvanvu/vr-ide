# Review P2-16 (docs: docs/team.md, README.md, docs/keymap.md)

Verdict: CHANGES_REQUESTED (no blockers; 2 major wording fixes, rest minor). Commands, keys, env
names, paths, ignore lines, exit codes, worker flags and socket modes all match the code.
"Team: Import Board" and the P2-17 ask notice are not claimed as working (Import Board is absent).

## Findings

1. MAJOR docs/team.md, Board bullet ("the markdown wins: vr-ide imports it again ... never
   overwrites"): overpromises. orch/store.rs:131-135 (StoreError::ImportRefused) refuses the
   re-import while rows are in progress and points to "Team: Import Board", which is not a
   registered command yet (P2-17). Add: "while tasks are in progress the import is refused with a
   notice and the markdown is left as it is (a command for it comes later)". Do not name the command.
2. MAJOR docs/team.md, Board tab bullet ("a line for the leader's pending question"): the ask line
   is a placeholder only. ai/board_tab.rs set_ask has no non-test caller, so the pending question
   is never shown (P2-17). Say it is not shown yet, or drop the clause.
3. MINOR docs/team.md, Watchdog bullet ("stopped and its task marked stalled"): there is no
   "stalled" task status (orch/board.rs Status enum). The watchdog marks the run stalled
   (heavy.rs:60, 358; runtime.rs stalls) and kills its group; it shows in the Agent view. Reword to
   "stopped and shown as stalled in the Agent tab / heavy status".
4. MINOR docs/team.md "When it is on" / README: missing caveat that native orchestration is
   Linux only (orch/peer.rs header: "Linux only, like the rest of the orchestrator"; /proc, SO_PEERCRED).
   Say what happens elsewhere (prose path) or state Linux only.
5. MINOR docs/team.md "When it is on": the guard refusal of Edit/Write on board files has
   exceptions (assets/team/vr-team/hooks/leader-guard.py:20-24, 462-475): a board markdown with no
   board-<feature>.json beside it (first board, or a failed first import) stays writable by the leader,
   and notes-<feature>.md is never a board file. Consider "the board files vr-ide owns".
6. MINOR docs/team.md "Account switch", "never two workers' runs on one account lock": sloppy.
   accounts.rs holds one AccountLock per account in use and never a second hold on one account;
   workers on the same account share that one hold. Reword. Also missing the cap
   (switch::SWITCH_MAX in SWITCH_WINDOW, then the worker stays paused with a notice).
7. MINOR docs/team.md Security, "Agents never write settings files": absolute. The guard denies
   Edit/Write (leader-guard.py:634-652) and workers load no settings, but Bash by workers is
   covered only by the allowlist. Prefer "The guard denies ... and workers have no way to write one".
8. NOTE docs/team.md "Board tab ... It is read-only": true for every vr-ide, not only the
   second instance; the viewer caveat is correct as written. Board view with no `.vr-team/`
   and no legacy folder shows the empty state ("no board yet"); fine, not claimed otherwise.
9. NOTE docs/keymap.md rows: correct (palette only, no keys, remote refused via place table,
   `esc` closes). Agent row: `esc` closes the pane first, then the board (documented in team.md only; ok).
10. NOTE README.md: "Board tab and Agent tab (`Team: Show Board`, `Team: Show Agent`)" correct;
    "Local windows only" is still present; "a second vr-ide on the same repo works as before" correct.

## Verified against code (no change needed)
Commands/titles (commands/team.rs); Board keys up/down/page/home/end/esc/enter, Agent keys
left/right/tab/end-follow, click on tab bar (board_tab.rs, agent_tab.rs); remote refusal and
"window becoming remote stops it" (runtime.rs:11, place_tests); ignore lines (store.rs:45-47);
lock/viewer/off/failed notices (i18n team_native); worker tools (WORKER_TOOLS, bash_rules),
`--setting-sources=`; heavy env vars and exit 75/124/disk floor; merge gates, ff-only, integration
worktree, MAX_RETRIES; restart -> paused and TeamView (kind + task only); socket 0700/0600, 256-bit
token, peer tree; leader-only lifecycle tools; next_ready, overlap, security vs threat model.
