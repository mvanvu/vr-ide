# Review T10b — SKILL rewrites for the T10 leader guard

Verdict: CHANGES_REQUESTED (1 major, 1 medium, 2 minor)

Tools available: Read, Bash, Write, Edit, Skill, SendMessage, SubagentHandback.

Scope: `git diff team/t10...HEAD` (fdd6c3b plus the stage_denied text follow-up) in `.claude/worktrees/t10b`. `check-team.py` → ok.

Probes:
- `qa-artifacts/T10-review/probe3.py` with `cases13.txt`: 41 concrete instances of every rewritten leader step, run through the full leader chain of the T10b hook with a session id.
- `scratchpad/bashcheck/rtf.sh`: the new subcommands, run in a scratch repo.

## Check results

1. **Rewritten steps pass the guard: yes, 41/41.** These include:
   - `resolve`, `restore-team-file`, `monitor-scan.py --out` / `--out=`
   - `git -C` config user.* and credential, push --dry-run, `restore --staged --pathspec-from-file`, add -- files, commit -m / -F, fetch
   - `rev-list 'HEAD...@{u}'`, `merge --ff-only '@{u}'`, submodule update, merge --no-ff / --abort / `<main>`, commit --no-edit / wip, `diff --diff-filter=U`
   - `revert`, `worktree add -b`, `worktree add --detach <session scratch>` / remove, `rm --cached` media
   - task-diff, disk, worktree-team-files, staged-media, run-heavy cargo, `date +%H:%M`, `gh api user`
2. **No leader step left that the guard blocks: yes.** The remaining `$(`, `>>`, `cd` and `export` hits are agent text (rule-packs.md:88, :166), the deny-list mentions (resource-budget.md:79, SKILL.md:81, :236) or the `$TEAM_BIN/…` shorthand that team-paths §2 defines. The device-preview step (`node <abs>/device-preview.mjs web <dir>`) passes.
3. **New subcommands: see F2 and F3.** Quoting is fine (every expansion is quoted, and a path holding spaces or quotes is handled as data), and nothing is passed to eval. `monitor-scan.py --out` is safe, because the guard confines `--out` / `--out=` to a team file with no link, and checks every occurrence.
4. **Plumbing handed to the user: fine.** The leader no longer runs it, offers wait-then-branch or exact `!` commands, and keeps "never stash/switch/checkout while an agent works". One nit: `decision for the user: \`D…\`` is a leftover placeholder (SKILL.md:200). Name the real decision ID or drop it.
5. **Agent briefs: broken, see F1.**

## Findings

F1. **major — the brief's ready line lost `export`, so agents expand empty paths.** SKILL.md:98 now says `TEAM_BIN=… TEAM_STATE=… TEAM_WS=… TEAM_TOOLS=…`, "put them in front of every command". In bash, a `VAR=x` prefix is not visible to expansions on the same command: `TEAM_WS=/abs echo "$TEAM_WS"` prints an empty string (checked). An agent running `TEAM_WS=/abs … cat "$TEAM_WS/04_dev_T1.md"` reads, or writes, `/04_dev_T1.md`, and `$TEAM_BIN/rule-checks.sh` turns into `/rule-checks.sh`. rule-packs.md:166 still says `export …`, so the two texts now disagree.

Fix: restore `export TEAM_BIN=… TEAM_STATE=… TEAM_WS=… TEAM_TOOLS=…;` as brief text (the agent's shell runs it, not the leader's, and the guard does not judge agent Bash for this). Keep the sentence that the leader never runs it.

F2. **medium — `restore-team-file` follows a link in a parent folder and deletes or overwrites files outside `.vr-team/`** (`rule-checks.sh` `restore_team_file`). Only the last path part is checked with `-L`. Reproduced in scratch with a worktree holding `.vr-team/lnk -> ../src` and `.vr-team/abs -> <main>/src`:
- `rule-checks.sh restore-team-file <wt> .vr-team/lnk/main.rs` → `rm -f` deleted `<wt>/src/main.rs` (rc 0)
- `rule-checks.sh restore-team-file <wt> .vr-team/abs/main.rs` → deleted the **main tree's** `src/main.rs`
- When the main HEAD has the path, `git show … > "$wt/$path"` writes the team file's content through the link instead.

