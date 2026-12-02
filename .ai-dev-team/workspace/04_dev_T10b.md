# T10b notes (SKILL rewrites for the T10 leader guard)

Worktree: .claude/worktrees/t10b (branch team/t10b). Guard allow/deny logic untouched; only CD_REASON wording.

## New script features
- `rule-checks.sh resolve [dir]` (rule-checks.sh, before the `case`): migrate-state, mkdir workspace, .gitignore lines, tracked-media --fix, env-drift, stray-team-files; prints TEAM_BIN= / TEAM_STATE= / TEAM_WS= / TEAM_TOOLS= / REPO= and a `plugin vr-team <ver> hash|checkout …` line. Evidence: run in a scratch git repo, printed the 5 values + plugin line, 11 ignore lines, rc 0.
- `rule-checks.sh restore-team-file <worktree> <path>`: resets a `.vr-team/` file to the main tree HEAD content or deletes it when the main HEAD lacks it; refuses non-team paths, `..`, links, the main tree (rc 64). Evidence: scratch worktree: modified file reset, extra file removed, `src/a` refused.
- `monitor-scan.py --out <file>` / `--out=<file>` writes the scan to the file (stdout stays the default).

## Steps (file: old -> new)
- team-paths.md §2: shell snippet (`$(…)`, `${…}`, mkdir, `>> .gitignore`, `( cd … )`, for loop) -> one `<abs TEAM_BIN>/rule-checks.sh resolve <dir>` call; the leader pastes the printed absolute paths; `$TEAM_BIN/…` in skill files = shorthand for the printed path (agents keep variables). §3/§4 wording (`resolve` call, `git -C <repo> rm --cached`).
- dev-team/SKILL.md:81: `( cd <dir> && … )` advice -> `git -C <dir>` / absolute paths; literal-command rule stated.
- SKILL.md:98: `export TEAM_BIN=…` ready line -> a text line in the brief for the agent's shell; the leader never runs/assigns it.
- SKILL.md:115: settings.json removed from leader-applied changes; settings changes go to held items.
- SKILL.md:139/140: resolve snippet wording -> `resolve` call.
- SKILL.md:142: `d=$(cd "$TEAM_BIN/../../.." && pwd)` plugin step -> the `plugin` line `resolve` prints.
- SKILL.md:143: `git config user.name|email|credential…` -> `git -C <repo> config …`; `git push --dry-run` -> `git -C <repo> push --dry-run`; `git restore --staged --pathspec-from-file` -> `git -C <repo> …` with the list written by Write; attribution answer -> tell the user, never edit settings.
- SKILL.md:147: `git add` of workspace paths -> `git -C <repo> add -- <named files>` + `commit -m`.
- SKILL.md:150: `git fetch` / `rev-list …@{u}` / `git pull --ff-only` -> `-C`, single-quoted `'HEAD...@{u}'`, `merge --ff-only '@{u}'` (no pull in the guard).
- SKILL.md:151: `$TEAM_BIN/../../dev-team/SKILL.md` -> absolute path.
- SKILL.md:190: `submodule update --init`, `merge --no-ff`, `merge --abort`, `merge <main>`, `add`, `commit --no-edit`, wip commit -> all `git -C <dir>`; `git -C <worktree> show <main>:<path> > <path>` -> `rule-checks.sh restore-team-file`.
- SKILL.md:198: `git add` / commit forms -> `git -C <repo> add -- <files>`, `commit -m` or `-F <scratch file>`; no -a/path/--amend/--no-verify.
- SKILL.md:199: `git worktree add --detach` -> `-C`; install command given to the user to run with `!`.
- SKILL.md:200: GIT_INDEX_FILE / read-tree / update-index / commit-tree / update-ref plumbing -> not run by the leader (guard denies); options offered to the user (leader decision, flagged).
- SKILL.md:236: `printf … "$(date +%H:%M)" … >> file` -> a separate `date +%H:%M` call, line appended with the Edit tool.
- rule-packs.md:196 `git worktree add -b` -> `git -C <repo>`; :197 -> restore-team-file. (:202 already used `-C`.)
- monitor/SKILL.md:32 and monitor-checks.md:12: `monitor-scan.py … > $TEAM_WS/monitor-scan.md` -> `--out <abs TEAM_WS>/monitor-scan.md`.
- leader-guard.py CD_REASON: no more `( cd … )` suggestion.

