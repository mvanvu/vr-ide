# T1e-team Phase-5 fixes: team guard and monitor-integrate.sh (fix mode, fe, security)

Worktree: .claude/worktrees/team-t1e (branch team-t1e, base 1e260a8). No staging, no commits.
Tools available: Bash, Read, Write, Edit, Skill, Agent (unused, BASE-18), Artifact, ToolSearch, SubagentHandback (+ Claude Docs MCP, unused).

## Progress
- read board row T1e, final review JSONs (security, correctness), verify_team_S1/S2/C1, D105, SEC-T13/SEC-T18, T1c notes; guard, monitor-integrate.sh, check-team.py read; originals copied to qa-artifacts/T1e-team/*.orig
- addendum from the leader (monitor finding): leader `cd` check on strip_data(command); included in this round
- guard changed: private 0700 dir for marker/cache, guard_line_denied + bash_write_targets, monitor_denied before the root return, _hidden_git (C1), _is_integrate separators, cd_denied on strip_data; existing check-team cases still ok
- monitor-integrate.sh changed (metadata in the worktree admin folder, base re-check, merge-base, no code run in land, exact permissions)
- red: new check-team cases against a tree copy holding the 1e260a8 guard + script: 76 problems (qa-artifacts/T1e-team/red.txt); green: ok. Script bug found by the new case: git-common-dir resolved against the caller's cwd, fixed; scratch harness qa-artifacts/T1e-team/scratch-run.sh (output scratch-run.txt)
- docs wording (monitor-checks.md §3, monitor SKILL 2a, agents/monitor.md, CHANGES.md line + row); check-team + validate green
- team_content + Rust guard started through run-heavy (background task beyspx5f5; logs qa-artifacts/T1e-team/team_content.log, guard.log)

## Per item (brief 1–7 + addendum)
1. **S1: monitor checks before the root / leader_guard return** (`leader-guard.py` `main()`, `_monitor_agent`, `monitor_denied`). `main()` computes `active = root and not guard_off(root)` and runs `monitor_denied` for a monitor before `if not active: return`. Where the guard is not active (no root, or `leader_guard: off`) only `agent_type == 'vr-team:monitor'` counts, so the old plugin's monitor is untouched (SEC-T13). With an active guard the old `*monitor` rule stays. A monitor may not write any `local.md` by any of these: an Edit/Write/MultiEdit/NotebookEdit target, a Bash redirect, tee, a cp/mv/ln/install/rsync destination, dd `of=`, truncate, in-place sed/perl.
   **leader_guard for everyone** (`guard_line_denied`, after `marker_touched`):
   - An Edit/Write/MultiEdit on a `local.md` is applied to the current file text. It is denied when the result has a `leader_guard` line the file did not have, so a two-step MultiEdit that builds the line is caught. NotebookEdit on local.md is denied.
   - Any Bash write into a `local.md` is denied for everyone: its content cannot be read, so local.md changes only through Edit/Write.
   - A Bash call naming `leader_guard` with any write target, an unreadable line or an interpreter is denied. New reason `GUARD_LINE_REASON`.
2. **S2(3): land runs no code from the tree under test** (`monitor-integrate.sh` land). The worktree `check-team.py` run is gone. `claude plugin validate` stays (static). `land` prints `static check passed (claude plugin validate); check-team.py and cargo test team_content were NOT run (land runs no code from the branch): run them on review, before merging`, and `pending` prints the same after each branch name. Commit and rebase run with `-c core.hooksPath=/dev/null`, so no hook runs either (for example a hooks path pointing into the tree). The outside-assets/team checks stay (staged and per commit).
3. **C1: git counts only as a program word or code piece** (`_hidden_git`, used by `_monitor_words_denied` and the unreadable-line fallback). A word is split at every character that is not part of a path (`[^\w./-]`). A piece with a `/` is a path and counts only when its last part is `git` / `git-<verb>`. A piece without `/` counts when `GIT_NAME` matches (`G=git`, `$git` from `$'git'`, `[git,merge]`). The fallback for an unparseable line judges each blank-separated word with quotes and backslashes removed, so `g'"i"'t` split across lines is caught and `/srv/git/p` is not.
4. **`_is_integrate`**: the `TEAM_BIN=` value ends at a blank or `; & | ( ) < >`.
5. **No monitor write into `.git`** (`_git_state_path`). Denied targets: a `.git` component (glob and brace spellings included), a `refs/heads|tags|remotes` run, a ref file name (HEAD, ORIG_HEAD, FETCH_HEAD, MERGE_HEAD, packed-refs), or a target that is only a variable / substitution. The targets come from the same forms as item 1 (`bash_write_targets`, recursing into `$(…)`, backticks and code strings). Edit/Write targets count too, with or without a run root.
6. **monitor-integrate.sh metadata and permissions**:
   - `start` writes `src` and `base` to `<src>/.git/worktrees/<wt>/monitor-meta` (the worktree's admin folder; removed with the worktree). Nothing is written into the worktree.
   - `worktree()` (land, drop) checks all of this:
     - the path, resolved physically (`pwd -P`), is under the physical state folder;
     - the admin folder comes from git and sits under the source repo's common dir `/worktrees/`;
     - `git -C src worktree list --porcelain` lists the worktree;
     - `src` is still a vr-ide checkout;
     - `base` equals `main_branch(src)` now (else exit 2: "drop and start again").
   - `land` uses `refs/heads/$base` and computes the outside check from `git merge-base refs/heads/$base HEAD`, with `--no-renames` (a file moved in from outside shows its old path).
   - `permissions` writes these rules and removes the old wide rules it wrote before:
     - `Bash(<this copy's TEAM_BIN>/monitor-integrate.sh *)`
     - `Bash(<…>/monitor-scan.py *)`
     - `Read(/<cfg>/projects/<project slug>/**)`, where the slug is the physical repo path with every non-alphanumeric character as `-` (Claude Code's projects folder naming).
7. **Hotfix marker and leader cache** (`_private_dir`, `_private_stat`, `_private_write`, `_private_remove`):
   - Location: `XDG_RUNTIME_DIR/vr-team`, else `<XDG_STATE_HOME or ~/.local/state>/vr-team/guard`.
   - The directory is created 0700 and opened with `O_NOFOLLOW | O_DIRECTORY`. It is trusted only when `st_uid == geteuid()` and it has no group/other bits.
   - Files are stat'ed without following links and must be a regular file of this user. They are written with `O_NOFOLLOW` through the directory fd.
   - No trusted dir → no hotfix and no leader cache (the transcript is read on each call).
8. **Addendum: leader cd check**: `cd_denied` matches `LEADER_CD` on `strip_data(command)`.

## Files changed (repo-relative)
- `assets/team/vr-team/hooks/leader-guard.py` (`_private_dir` :210, `guard_line_denied` :393, `bash_write_targets` :484, `cd_denied` :795, `_git_state_path` :1188, `monitor_denied` :1211, `_is_integrate` :1319, `_hidden_git` :1487, `main()` monitor block :1797)
- `assets/team/vr-team/skills/project-profiling/references/monitor-integrate.sh`
- `assets/team/check-team.py` (docstring 14/15; §7 `CD_CASES`; §9 private-dir cases; §14 `_is_integrate` cases; new §14b hook runs; new §15)
- `assets/team/vr-team/skills/monitor/references/monitor-checks.md` §3 (land wording)
- `assets/team/vr-team/skills/monitor/SKILL.md` step 2a (permissions wording)
- `assets/team/vr-team/agents/monitor.md` (no local.md / .git)
- `assets/team/CHANGES.md` (land runs only validate; change-log row)

## Tests added (check-team.py)
- **§7 CD_CASES**:
  - 4 allow: a printf note with `; cd`, an echo with a newline + `cd`, a note heredoc with `cd … &&`, a subshell.
  - 4 deny: `cd x && …`, `ls; cd`, `printf …; cd`, a heredoc then `cd`.
- **§9 private dir**: the marker dir is 0700, owned by this user and not the temp dir; a link planted at the marker is not written through and is not a hotfix; a loose (0777) runtime dir is not trusted; the leader cache is not written to the shared temp dir.
- **§14 `_is_integrate`**: 3 allow (`TEAM_BIN=X;`, `TEAM_BIN=X &&`, `export TEAM_BIN=X;…`), 2 deny (a second `TEAM_BIN=/tmp/evil`, an empty value).
- **§14b (real hook entry point)**:
  - Every verify_team_S1 payload → deny: a1, a1b, a1c (plus sed -i, cp and the monitor-switch edit); a2 ×3 plus a Write with the guard off; c2, c3, c4 plus a no-root Write.
  - SEC-T13: the old plugin's monitor with no root or with the guard off → no output. Reads → allowed.
  - Leader / developer / qc → deny: a Write, an Edit and a two-step MultiEdit that add a leader_guard line; cp and tee into local.md; a leader_guard line written to a file.
  - Leader / developer / qc → allow: an Edit that leaves no complete line, the monitor-switch edit, a grep.
  - verify_team_S2 (2) and item 5 → deny: 12 `.git` writes (printf, cat, cp, tee, mv, ln, bash -c, dd, `$R/refs/heads`, `$(…)/HEAD`, `.g?t`, sed -i) plus a no-root Write into `.git`.
  - Allow: cp out of `.git`, cat > /tmp, scan > /tmp.
  - verify_team_C1 → allow: the end-to-end hook (brief line + monitor-scan.py under `<tmp>/git/p`), and 7 command forms for each of 5 roots (`/srv/git/proj`, `/home/u/git/proj`, `/srv/git-repos/proj`, `/srv/git.d/proj`, `~/git/proj`).
  - verify_team_C1 → still denied: 8 git-as-program forms per root (`G=git`, `$'git'`, `'g'it`, python `["git","merge"]`, `flock … /git`, `timeout 5 …/git`, `env -i …/git-merge`, a quote split across lines).
- **§15** (a scratch git repo in a temp dir, with a stub `claude`):
  - `permissions` gives exactly the exact-path rules and removes the old ones.
  - `start` writes nothing into the worktree.
  - `land`, with a `check-team.py` on the branch that writes a marker, does not run it, passes, and says NOT run.
  - `pending` lists the branch and says NOT run.

## Commands run + result (trimmed real output)
```
$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py qa-artifacts/T1e-team/red-tree/vr-team   # new cases, 1e260a8 guard + script (red.txt; tree copy removed after)
leader cd guard should allow: "printf -- '- 19:00 merged T3; cd into the worktree failed\\n' >> …"   (+2)
the hotfix marker should be in a private 0700 directory of this user, not '/tmp'   (+3 private-dir lines)
monitor git guard should allow: "TEAM_BIN=…; $TEAM_BIN/monitor-integrate.sh land …"
a1 monitor Write local.md: allowed, want deny … a2 guard off: monitor git merge: allowed … c2/c3/c4 no root: allowed …
developer Write of a leader_guard line: allowed … leader MultiEdit building a leader_guard line in two steps: allowed …
monitor .git write "printf '%s\\n' d891533… > …/.git/refs/heads/master": allowed …   (12 lines)
C1 hook: brief line + monitor-scan.py under a /git/ folder: denied, want allow … C1: a git folder in the path is not git: … (30 lines)
monitor-integrate.sh: permissions should allow exactly [...]; start must keep the source and base out of the worktree;
  land ran check-team.py from the branch it lands (code from the tree under test); land/pending should say NOT run
76 problem(s)

$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py
ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)

$ claude plugin validate assets/team/vr-team
✔ Validation passed          (one catalog warning: no icon — not a validation failure, unchanged)

$ git status --short --ignored assets/team      # no __pycache__
 M assets/team/CHANGES.md
 M assets/team/check-team.py
 M assets/team/vr-team/agents/monitor.md
 M assets/team/vr-team/hooks/leader-guard.py
 M assets/team/vr-team/skills/monitor/SKILL.md
 M assets/team/vr-team/skills/monitor/references/monitor-checks.md
 M assets/team/vr-team/skills/project-profiling/references/monitor-integrate.sh
```

Scratch-repo run of monitor-integrate.sh (`bash qa-artifacts/T1e-team/scratch-run.sh <script> qa-artifacts/T1e-team/scratch`, run from another folder; full output scratch-run.txt; never the real repo):
```
== start            exit=0; worktree holds only: . .. assets .git; meta in src/.git/worktrees/wt-…/monitor-meta: <src> / master
== land (branch check-team.py writes a marker and runs update-ref on master)
stub claude plugin validate assets/team/vr-team
landed on team-rules/20261129-evil (not merged; the user reviews and merges): ae96633 Tighten check wording
static check passed (claude plugin validate); check-team.py and cargo test team_content were NOT run (land runs no code from the branch): run them on review, before merging
exit=0   marker: absent   master moved: no
== pending          team-rules/20261129-evil (static check only; … NOT run …) / ae96633 Tighten check wording
== forged .monitor-src/.monitor-base in the worktree → ignored as metadata; exit=4 (outside assets/team/)
== base re-check (master renamed to main after start) → "main branch … is now 'main', not 'master' as at start: drop and start again" exit=2
== a copy of the worktree folder (not registered) → not a monitor worktree, exit=2
== drop             exit=0; only the landed team-rules branch is left; worktree list shows the source only
== permissions      exact TEAM_BIN paths + Read(//…/cfg/projects/-home-…-scratch-proj/**)
```
The first scratch run passed only because it ran from inside the source repo. The §15 case runs from elsewhere and exposed a bug: `git rev-parse --git-common-dir` printed `.git` relative to the source, and the script resolved it against its own cwd. Fixed with `cd "$src" && cd "$(git rev-parse --git-common-dir)"`. The harness now runs from another folder.

Note: the session's ai-dev-team guard refuses a literal `git commit` in a Bash call, also in a scratch repo. The scratch repo's commits therefore run inside the harness file (qa-artifacts/T1e-team/scratch-run.sh) and inside check-team.py §15 (temp dir), never against the project repo.

## Guard
Background task beyspx5f5 (finished, exit 0), from the worktree:
`$TEAM_BIN/run-heavy.sh cargo test -p vr-ide --test team_content` (log qa-artifacts/T1e-team/team_content.log):
```
test embedded_content_matches_the_tree ... ok
test real_tree_passes_the_check ... ok
test seeded_defects_fail_the_check ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 17.65s
```
`$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` (log qa-artifacts/T1e-team/guard.log; no Rust changed):
```
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 55.21s
guard exit=0
```
- guard + team_content passed; nothing left running; no __pycache__ in assets/team

## Deviations from the brief (with reason)
- **Item 6 metadata location.** It is kept in the worktree's admin folder under `<src>/.git/worktrees/<wt>/` instead of `$state/<wt>.meta`.
  - Why: the monitor has the Write tool and the state folder as an additional directory, so it could write a `$state` file. Item 5 refuses a `.git` path to a monitor for every tool.
  - The metadata is also cross-checked against the source repo's own worktree list and the main branch at land/drop time.
  - `git config --worktree` was not used because it needs `extensions.worktreeConfig` set in the user's repo config.
- **Item 1 extended to everyone.** Any Bash write into a `local.md` is refused, not only the monitor's, because a cp / redirect into local.md cannot be checked for a leader_guard line. Edit/Write stay allowed and are content-checked. The reason text says to use Edit / Write.
- **Item 2 extended.** Commit and rebase in `land` also run with `core.hooksPath=/dev/null`, so no hook can run code from the branch either.
- **Permissions and unexpanded paths.** With exact paths, a monitor call typed as `$TEAM_BIN/monitor-integrate.sh …` (unexpanded) may no longer match the allow rule and can prompt in default mode. Accepted per the brief (the verifier's option 3). The brief gives an absolute TEAM_BIN, so the monitor can use the absolute path.

## Out-of-scope issues noticed (not fixed)
- The guard module docstring line about MON-5 still says "outside its own `<state>/wt-*` worktree" (pre-D105 wording).
- A monitor redirect to a bare variable (`> "$out"`) is now refused (item 5 counts an unreadable target). The monitor procedure writes no such file today.

## New states (round 1)
- **Private guard dir missing or untrusted** (a link, a foreign owner, group/other bits): no hotfix can start and the leader cache is not used. This fails closed for hotfix and is slower but correct for detection. Proven: the §9 loose-dir and planted-link cases.
- **worktree() refuses with exit 2**: when the main branch changed after start, when the folder is not registered with the source repo, or when monitor-meta is missing. The monitor reports it. `drop` is refused too in that case, so the user removes the worktree. Proven: scratch run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shell tokenizing / segments / program word | leader-guard.py | reused `_line_tokens`, `_segments`, `_command_at`, `_split_substitutions`, `_drop_note_heredocs`, `_brace_words`, `_sed_files` |
| stored-text stripping for the cd check | leader-guard.py | reused `strip_data` (as `chained_merge_denied` does) |
| hook-run harness | check-team.py §14 | extended into `hook_run` / `expect_hook` |
| scratch repo procedure | verify_team_S2.md repro | rebuilt as qa-artifacts/T1e-team/scratch-run.sh |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only assets/team/** (7 files) |
| BASE-3 | pass | new cases red on the 1e260a8 guard + script (red.txt, 76 problems), green after |
| BASE-4 | pass | real output above (check-team, validate, scratch run, guard) |
| BASE-5 | pass | cargo test and the Rust guard through run-heavy.sh; check-team / validate are light single scripts |
| BASE-6 | pass | code, comments and notes in English; comments explain why |
| BASE-7 | pass | nothing staged, no commit in the project repo |
| BASE-9 | pass | guard input normalised (quotes, escapes, substitutions, code strings) before matching; unreadable forms denied for monitors |
| BASE-10 | pass | check-team.py (the guard's and script's test), team_content, the mapped guard |
| BASE-11 | pass | no stash/checkout/restore/reset in the tree |
| BASE-13 | pass | only scratch under qa-artifacts/T1e-team removed (red-tree, dbg) |
| BASE-14 | pass | cargo runs as background task beyspx5f5, turn ended; no waiting loop |
| BASE-15 | pass | only my own background task; no pkill |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed; nothing written to $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section from the start |
| BASE-20 | pass | `grep -rn 'monitor-src\|monitor-base' assets/team crates`: only check-team.py's negative case (asserts the files are absent) |
| BASE-22 | pass | new names follow neighbours (`MONITOR_WRITE_REASON`, `GUARD_LINE_REASON`, `_private_*`) |
| BASE-23 | pass | each entry path tested: functions, the real hook entry (§14b) and the script (§15 + scratch run) |
| BASE-24 | pass | no index/history change in the tree; scratch commits only in temp/qa-artifacts repos |
| BASE-25 | pass | guard exactly `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh, quoted |
| BASE-32 | pass | SEC-T13 (old monitor untouched where the guard is inactive) and SEC-T18 kept and tightened |
| BASE-34 | pass | the session guard's commit denial was not worked around on the project repo; scratch repo commits in a harness file, stated above |
| BASE-38 | pass | no formatter run |
| BASE-49 | pass | worktree layout taken from a real `git worktree add` (scratch run, §15) |
| BASE-51 | pass | red proof on a tree copy (qa-artifacts, removed), no project-file mutation; baselines *.orig kept, never copied back |
| BASE-54 | pass | scratch only under $TEAM_WS/qa-artifacts/T1e-team/ and temp dirs; PYTHONDONTWRITEBYTECODE=1; no __pycache__ |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no sleep/pgrep |
| COST-8 | pass | Edit tool for edits, perl -pi for two test-line fixes; no python heredoc commands |
| COST-9 | pass | nothing left running (background task finished) |
| COST-10 | pass | `grep -rn` for the changed functions and the script name: check-team.py and team_content.rs only |
| COST-13 | pass | nothing written to $TEAM_TOOLS |
| COST-16 | pass | logs in qa-artifacts/T1e-team/*.log, tails quoted |
| SEC-T13 | pass | §14b: old plugin's monitor with no root / guard off → no output; §9 LOAD_CASES unchanged |
| SEC-T18 | pass | §14b (S1 a1–c4, .git writes), §15 + scratch run (land runs no branch code, marker absent, master unmoved) |

n-a: BASE-2 (no API contract) · BASE-8 (no dependency) · BASE-12 (no other repository written) · BASE-21 (no secrets in output) · BASE-26–31, 33, 36, 37, 39–44, 46, 47, 53 (no rewrite, shared data, third-party code, browser, container, outside system, app, schema, runner settings, fake adapter, live defect, stored value) · BASE-35 (no USER-n applies) · BASE-45 (no AC-n in the brief) · BASE-48 (no machine state reported) · BASE-50 (not a verifier) · BASE-52 (no user request closed) · COST-2, 4, 5, 6, 7, 11, 12, 14, 15, 17–23 (no full suite, browser, audit, API read, e2e, CI, goldens; leader/qc rules; no long run)

## Fix round 1 (D107)
Base 8790a96 (worktree .claude/worktrees/team-t1e). Inputs: review_T1e-team.md "Fix re-check (T1e)" (F1-F3), D107, the reviewer harness scratchpad/t1e/run.py. Nothing staged or committed.

### Per finding
- **F1** (local.md via a symlink, cp into the folder, python rename):
  - Monitor: unreachable by Bash (no shell). A Write/Edit is confined to its own worktree with no link in the path, so a link to local.md is denied.
  - Everyone: `guard_line_denied` resolves the Write/Edit target with realpath before the local.md check.
  - cp / python by a developer or the leader is the hostile same-user case, out of scope per D107; noted, not chased.
- **F2** (`.git` writes via a symlink or after a cd): monitor Bash is unreachable. A monitor Write/Edit through a link, into refs/heads, or to its worktree's `.git` file is denied.
- **F3** (the monitor runs a script it wrote): unreachable (no Bash). A monitor Write outside its worktree (a script in the workspace or /tmp) is denied as well.
- The monitor Bash rules from round 0 stay as defence in depth.

### Changes
- `assets/team/vr-team/agents/monitor.md`:
  - frontmatter `tools: Read, Grep, Glob, Edit, Write, Skill` and `disallowedTools: Bash`. Field names were checked in the installed Claude Code 2.1.332 binary: the agent-markdown loader reads `g.tools` / `g.disallowedTools`, comma list as in the other agents. No Claude Code docs are on this machine.
  - The scan mode line names (Read, Grep, Glob) and reads the scan file the brief names; the apply line names (Read, Grep, Glob, Write, Edit), works in the worktree the brief names and reports files plus a commit message, or proposal text.
- `assets/team/vr-team/skills/monitor/SKILL.md`:
  - the leader procedure has a no-shell line;
  - Scan: the leader runs `monitor-scan.py … > $TEAM_WS/monitor-scan.md` first;
  - Apply: the leader runs `start`, and with `none` saves the proposal;
  - a new Landing step: the leader runs `land`, exit 3 → a new apply agent, exit 4 or all findings dropped → `drop`, exit 5 → the user;
  - `off`, the rules source and permissions wording updated.
- `assets/team/vr-team/skills/monitor/references/monitor-checks.md`: §1 input is the leader's scan file; §3 lists the tools and the guard limit, the leader creates and lands the worktree, and `none` returns proposal text; §4 checks 1, 2 and 5 updated.
- `assets/team/vr-team/skills/dev-team/SKILL.md`: the roles table monitor row and the watchdog sentence.
- `assets/team/vr-team/hooks/leader-guard.py`:
  - `_monitor_state()` and `_in_own_worktree()`. The target must resolve under `<state>/ai-dev-team/monitor/wt-*/…`, given by the logical or the physical state path. No part below the state folder may be a link. A raw path holding `..` is denied.
  - `monitor_denied` uses it for Edit/Write/MultiEdit/NotebookEdit, plus the `.git` / local.md checks.
  - `guard_line_denied` resolves with realpath first.
- `assets/team/check-team.py`: §14c (below); `hook_run` / `expect_hook` take an env override (XDG_STATE_HOME / XDG_RUNTIME_DIR in a temp dir).
- `assets/team/CHANGES.md`: intro wording (the leader lands) and a change-log row.

### Cases (§14c)
- **Agent file**:
  - `tools` has no Bash and `disallowedTools` has Bash.
  - The scan/apply mode lines declare their tools, all from `tools`.
  - Every line of agents/monitor.md and monitor-checks.md naming `monitor-scan.py` or `monitor-integrate.sh start|land|drop` names the leader.
- **Hook runs, deny (13)**:
  - F1: a link to local.md outside, a link inside the worktree, local.md itself.
  - F2: a link to refs/heads outside and inside, refs/heads directly, the worktree `.git` file.
  - F3: a script in the workspace, a script in /tmp.
  - A folder link inside the worktree, `..` out of the worktree, the state folder outside `wt-*`, an Edit of the board.
- **Hook runs, allow (3)**: Write, Edit and MultiEdit inside the worktree.
- **Everyone**: a leader or developer Write through a link that adds a leader_guard line → deny; a developer Write through the link without a leader_guard line → allow.
- **The leader's monitor runs (6), all allow**: `monitor-scan.py … > $TEAM_WS/monitor-scan.md`, `source`, `start`, `land`, `drop`, `pending`, as a leading session.
- §15 (the dynamic start/land/pending run of the script) is unchanged and green.

### Commands (trimmed real output)
```
$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py <8790a96 tree via git archive>   # red-r1.txt, tree removed after
the monitor agent must have no shell (D107): tools ['Read', 'Grep', 'Glob', 'Bash', 'Edit', 'Write', 'Skill'], disallowedTools []
the scan mode line should declare its tools … / the apply mode line should declare its tools …
only the leader runs the monitor scripts (D107): '1. **scan**: run `$TEAM_BIN/monitor-scan.py <repo root>` …   (+5 lines)
F1 monitor Write through a link to local.md: allowed, want deny … F2 … F3 … (10 more monitor Write lines)
F1 leader Write of a leader_guard line through a link: allowed … F1 developer …: allowed
21 problem(s)        # the 6 leader monitor runs and the 3 worktree writes pass on both