The link has to come from an agent or a merged branch (the leader cannot create one). The leader's Bash allowlist treats this script as safe, though, so it becomes a way to write or delete production code.

Fix: refuse when any part from `$wt` down to `$wt/$path` is a link (loop with `-L`), or require `realpath "$(dirname "$wt/$path")"` to sit under `realpath "$wt/.vr-team"` (or `.ai-dev-team`).

F3. **minor — the main-tree check can be bypassed with a subfolder.** `restore-team-file <main>/src .vr-team/x.md` is accepted (rc 0) and acts on `<main>/src/.vr-team/x.md`, because only `pwd -P` of the given folder is compared with the main path. Fix: require `git -C "$wt" rev-parse --show-toplevel` to equal `$wt` (resolved), and that top level to differ from `$main`.

F4. **minor — `resolve` writes through a linked `.vr-team/.gitignore` or `.vr-team`.** With `.vr-team/.gitignore -> <file>`, the 11 ignore lines were appended to that file (checked). `mkdir -p` follows a linked `.vr-team` the same way. Fix: stop with `STOP:` when `$root/.vr-team` or `$root/.vr-team/.gitignore` is a link.

Not findings:
- `.ai-dev-team/*` in restore-team-file matches what `worktree-team-files` lists (legacy branches).
- The CD_REASON and stage_denied text changes match the guard (both forms now pass, as the case table shows).

## Files read
- assets/team/vr-team/skills/project-profiling/references/rule-checks.sh — read (resolve, restore_team_file, dispatch)
- assets/team/vr-team/skills/project-profiling/references/monitor-scan.py — read
- assets/team/vr-team/hooks/leader-guard.py — read (text-only changes)
- assets/team/vr-team/skills/dev-team/SKILL.md — read (changed lines)
- assets/team/vr-team/skills/dev-team/references/team-paths.md — read
- assets/team/vr-team/skills/dev-team/references/rule-packs.md — read
- assets/team/vr-team/skills/monitor/SKILL.md, references/monitor-checks.md — read
- assets/team/check-team.py — read (new cases)
- assets/team/CHANGES.md — read

## Rule check T10b
| Rule | Dev claim | Verified | Evidence |
|---|---|---|---|
| BASE | pass | pass | scope, notes, check-team ok |
| COST | pass | pass | notes: run-heavy, target removed |
| SEC-T13 | — | fail | F2 (script writes through links) |

## Round 1

Verdict: APPROVED

Diff read: 883bf30. `check-team.py` → ok. `cases13` (41 leader steps) still passes the hook, 0 mismatches. I re-ran the symlink probe (`scratchpad/bashcheck/rtf.sh`) in a scratch repo:

- **F1 fixed.** SKILL.md:98 is back to `export TEAM_BIN=… TEAM_STATE=… TEAM_WS=… TEAM_TOOLS=…;`, which matches rule-packs.md:166.
- **F2 fixed.** Links are refused in every path part, each with rc 64 and nothing changed:
  - parent links `.vr-team/lnk -> ../src` and `.vr-team/abs -> <main>/src`
  - a linked `.vr-team` folder
  - the resolved parent folder must sit inside `<wt>/.vr-team/` or `<wt>/.ai-dev-team/`
  - `//`, `.` and `..` path parts
- **F3 fixed.** `<main>/src` is refused as not the top folder of a worktree, and `<main>` is refused as the main tree. Both paths are compared after `pwd -P`.
- **F4 fixed.** `resolve` stops with rc 1 and `STOP:` on a linked `.vr-team/.gitignore`, and the target file was left unchanged. A linked `.vr-team` is refused by the same check.
- **Normal use still works.** A changed team file is reset to the main HEAD content, an extra team file is removed, and a path holding spaces or quotes is handled as data.

Nothing new found. The SKILL.md:200 `D…` placeholder is reworded in this commit.
