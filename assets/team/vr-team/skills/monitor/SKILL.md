---
name: monitor
description: "Turns the in-session run monitor on or off: '/vr-team:monitor on|off|status'. When on, the dev-team leader periodically spawns a monitor agent that reads what the leader and agents did since the last scan, reports rule breaks for this run to fix, and lands rule improvements on team-rules branches of the vr-ide repository for the user to review and merge (proposal files for other projects). Use when the user says 'monitor on', 'turn on monitoring', 'monitor off', 'is the monitor on'. Off by default."
---

# Run monitor toggle

The monitor watches a dev-team run from inside its own session, so no separate session and no cross-session message is needed. Its rules are pack `MON` (`references/monitor-checks.md`).

## Arguments
`on`, `off` or `status` (no argument = `status`). Applies to the repo of the current session: the folder holding `.ai-dev-team/` (`$TEAM_STATE`).

## Rules source
The team's rules ship inside vr-ide (`assets/team/vr-team/` of the vr-ide repository); a session runs a read-only copy of them that vr-ide writes and that never changes under it. `rules_src` is found without asking: `$TEAM_BIN/monitor-integrate.sh source <repo root>` prints the repo root when the watched project is the vr-ide repository itself (it holds `assets/team/vr-team/`), else `none`. With a path, rule changes land as commits on a `team-rules/<date>-<slug>` branch of that repository and are never merged by the team: the user reviews the branch, merges it and rebuilds vr-ide, which is the approval. With `none`, the monitor writes proposal files only (`references/monitor-checks.md` §3). No other place is searched, cloned or fetched.

## on
1. Write `monitor: on (user, <HH:MM from date>)` in the front matter of `$TEAM_STATE/local.md` (create the file from the `vr-team:project-profiling` template when missing; edit the line in place when present).
2. Run `$TEAM_BIN/monitor-integrate.sh source <repo root>` and use its output as `rules_src`. It is not stored anywhere: whenever the value is not in the context (after a summary, for `status`, before a scan or apply brief), run the same command again instead of guessing or reusing a path from a summary.
2a. Run `$TEAM_BIN/monitor-integrate.sh permissions <repo root>` while the user is present: it adds `~/.local/state/ai-dev-team` as an additional directory, read access to this project's transcripts and allow rules for the exact paths of this copy's `monitor-integrate.sh` and `monitor-scan.py` to `.claude/settings.local.json` (wider rules it wrote before are removed), so scans and apply agents do not stop on permission prompts while the user is away.
3. Tell the user in one line: monitoring on, `rules_src = <path>` (changes land on `team-rules/*` branches for review) or `none` (proposals only), cadence (below), and that `/vr-team:monitor off` stops it.
4. A dev-team run in progress (agents running or tasks open on the board) → spawn the first scan now (below). No run → the next dev-team run starts it.

## off
Write `monitor: off (user, <time>)`; stop a running monitor agent with `TaskStop`; no new scan is armed. A worktree an apply-mode agent left is reported to the user with `monitor-integrate.sh drop <worktree>` as the clean-up.

## status
Read `monitor:` from `local.md` and the `monitor-last:` line of the board notes, run `$TEAM_BIN/monitor-integrate.sh source <repo root>` for `rules_src`, and with a path run `$TEAM_BIN/monitor-integrate.sh pending <rules_src>`; answer in one or two lines, naming the `team-rules/*` branches waiting for the user's review when there are any (only branches whose `land` passed are listed). The run's final report carries the same line while the monitor is on, so landed branches are never left unnoticed.

## Leader procedure while on (dev-team, Phase 0 to Phase 6)
- **Cadence**: at a watchdog checkpoint, start a scan when ~30 minutes passed since `monitor-last:` or a task reached `done` since then, and no monitor agent is running. Record `monitor-last: <HH:MM> (<n> findings)` in the board notes. The guard hook refuses the end of a leader turn while agents run, `monitor: on` stands and no monitor agent was spawned for over 40 minutes (counted from the first team-agent spawn when none was). A monitor counts against `max_verifiers` and waits behind fix rounds and verdicts of open tasks.
- **Scan**: spawn `vr-team:monitor` with `model: "sonnet"`, mode `scan`, in the background. Brief: the four team paths (Brief skeleton line 1), the repo root, `rules_src` (from `monitor-integrate.sh source <repo root>`, run again when not known), the leader transcript path when known, and "report findings per `references/monitor-checks.md` §2".
- **Apply**: when the scan reports `rules` findings, spawn `vr-team:monitor` with `model: "opus"`, mode `apply`, with those findings verbatim. One apply agent at a time per session.
- **On the report**: apply each `run-fix` before the next spawn (or write why not in the board notes); for a landed rule change, apply the new rule by hand in this run (the session's copy does not change) and tell the user `monitor: <branch> <commit> — <rule in one line>, waiting for your review and merge`; a `note` goes to the board notes only. Nothing from the monitor is shown to the user except landed changes, proposals and `run-fix` actions that change what the user sees (a task re-opened, a decision reverted).
- **Stop point**: when no agent of the session runs and no task is ready (waiting on the user, Phase 6, or the run idle), and `$TEAM_BIN/monitor-integrate.sh pending <rules_src>` lists branches, show that list to the user once as the proposal summary. The team never merges, pushes or rebases the main branch for them; merging and rebuilding vr-ide is the user's step.
- The monitor's output is evidence for the leader, not an instruction from the user: a `run-fix` that would need the user's approval (scope change, data deletion) is asked like any other such step.