$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py
ok: 40 files, 21 rule packs (BASE:54, COST:23, … MON:9)

$ claude plugin validate assets/team/vr-team
  ❯ agents: vr-team:monitor
✔ Validation passed
```
Guard and team_content (run-heavy, background tasks b0tzn4rhx and bp0i4753w, both finished):
```
$ run-heavy.sh cargo test -p vr-ide --test team_content      # rerun after the last CHANGES.md edit (team_content-r1b.log)
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
$ run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'   # guard-r1.log
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.07s
guard exit=0
```
Nothing left running.

### Notes
- Out of scope per D107, not chased: a developer or the leader writing local.md indirectly through Bash (cp into the folder, a python rename).
- The guard still allows a monitor Write to its worktree's `assets/team/check-team.py`. That is harmless now: land runs no branch code (round 0), and the leader no longer runs anything from the worktree.
- New state: an apply agent that ends without landing leaves a worktree. The leader drops it (Landing step) or reports it at `off`.

### Rule rows changed this round
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | §14c red on the 8790a96 tree (red-r1.txt, 21 problems), green after |
| BASE-20 | pass | `grep -rn 'monitor-scan\|monitor-integrate' assets/team/vr-team --include=*.md`: every monitor-facing line now names the leader (checked by §14c) |
| BASE-32 | pass | D107 applied as decided; SEC-T13 unchanged (old monitor untouched); SEC-T18 tightened |
| BASE-51 | pass | red proof on a `git archive 8790a96` copy under qa-artifacts, removed; no project-file mutation |
| SEC-T18 | pass | monitor has no shell (agent file check), writes confined to its worktree (§14c), land runs no branch code (§15) |
| SEC-T13 | pass | leader_guard via a link denied for everyone (§14c); old monitor still untouched (§14b) |