## Intended leftovers (not leader Bash steps)
- `$TEAM_BIN/…` mentions elsewhere (briefs, profile rows, rule-packs tables, resource-budget, agent files): agent-shell text or shorthand covered by team-paths §2; monitor/SKILL.md:18-36 `$TEAM_BIN/monitor-integrate.sh …` are shorthand too.
- resource-budget.md:79 (forbidden shapes list), rule-packs.md:88 (`--user "$(id -u):$(id -g)"`, a container command run by developers), SKILL.md:8/236 (mentions of printf/heredoc as denied), project-profiling profile rows (`$TEAM_BIN/run-heavy.sh …`, agent/profile text; the guard reads literal rows).
- Not changed (guard wording only allowed for CD_REASON): the stage_denied reason in leader-guard.py still suggests `git add -- $($TEAM_BIN/rule-checks.sh task-diff …)`, a form the guard denies; suggest fixing in a later pass. `rule-checks.sh disk` still prints `%q`-quoted paths (plain for ordinary paths).
- monitor/SKILL.md:19 `monitor-integrate.sh permissions` is a TEAM_BIN script that writes settings.local.json at the user's request (existing, intended exception in team-paths §5).

## Checks
- check-team.py: LEADER_DENY += 26 old forms (snippet pieces, printf note, redirect forms, git without -C, pull, commit -a/path, plumbing, install, `d=$(cd …)`); LEADER_ALLOW += 24 new forms (resolve, restore-team-file, monitor-scan --out, git -C config/push/fetch/merge --ff-only/restore/add/commit -m/-F/merge/worktree add); plus a content check that the old step texts are not back and the script subcommands exist.
- `python3 assets/team/check-team.py assets/team/vr-team` -> ok: 40 files.
- cargo test -p vr-ide --test team_content: exit 0 via run-heavy.sh (CARGO_TARGET_DIR=<wt>/target-t10b, deleted).

- follow-up: stage_denied message (leader-guard.py, text only) now suggests `rule-checks.sh task-diff <id> --name-only` then `git -C <dir> add -- <named files>`; check-team allow cases added for both; check-team ok, team_content rerun.


## Round 1 (review_T10b-team.md F1-F4)
- F1 SKILL.md:98: the brief's ready line is `export TEAM_BIN=… TEAM_STATE=… TEAM_WS=… TEAM_TOOLS=…;` again (agent shell text, the leader never runs it), consistent with rule-packs.md:166; check-team no longer lists that needle. Also replaced the `D…` placeholder at SKILL.md:200.
- F2/F3 rule-checks.sh restore_team_file: path parts `..`, `.`, empty refused; the worktree is resolved and must be its git top level and differ from the main tree (a subfolder of main is refused); every component from the worktree down is checked with -L (parents included); the resolved parent must sit under the worktree's `.vr-team/` or `.ai-dev-team/`.
- F4 resolve: `.vr-team` or `.vr-team/.gitignore` being a link -> one `STOP:` line, rc 1, nothing written.
- check-team.py: scratch repo + worktree test: linked parents (absolute and relative, pointing at main src), main tree, main subfolder, non-team path and `..` are all refused and main's src/main.rs survives; a plain team file is reset; resolve refuses a linked .gitignore without writing through it.
- check-team.py ok (40 files); cargo test -p vr-ide --test team_content: test result: ok. 3 passed; target-t10b deleted.

BASE-25 ok: python3 assets/team/check-team.py assets/team/vr-team
