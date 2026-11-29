# Monitor checks (pack `MON`)

How the in-session monitor watches a dev-team run and turns what it sees into fixes for this run and changes to the team's rules. Used by the `vr-team:monitor` agent and by the leader when monitoring is on.

## Contents
1. Scan
2. Findings
3. Rule changes
4. Checks

## 1. Scan
- Input: the scan output file the brief names — the leader runs `monitor-scan.py <repo> --out $TEAM_WS/monitor-scan.md` (absolute paths) before the spawn (the monitor has no shell, D107): the leader's and agents' transcript lines since the last scan, plus `## Flags`. Read also the board (`$TEAM_WS/02_tasks.md`, notes included), `$TEAM_WS/decisions.md` entries added since the last scan, and `$TEAM_STATE/user-rules.md`.
- Judge against the rules this session runs (`$TEAM_BIN/../../`): `dev-team/SKILL.md`, `dev-team/references/rule-packs.md` (§3 `BASE`, §8 verdict gate), `dev-team/references/resource-budget.md` and the packs the board's `Rules` column names. Open a reference only for the behaviour a line shows; never read every rule file.
- Look for: a rule the leader or an agent broke; a stall (an agent silent past the watchdog limit, a ready task left waiting without a reason, a question that blocks nothing); a wasted cost (whole suites per task, repeated builds, one-command turns, opus where the table gives sonnet); a decision taken that belongs to the user; and a gap — a behaviour that went wrong although every rule was followed.
- One flag in `## Flags` is a lead, not a finding: open the lines around it and confirm.

## 2. Findings
Each finding in the report: the transcript time and actor, what happened (quoted line), the rule it breaks (rule ID or `SKILL.md` section) or `gap`, and its class:
- `run-fix` — the leader corrects this run now (re-open a task, re-brief an agent, revert a decision taken alone); the action is written as one instruction the leader can follow.
- `rules` — a rule is missing, unclear or not enforced, so the same thing will happen in other runs. Only a `rules` finding becomes a rule change, and only after the apply mode confirms it (§3).
- `note` — worth knowing, no action.

## 3. Rule changes
Apply mode (opus) takes the scan's `rules` findings and, for each one it still confirms on the transcript:
- Reads `assets/team/CHANGES.md` in its worktree and follows its rules for working on the team content: files in English, one numbered check per new rule in one reference file, rule IDs only appended, packs registered in `rule-packs.md`, references by pointer instead of restating text.
- Names no project, product, repository, customer, tool target or file name of the watched run anywhere — rules, examples, change log; it describes what happened in generic terms ("a monitored run", "a client API task").
- Prefers enforcing (a guard hook pattern, a `rule-checks.sh` check, a verdict-gate item) over another sentence when the rule already existed and was broken anyway.
- Tools: Read, Grep and Glob to confirm a finding (Grep on the transcript file the brief names), Write and Edit for the change; no shell (D107). The guard refuses a monitor Write / Edit outside its own `<state>/ai-dev-team/monitor/wt-*` worktree or through a symlink.
- With a `rules_src` (the watched project is the vr-ide repository): works only in the worktree the brief names — the leader created it with `$TEAM_BIN/monitor-integrate.sh start <rules_src> <short-slug>` on a `team-rules/<date>-<slug>` branch from the main branch; edits only files under `assets/team/` there (the rules are in `assets/team/vr-team/`); adds one row at the end of the change log table in `assets/team/CHANGES.md` (date, change, target, reason); never changes `plugin.json`; reports the files changed and one imperative English commit message.
- The leader lands it with `$TEAM_BIN/monitor-integrate.sh land <worktree> "<message>"` (commits on the branch, refuses a branch with any commit outside `assets/team/`, marks the tip as landed so `pending` lists it, replays it on the main branch's tip and runs the static check `claude plugin validate` under the machine-wide lock; it runs no code from the branch, so `check-team.py` and `cargo test team_content` run on the user's review before the merge, as `land` and `pending` say; the branch stays unmerged for the user); exit 3 → a new apply agent fixes what the static check names in the same worktree; exit 4 → the leader runs `drop` and starts again with the change under `assets/team/` only; exit 5 → the leader reports the worktree it left and does not retry by hand.
- Without a `rules_src` (`none`), returns the proposed change in its report instead (finding, proposed text, target file under `assets/team/vr-team/`); the leader saves it to `~/.local/state/ai-dev-team/proposals/<YYYYMMDD-HHMM>.md` for the user to take to the vr-ide repository.

## 4. Checks
1. The monitor reads the run only through the scan output the leader made with `monitor-scan.py`, the transcript files and the team files, with Read, Grep and Glob; it has no shell, writes only inside the worktree the leader named, and never edits project files, briefs agents, messages the user or another session, or stops processes — it reports to the leader only.
2. A scan reads only what is new since the last scan (the cursor of the leader's `monitor-scan.py` run); a full re-read happens only when the cursor is missing.
3. Every finding quotes the transcript line it rests on and names a rule ID, a `SKILL.md` section or `gap`.
4. A `rules` finding becomes a rule change only after the apply-mode agent confirmed it on the transcript.
5. Rule changes are made only in a `monitor-integrate.sh` worktree on a `team-rules/*` branch and landed only by the leader's `monitor-integrate.sh land`; nobody on the team merges, pushes, rebases or resets the main branch for them, and nobody writes the copy a session runs — the user reviews, merges and rebuilds vr-ide.
6. Rule text names no project, product, repository or file of the watched run.
7. The leader applies every `run-fix` finding in this run, or writes in the board notes why not, before its next spawn.
8. After a landed rule change, the leader applies the new rule by hand in this run (the session runs its own read-only copy, which a branch does not change) and tells the user in one line: the branch, the commit and the rule.
9. The monitor is spawned only while `monitor: on` is in `$TEAM_STATE/local.md`; `off` stops a running monitor and arms no new scan.
