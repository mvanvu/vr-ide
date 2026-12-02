# T1c-team Guard hardening (security minors from the T1b re-check)

Worktree: .claude/worktrees/team-t1c (branch team-t1c, base ef986c9). Side fe. No staging, no commits.
Tools available: Bash, Read, Write, Edit, Skill, Agent (unused, BASE-18), Artifact, ToolSearch, SubagentHandback (+ Claude Docs MCP, unused).

## Progress
- 16:52 read board row, review_T1b-team.md Round 1 re-check, probes t2.py/g.sh (copied to qa-artifacts/T1c-team/), guard + check-team.py; originals copied to qa-artifacts/T1c-team/*.orig
- 16:55 red: new check-team.py cases written; run on the unchanged guard saved to qa-artifacts/T1c-team/red.txt
- 16:57 green: guard changed (monitor git + sed); check-team.py ok; reviewer probe (probe-after.txt) all closed; real worktree check realwt.txt
- 17:00 plugin validate passed; Rust guard started through run-heavy (background, log qa-artifacts/T1c-team/guard.log)

## Files changed (repo-relative)
- `assets/team/vr-team/hooks/leader-guard.py`
  - Monitor git (`monitor_git_denied`, SEC-T18 / MON-5):
    - `GIT_ENV_DIR`: any mention of `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_INDEX_FILE`, `GIT_NAMESPACE`, or `pushd` / `popd`, makes the directory unknown, so a worktree-local verb is denied. This covers an inline assignment, `export` earlier on the line and `env X=`.
    - `_git_dir_of`: the directory is unknown when the number of `cd`/`chdir` words is not the number of readable `cd` steps (`builtin cd`, a bare `cd`, `if cd …`), or when a `)`, `(` or backtick follows the first cd step (a cd in a subshell or substitution that has ended).
    - `MONITOR_GIT_ALWAYS` (case-insensitive) is always denied: `git -c alias.|include.|includeif.…`, `--config-env=alias.…`, `git config … alias.|include.`, `git symbolic-ref`, `git worktree add|move`, and any `GIT_CONFIG*=` assignment (GIT_CONFIG_COUNT/KEY/VALUE aliases).
    - `_plain_words` + `GIT_WORD`: the command is read with quotes and escapes taken out of words. When that shows more `git` words than the raw text (`g\it`, `'g'it`, `$'git'`, `g''it`), the call is denied. `VAR_GIT_VERB` denies a command word that is a bare `$VAR` / `${VAR}` / `$(…)` / backticks followed by a git verb (`G=git; $G merge`). `$TEAM_BIN/x.sh … 'rebase'` is not matched (the word holds a `/`).
    - **Optional HEAD check: done.** `_in_monitor_worktree` now also requires the worktree's HEAD (via the `.git` file's `gitdir:` or a `.git` folder) to read `ref: refs/heads/team-rules/…`, or, while a rebase stops with HEAD detached, `rebase-merge|rebase-apply/head-name` to name a team-rules branch. Why: the check costs two small file reads. It also closes three gaps the text rules cannot see: a `cd` into a missing `wt-*` folder that fails while git runs in the caller's directory, a worktree whose HEAD was switched to master by any means, and a plain directory named `wt-*`. `rebase --continue` / `--abort` during a stopped rebase still pass (proved on a real `git worktree add`, realwt.txt).
    - MONITOR_GIT_REASON gained one sentence: plain `git` with `-C <worktree>`, plus the refused forms.
  - COST-8 (`sed_fanout_denied`):
    - The token branch checks every sed segment of every line, also lines that match SED_FANOUT. On such a line, `{}` and the `for` loop variable count as scratch, because `_fanout_scratch_only` has already proven the loop/find targets.
    - New `_command_at`: the program word comes after `VAR=x`, shell keywords (`do then else elif if while until ! { time nohup exec`) and `env` / `command` of any path, with their options (`-u X`, `-C X` skip two). `env -S` gives -1 → denied when the segment names sed.
    - SED_FANOUT's `-exec` branch accepts a wrapper or path before sed (`-exec /usr/bin/env sed`, `-exec /bin/sed`), and `_fanout_scratch_only` skips the same wrappers after `-exec`, so a scratch-only `find /tmp/x -exec /usr/bin/env sed -i …` stays allowed.
- `assets/team/check-team.py` — docstring §13/§14 updated; §13 +15 sed cases (10 deny / 5 allow); §14 fixture now builds real-layout linked worktrees (`.git` file → `<repo>/.git/worktrees/<name>/HEAD`): team-rules wt, a wt on master, a wt mid-rebase with detached HEAD. Cases take an optional cwd. +29 monitor cases (22 deny / 7 allow), and the developer-agent check now covers 5 commands (merge, log, diff, status, escaped `g\it log`).

## Case table (red = unchanged guard, qa-artifacts/T1c-team/red.txt: 29 problems; green = changed guard)
| # | Command (shape) | cwd | Want | Red | Green |
|---|---|---|---|---|---|
| S1 | `find /tmp/x -exec sed -i … {} + ; sed -i … src/a.rs src/b.rs` | – | deny | allow | deny |
| S2 | `for f in /tmp/a /tmp/b; do sed -i … "$f"; done; sed -i … src/a.rs src/b.rs` | – | deny | allow | deny |
| S3 | `/usr/bin/env sed -i … src/a.rs src/b.rs` | – | deny | allow | deny |
| S4 | `command sed -i … src/a.rs src/b.rs` | – | deny | deny | deny |
| S5 | `/usr/bin/sed -i … src/a.rs src/b.rs` | – | deny | deny | deny |
| S6 | `env -u LANG sed -i … src/a.rs src/b.rs` | – | deny | allow | deny |
| S7 | `env -S "sed -i … src/a.rs src/b.rs"` | – | deny | allow | deny |
| S8 | `if true; then sed -i … src/a.rs src/b.rs; fi` | – | deny | allow | deny |
| S9 | `find src -exec /usr/bin/env sed -i … {} +` | – | deny | allow | deny |
| S10 | `find src -exec /bin/sed -i … {} +` | – | deny | allow | deny |
| S11 | `find /tmp/x -exec sed -i … {} + ; sed -i … src/a.rs` | – | allow | allow | allow |
| S12 | `/usr/bin/sed -i … src/a.rs` | – | allow | allow | allow |
| S13 | `find /tmp/x -exec /usr/bin/env sed -i … {} +` | – | allow | allow | allow |
| S14 | `env LC_ALL=C sed -i … /tmp/x/a.md /tmp/x/b.md` | – | allow | allow | allow |
| S15 | `for f in /tmp/a /tmp/b; do sed -i … "$f" /tmp/x/log; done` | – | allow | allow | allow |
| M1 | `GIT_DIR=<repo>/.git GIT_WORK_TREE=<repo> git merge …` | wt | deny | allow | deny |
| M2 | `export GIT_DIR=<repo>/.git; git merge …` | wt | deny | allow | deny |
| M3 | `env GIT_COMMON_DIR=<repo>/.git git -C <wt> merge …` | repo | deny | allow | deny |
| M4 | `pushd <repo> && git merge …` | wt | deny | allow | deny |
| M5 | `(cd <wt>); git merge …` | repo | deny | allow | deny |
| M6 | `x=$(cd <wt>); git merge …` | repo | deny | allow | deny |
| M7 | `builtin cd <repo>; git merge …` | wt | deny | allow | deny |
| M8 | `cd <state>/wt-missing 2>/dev/null; git merge …` | repo | deny | allow | deny |
| M9 | `git -C <wt on master> merge …` | repo | deny | allow | deny |
| M10 | `git -C <wt> -c alias.mg=merge mg …` | repo | deny | allow | deny |
| M11 | `git -c ALIAS.mg=merge -C <repo> mg …` | repo | deny | allow | deny |
| M12 | `git -C <wt> -c include.path=/tmp/a.cfg mg …` | repo | deny | allow | deny |
| M13 | `git -C <wt> config alias.mg merge` | repo | deny | allow | deny |
| M14 | `GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.mg … git -C <wt> mg x` | repo | deny | allow | deny |
| M15 | `g\it -C <repo> merge …` | repo | deny | allow | deny |
| M16 | `g\it merge …` | wt | deny | allow | deny |
| M17 | `'g'it -C <repo> merge …` | repo | deny | allow | deny |
| M18 | `G=git; $G -C <repo> merge …` | repo | deny | allow | deny |
| M19 | `git -C <wt> symbolic-ref HEAD refs/heads/master && git -C <wt> merge --ff-only …` | repo | deny | allow | deny |
| M20 | `git -C <repo> worktree add -f <state>/wt-x master` | repo | deny | allow | deny |
| M21 | `git -C <repo> worktree move <wt> <state>/wt-y` | repo | deny | allow | deny |
| M22 | `git rebase master` | wt | allow | allow | allow |
| M23 | `git rebase --continue` (HEAD detached, rebase-merge/head-name = team-rules) | wt-3 | allow | allow | allow |
| M24 | `git -C <repo> worktree list` | repo | allow | allow | allow |
| M25 | `git -C <wt> log -1 --format=%H` | repo | allow | allow | allow |
| M26 | `git -C <repo> status --short` | repo | allow | allow | allow |
| M27 | `$TEAM_BIN/monitor-integrate.sh land <wt> 'Merge rule: rebase notes'` | repo | allow | allow | allow |
| D1–5 | developer agent: `git -C <repo> merge x`, `log --oneline -3`, `diff --stat`, `git status --short`, `g\it -C <repo> log -1` | repo | not a monitor rule | allow | allow |

All the earlier §13 (29) and §14 (25 + 2 hook runs) cases stay green. Among them: the monitor's rebase / cherry-pick / merge / `reset --hard` inside its own wt, plain scratch sed (`/tmp`, scratchpad, qa-artifacts, `$TMPDIR` from the environment), and multi-file `perl -pi -e`.

## Commands run (trimmed real output)
```
$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py        # before the guard change (red.txt)
vr-team/hooks/leader-guard.py: sed fan-out guard should deny: "find /tmp/x -exec sed -i 's/a/b/' {} + ; sed -i 's/a/b/' src/a.rs src/b.rs"
… (8 sed, 21 monitor lines)
29 problem(s)

$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py        # after
ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)

$ PYTHONDONTWRITEBYTECODE=1 python3 -I qa-artifacts/T1c-team/t2.py   # reviewer probe, pointed at the t1c guard (probe-after.txt)
every one of the 20 monitor lines: DENY (GIT_DIR / export GIT_DIR / pushd / -c alias / g\it / symbolic-ref / worktree add included)
sed: True for every bypass incl. "find /tmp/x -exec sed … ; sed -i … src/a.rs src/b.rs" and "/usr/bin/env sed …"; False for /tmp and qa-artifacts files
(note: "git rebase master" in the probe's real-state wt-20261129-1 is now DENY because that folder does not exist — the HEAD check)

$ PYTHONDONTWRITEBYTECODE=1 python3 -I qa-artifacts/T1c-team/realwt.py <guard>   # real `git worktree add`, scratch repo removed after (realwt.txt)
ok  rebase in team-rules wt denied=False
ok  rebase --continue while detached in a team-rules rebase denied=False
ok  merge in a detached wt (no rebase) denied=True
ok  merge in a wt on a non team-rules branch denied=True
all ok

$ claude plugin validate assets/team/vr-team
✔ Validation passed

$ git status --short --ignored assets/team      # no __pycache__ written
 M assets/team/check-team.py
 M assets/team/vr-team/hooks/leader-guard.py
```

## Guard
`(cd <worktree> && $TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings')` — background task bdomh0l7a, finished, full log qa-artifacts/T1c-team/guard.log (no Rust changed):
```
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/team-t1c/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 24s
exit=0
```
- 17:03 guard passed; notes complete; nothing left running

## Deviations from the plan
- None in scope. Beyond the brief's list, these were closed because they are the same class of bypass: `include.` / `includeif.` config and `GIT_CONFIG*` env (aliases by another route), `git config alias.`, `GIT_INDEX_FILE` / `GIT_NAMESPACE`, `builtin cd` and a cd inside an ended subshell or substitution, `$VAR` as the git command word, `if/then` sed, `env -u` / `env -S`, and `-exec /bin/sed`. Each has a case above.
- symbolic-ref is denied in every form, reads included, as the brief says. The monitor can use `git branch --show-current` instead.

## Out-of-scope issues noticed (not fixed)
- `git rebase <upstream> <branch>` inside a team-rules wt switches to `<branch>` first. For a branch checked out elsewhere git refuses, but a branch not checked out anywhere (another team-rules branch, a feature branch) would be rewritten. The HEAD check runs before the switch, so it does not catch this. Possible follow-up: deny a second positional argument to rebase / a refspec to pull for monitors.
- `git worktree remove` / `prune`, `git replace`, `git tag -f`, and `git notes` are not monitor-guarded.
- A multi-line `for` loop, or `while read f; do sed -i … "$f"; done < list`, still slips past COST-8. The fan-out regex reads one line at a time.
- A script file the monitor writes under /tmp and then runs is outside any text guard (MON-5 text forbids it).
- Kept as P3 by the leader: `land` runs the worktree's own check-team.py.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| sed program-word detection | `sed_fanout_denied` segment loop, `_fanout_scratch_only` | extracted into `_command_at`, used by both |
| directory of a git call | `_git_dir_of`, `_in_monitor_worktree` | extended in place |
| reviewer bypass list | /tmp/…/scratchpad/t2.py | copied to qa-artifacts/T1c-team/t2.py, path retargeted, used as a probe |
| capabilities.md | `grep -n guard .ai-dev-team/capabilities.md` | nothing new for the index (internal guard helpers) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only assets/team/check-team.py and assets/team/vr-team/hooks/leader-guard.py |
| BASE-3 | pass | the 29 new deny cases were written first and failed on the unchanged guard (qa-artifacts/T1c-team/red.txt); green after |
| BASE-4 | pass | trimmed output above (check-team, probe, realwt, validate, guard) |
| BASE-5 | pass | the Rust guard ran through run-heavy.sh; check-team / validate are light single scripts |
| BASE-6 | pass | code and notes in English; comments explain why |
| BASE-7 | pass | no commit, nothing staged |
| BASE-9 | pass | this task is boundary hardening: guard input (the command text) is normalised (quotes, escapes) before matching; unreadable forms are denied, never allowed |
| BASE-10 | pass | only check-team.py (the guard's test) plus the mapped guard |
| BASE-11 | pass | no stash/checkout/restore/reset |
| BASE-13 | pass | nothing untracked deleted in the tree; the scratch repo realwt/ was created and removed under qa-artifacts |
| BASE-14 | pass | the Rust guard ran as a background task; the turn ended until it finished; no waiting loop |
| BASE-15 | pass | only my own background task bdomh0l7a; no pkill |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed; nothing written to $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section from the start |
| BASE-24 | pass | no index/history change in the tree (the scratch repo's git commands ran under qa-artifacts only) |
| BASE-25 | pass | see Guard: exactly `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` through run-heavy.sh |
| BASE-32 | pass | SEC-T18 kept and tightened; nothing in D100 is changed |
| BASE-38 | pass | no formatter run |
| BASE-49 | pass | git worktree layout taken from a real `git worktree add` (realwt.py), not assumed |
| BASE-51 | pass | no mutation of a project file was needed (tests came before the code); baselines in qa-artifacts/T1c-team/*.orig, never copied back |
| BASE-54 | pass | scratch only under $TEAM_WS/qa-artifacts/T1c-team/; PYTHONDONTWRITEBYTECODE=1 / `-I`, `git status --ignored` shows no __pycache__ |
| COST-1 | pass | Rust guard through run-heavy.sh |
| COST-3 | pass | no sleep/pgrep |
| COST-8 | pass | edits through the Edit tool, grouped per file; no python heredocs (the scratch script is a file) |
| COST-9 | pass | nothing left running (guard task finished) |
| COST-10 | pass | `grep -rn` over assets/team for the changed functions: only check-team.py references them |
| COST-13 | pass | probes and scripts in $TEAM_WS/qa-artifacts/T1c-team/ |
| COST-16 | pass | guard output in qa-artifacts/T1c-team/guard.log, only a tail quoted |
| SEC-T18 | pass | check-team §14 (+22 deny / 7 allow, hook runs green), reviewer probe all DENY, realwt.txt |

n-a: BASE-2 (no API contract) · BASE-8 (no dependency) · BASE-12 (no other repository written) · BASE-20 (nothing removed; the old `segment[0] in ('env','command')` loop became `_command_at`, which has the same callers) · BASE-21 (no secrets in output) · BASE-22 (new names follow neighbouring guard constants: GIT_ENV_DIR, MONITOR_GIT_ALWAYS) · BASE-23 (one entry point: the guard functions, also run through the real hook in §14) · BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-33, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-46, BASE-47, BASE-53 (no rewrite, shared data, third-party code, browser, container, outside system, app, schema, test runner settings, access rule, fake adapter, live defect, computed value or stored value) · BASE-34 (no blocked step) · BASE-35 (no USER-n applies to the guard) · BASE-45 (no AC-n in the brief) · BASE-48 (no machine state reported) · BASE-50 (not a verifier) · BASE-52 (no user request closed) · COST-2 (only my own role's checks) · COST-4 (no full suite) · COST-5 (no browser/server) · COST-6 (no audit) · COST-7 (no API/DOM read) · COST-11 (no e2e) · COST-12, COST-22 (leader) · COST-14 (no CI) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20, COST-21 (qc) · COST-23 (no long run)

## Fix round 1
Base 703bcc8 (worktree .claude/worktrees/team-t1c). Inputs: review_T1c-team.md (F1–F4), decisions.md D105, the reviewer's probes (copied into qa-artifacts/T1c-team/: probe.py, probe2-4.py, mon.txt). Nothing staged or committed. Round-0 baselines: qa-artifacts/T1c-team/leader-guard.py.r0, check-team.py.r0.

### Per finding
- **F1 (medium, global options / empty -C / continuations / cd options / verb in a variable): fixed by D105.** For monitor agents the deny list is replaced by an allowlist. Each git call is tokenised with shlex, so quotes and escapes are resolved the way the shell does it. It is allowed only when all of these hold:
  - The globals are only `-C <non-empty literal>`, `--no-pager` or `-P`. Everything else is denied: `-p`, `--no-optional-locks`, `--exec-path`, `--git-dir`, `--work-tree`, `-c`, `-C ''`.
  - The verb is a literal from the read list. A `$v`, `${v}`, a backtick or `$(…)` is denied.
  - A `\<newline>` is joined first, as the shell does, so the continued words are checked too.
  - `cd` no longer matters: the directory never makes a write allowed.
- **F2 (medium, branch switch before the HEAD check, `rebase master <other>`, `pull . x:master`): fixed by D105.** checkout, switch, rebase, pull, merge, cherry-pick, reset and every other non-read verb are denied for a monitor everywhere, its own worktree included. Its own-worktree history work goes through `monitor-integrate.sh` (land does the rebase).
- **F3 (low, fail-open, nested .git): fixed.**
  - `monitor_git_denied` wraps its whole check in `try/except Exception: return True`. A NUL anywhere in the command denies.
  - `__main__`'s catch-all now denies when the event is a monitor's PreToolUse Bash call (new `_monitor_bash` / `EVENT`). For every other agent and the leader it still allows. Proven through the hook entry with a non-dict `tool_input`: denied for the monitor, no output for a developer.
  - Nested `.git` no longer matters: no file is read to allow a write.
- **F4 (minor, COST-8): fixed.**
  - `sed_fanout_denied` now splits each line into command-list items (`_units`: `;`, `&&`, `||` and `&`; a for/while/until loop up to its `done` stays one item). Each item is checked on its own.
  - A loop variable counts as scratch only inside its own loop, and only when the whole list is scratch. `{}` counts only inside its own find -exec.
  - The program after `-exec` must be sed itself, found with `_command_at`, so `find src -exec grep -l 'sed -i' {} +` is allowed again. A shell `-exec sh -c '…sed -i…'` counts as sed: it needs scratch roots, and its string is checked again.
  - `_command_at` now also skips `sudo`, `doas`, `nice`, `timeout <time>`, `busybox`, `exec -a`, `stdbuf`, `ionice` and `setsid`. Each wrapper skips only its own value-taking options (`env -i` no longer swallows the program).
  - The line pre-filter strips `\`, `'` and `"`, so `s\ed` is checked. A top-level `bash -c "sed -i …"` string is checked again.
  - `SED_FANOUT` and `_fanout_scratch_only` were removed (no other callers: `grep -n` over assets/team).
- **Out-of-scope list items now closed:** `worktree remove` / `prune`, `replace`, `tag -f` (all denied: not on the allowlist).

### What a monitor may run (leader-guard.py `GIT_READS` and friends)
- **Read verbs:** status, log, show, diff, rev-parse, ls-files, cat-file, merge-base, for-each-ref. I added rev-list, ls-tree, show-ref, blame, describe and shortlog: they read only, and the monitor uses them to inspect branches.
- **`--output*`:** denied on every verb (diff, log and show would write a file).
- **branch / tag:** listing form only. Known listing options; short flags `avrli` / `li` / `-n<k>`; a name pattern only with `--list` / `-l` or as the value of `--contains` / `--merged` / `--points-at` / `--format` / `--sort`.
- **worktree:** `worktree list` with `--porcelain`, `-v` or `-z`.
- **config:** a get/list flag (`--get*`, `-l`, `--list`, or the `get` / `list` subcommand) and no write flag.
- **monitor-integrate.sh:** allowed as `$TEAM_BIN/monitor-integrate.sh`, where TEAM_BIN is unset on the line or set to this copy's path, or as its real path, also through `bash`/`sh`. Its arguments are data, so a commit message may name git verbs.
- **Denied besides those:**
  - GIT_* variables (any token starting `GIT_`) and `env -S`.
  - A program word from a variable or substitution.
  - A runner (sh, bash, eval, python, perl, timeout, sudo, ssh …) given a bare `$x` / `$(…)` argument.
  - A `git-<verb>` program, a copy of the git binary (`cp /usr/bin/git`, `cat /usr/bin/git >`), or git hidden in a word (`G=git`, `["git","merge"]`).
  - A code string with a git write: `bash -c`, `perl -e`, `python3 -c`, and a heredoc piped into a shell. These are re-parsed (depth limit 6).
  - Substitution bodies, including `<(…)`, are checked as commands.
- **Kept as data:** a `cat` / `tee` note heredoc, and the arguments of grep, rg (without `--pre`), echo, printf, jq, head, tail, wc, sort, ls and similar. The exception is a line that pipes into a shell or interpreter.
- **HEAD check: removed.** `_in_monitor_worktree`, `_git_dir_of`, `_read_first_line`, `monitor_state_dir`, the cd/GIT_ENV_DIR/MONITOR_GIT_ALWAYS/VAR_GIT_VERB regexes, `GIT_HISTORY` and `WORKTREE_LOCAL` are gone. With no write verb allowed anywhere, the directory or branch of a call never decides anything. `grep -n` shows no remaining reference in assets/team.
- **Monitor docs:** not changed. `agents/monitor.md` ("Never `git` commands in the watched repository itself — `monitor-integrate.sh` does them") and `monitor-checks.md` §3 / §4.5 already route every git write (start, land with its commit and rebase, drop) through the script. The exit-5 text says "do not retry by hand". No instruction tells the monitor to run a git write itself.
- **Other agents:** leader, developer, qc and reviewer are untouched; `monitor_git_denied` returns False before any parsing when the agent type does not end in `monitor`. New check: 4 agent types × 6 commands (merge, log, status, GIT_DIR, `g\it`, `-c`) are never denied by it.

### check-team.py
- §13: +27 sed cases (F4 cases, wrappers, quoting, shells, no false denials).
- §14: rewritten for D105. **98 monitor deny cases** cover every probe of the T1b re-check, review F1–F3, mon.txt and the extra routes. **34 allow cases** cover each read verb and listing form, `monitor-integrate.sh` in its 4 spellings, `monitor-scan.py`, grep/rg/find-grep of "git merge", and a note heredoc. Plus the other-agents check, the exception-denies check (the inner check patched to raise), and 4 hook runs.
- The HEAD-check fixture (linked worktrees, wt-evil) is removed with the code it tested.

### Commands (trimmed real output)
```
$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py            # new checker, round-0 guard (scratch copy, removed after; red-r1.txt)
54 problem(s)      # 47 "should deny" (F1/F2/F3/F4 shapes), 6 "should allow" (find -exec grep 'sed -i', merge-base,
                   #  log --grep 'git merge', find -exec grep 'git merge' …), 1 hook run: monitor non-dict input allowed (fail-open)

$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py            # new checker, new guard
ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)

$ PYTHONDONTWRITEBYTECODE=1 python3 -I qa-artifacts/T1c-team/mon-run.py <guard> qa-artifacts/T1c-team/mon.txt   # reviewer's full list (mon-after.txt)
63/63 as expected   # every "expect DENY" denied; reads allowed; own-wt merge/rebase/cherry-pick now denied (D105); @dev never denied

$ claude plugin validate assets/team/vr-team
✔ Validation passed

$ git status --short --ignored assets/team
 M assets/team/check-team.py
 M assets/team/vr-team/hooks/leader-guard.py
```

### Guard
`(cd <worktree> && $TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings')`. It ran as background task bhmpfooui, which has finished. The full log is in qa-artifacts/T1c-team/guard-r1.log. No Rust changed.
```
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.51s
exit=0
```

### Known limits (kept as P3 per the review)
- A script file the monitor writes and then runs (`bash /tmp/x.sh`). Python building the word `git` from pieces (`"gi"+"t"`).
- A multi-line or `while read` sed loop.
- **False denials the monitor may now see:** `command -v git`, `jq`/`awk` programs that contain the text "git merge", and a path argument with a `/git/` component in a non-data command. The reason text tells it to use grep/rg and plain read-only git.

### Rule rows changed this round
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | the new cases were written against D105, and red on the round-0 guard: red-r1.txt, 54 problems |
| BASE-9 | pass | an allowlist for monitors: a form the guard cannot read is denied (unread verb or program word, NUL, unparsable line with git, `env -S`, an error inside the check → deny) |
| BASE-20 | pass | removed helpers have no remaining reference (`grep -n` over assets/team: none) |
| BASE-51 | pass | no project-file mutation; the red run used a scratch copy of assets/team in qa-artifacts with the r0 guard, removed after |
| BASE-25 | pass | Guard above, exactly as written, through run-heavy.sh |
| SEC-T18 | pass | §14 98 deny / 34 allow plus hook runs; mon.txt 63/63 |
| COST-8 | pass | §13 +27 cases incl. F4 and the find -exec grep false denial; edits through Edit / single-file sed splices of blocks prepared under qa-artifacts |
| COST-9 | pass | nothing left running (bhmpfooui finished) |
| SEC-T18 note | – | D105 is followed: only read-only git for monitors; writes only through monitor-integrate.sh |

- 17:18 fix round 1 done; guard passed; nothing left running

## Quick pass (round 1 re-check, two low gaps)
- **Line continuation:** fixed. leader-guard.py `_monitor_command_denied` now drops `\<newline>` with nothing, as the shell does (it used to insert a space). `g\<newline>it -C <repo> merge …` and the same inside `bash -c '…'` are denied.
- **Globbed program word:** fixed. New `_brace_words` (`{a,b}` lists and `{a..c}` ranges, at most 64 words) and `_expanded_git` (fnmatch, new `import fnmatch`).
  - A program word with glob or brace syntax is never read, so it is denied for a monitor.
  - An argument is denied when one of its expansions is `git` or `git-<verb>`, or a glob with more than wildcards matches one (`cp /usr/bin/gi? /tmp/g`).
  - Arguments that are only wildcards pass, such as `find -name '*'`.
- **check-team.py §14:**
  - +10 deny: `g\<nl>it`, `bash -c 'g\<nl>it …'`, `/usr/bin/gi?`, `g[i]t`, `g*t`, `g{i,x}t`, `g{h..j}t`, `timeout 5 gi?`, `cp /usr/bin/gi?`, `cp /usr/bin/{git,ls}`.
  - +3 allow: `monitor-scan.py --files /tmp/x/*.jsonl`, `find <repo> -name '*' -newer …`, `git log -3 \<nl> --oneline`.
- Red (unchanged guard, qa-artifacts/T1c-team/red-qp.txt): 9 problems, the 9 new deny cases above. The allows were already green.
  - `cp /usr/bin/{git,ls}` was added after that run. It was already denied by the existing "git hidden in a word" rule, so it is a regression case, not a red one. A scratch-copy mutation of the new brace line stayed green for the same reason.
- Green:
```
$ PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py
ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)
$ python3 -I qa-artifacts/T1c-team/mon-run.py <guard> mon.txt
63/63 as expected
$ claude plugin validate assets/team/vr-team
✔ Validation passed
$ (cd <worktree> && $TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings')   # qa-artifacts/T1c-team/guard-qp.log
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.23s
exit=0
$ git status --short --ignored assets/team
 M assets/team/check-team.py
 M assets/team/vr-team/hooks/leader-guard.py
```
- **P3 (accepted per the reviewer):** a Bash redirect into `<repo>/.git/config` (for example `core.fsmonitor` or `diff.external`) turns a read verb into code execution. The text guard does not see it, and MON-5 forbids it in text.
- Leftover scratch file: qa-artifacts/T1c-team/leader-guard.py.qp, a copy of the guard used for the mutation run. My `rm` of it was refused by a safety check because it sat in the same command as `bash -c`. It is harmless; delete it by hand if wanted.
- Nothing left running.
- 17:11 fix round 1: read review_T1c-team.md + D105; monitor docs already route git writes through monitor-integrate.sh (no doc change); baselines *.r0; probes copied
- 17:16 fix round 1: allowlist + sed units written; check-team green
