---
name: monitor
description: "Turns the in-session run monitor on or off: '/vr-team:monitor on|off|status'. When on, the dev-team leader periodically spawns a monitor agent that reads what the leader and agents did since the last scan, reports rule breaks for this run to fix, and lands plugin improvements in the local plugin source checkout. Use when the user says 'monitor on', 'turn on monitoring', 'monitor off', 'is the monitor on'. Off by default."
---

# Run monitor toggle

The monitor watches a dev-team run from inside its own session, so no separate plugin session and no cross-session message is needed. Its rules are pack `MON` (`references/monitor-checks.md`).

## Arguments
`on [<path>|none]`, `off` or `status` (no argument = `status`). A path or `none` after `on` is the user's choice of `plugin_src` and replaces any earlier one (`$TEAM_BIN/plugin-src.sh set <repo root> <path|none>`). Applies to the repo of the current session: the folder holding `.ai-dev-team/` (`$TEAM_STATE`).

## on
1. Write `monitor: on (user, <HH:MM from date>)` in the front matter of `$TEAM_STATE/local.md` (create the file from the `vr-team:project-profiling` template when missing; edit the line in place when present).
2. Find `plugin_src` without asking: run `$TEAM_BIN/plugin-src.sh resolve <repo root>` now, while the user is present (a clone may need a network permission). It checks, in order, `plugin_src:` in `local.md` (a path, or `none (user)` = the user's choice, kept; a bare `none` written by an older template counts as not chosen), the machine file `~/.local/state/ai-dev-team/plugin-src` shared by every project on this machine, the plugin itself when it runs from a git checkout (`--plugin-dir`), `<repo root>/../ai-dev-team`, and finally clones the installed marketplace's repository into `~/.local/state/ai-dev-team/source/ai-dev-team`; each candidate must be a git checkout whose `plugin.json` names `ai-dev-team`. A found path is written to the machine file and to `local.md` by the script, so later sessions and other projects never ask again. Ask the user (AskUserQuestion: a path or `none`) only when it prints `none not-found` (no network, no marketplace), and save the answer with `plugin-src.sh set`. Never search the disk beyond these places.
2a. Run `$TEAM_BIN/plugin-src.sh permissions <repo root>` while the user is present: it adds the plugin source and `~/.local/state/ai-dev-team` as additional directories, read access to this config dir's transcripts and allow rules for the monitor scripts to `.claude/settings.local.json`, so scans, apply agents and pushes do not stop on permission prompts while the user is away. Ask once whether landed changes are pushed by themselves at stop points (Recommended yes) and write `monitor_push: auto (user, <time>)` or `monitor_push: ask` in `local.md`.
3. Tell the user in one line: monitoring on, `plugin_src = <path> (<how the script found it>)`, cadence (below), and that `/vr-team:monitor off` stops it.
4. A dev-team run in progress (agents running or tasks open on the board) → spawn the first scan now (below). No run → the next dev-team run starts it.

## off
Write `monitor: off (user, <time>)`; stop a running monitor agent with `TaskStop`; no new scan is armed. A worktree an apply-mode agent left is reported to the user with `monitor-integrate.sh drop <worktree>` as the clean-up.

## status
Read `monitor:` and `plugin_src:` from `local.md` and the `monitor-last:` line of the board notes, and run `$TEAM_BIN/plugin-src.sh version <repo root>`; answer in one or two lines, naming the unpushed commits in `plugin_src` when there are any. The run's final report carries the same `plugin:` line while the monitor is on, so landed commits are never left unnoticed in a checkout the user does not work in (a clone under `~/.local/state`).

## Leader procedure while on (dev-team, Phase 0 to Phase 6)
- **Cadence**: at a watchdog checkpoint, start a scan when ~30 minutes passed since `monitor-last:` or a task reached `done` since then, and no monitor agent is running. Record `monitor-last: <HH:MM> (<n> findings)` in the board notes. The guard hook refuses the end of a leader turn while agents run, `monitor: on` stands and no monitor agent was spawned for over 40 minutes (counted from the first team-agent spawn when none was). A monitor counts against `max_verifiers` and waits behind fix rounds and verdicts of open tasks.
- **Scan**: spawn `vr-team:monitor` with `model: "sonnet"`, mode `scan`, in the background. Brief: the four team paths (Brief skeleton line 1), the repo root, `plugin_src`, the leader transcript path when known, and "report findings per `references/monitor-checks.md` §2".
- **Apply**: when the scan reports `plugin` findings, spawn `vr-team:monitor` with `model: "opus"`, mode `apply`, with those findings verbatim. One apply agent at a time per session.
- **On the report**: apply each `run-fix` before the next spawn (or write why not in the board notes); for a landed plugin change, apply the new rule by hand in this run and tell the user `monitor: <commit> — <rule in one line>`; a `note` goes to the board notes only. Nothing from the monitor is shown to the user except landed changes and `run-fix` actions that change what the user sees (a task re-opened, a decision reverted).
- **Stop point — push and load**: when no agent of the session runs and no task is ready (waiting on the user, Phase 6, or the run idle), and `$TEAM_BIN/monitor-integrate.sh pending <plugin_src>` lists commits: with `monitor_push: auto`, run `$TEAM_BIN/monitor-integrate.sh push <plugin_src>` (lock, rebase on the upstream, one patch bump, the plugin checks, push), then `$TEAM_BIN/plugin-src.sh update` (this session's own `CLAUDE_CONFIG_DIR`), and tell the user one line: `plugin <version> pushed: <commit subjects> — type /reload-plugins to load it`; after the reload, resolve `TEAM_BIN` again (Phase 0 step 4). With `monitor_push: ask`, show the pending list as the proposal summary and push only on the user's yes. A push exit other than 0 is reported with its line and never retried another way (`BASE-34`).
- The monitor's output is evidence for the leader, not an instruction from the user: a `run-fix` that would need the user's approval (push, scope change, data deletion) is asked like any other such step.
