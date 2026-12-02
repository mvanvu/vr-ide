# Review T1c-team — guard hardening (security)

Commit 703bcc8 (worktree .claude/worktrees/team-t1c). Reviewer tools: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- assets/team/vr-team/hooks/leader-guard.py — read (diff; plus main(), sed helpers, monitor helpers)
- assets/team/check-team.py — read (diff, hook-run block)

## Verification run
- `check-team.py` from a scratch copy: `ok`, exit 0. The same copy with the guard at HEAD~1 gives 29 problems, so the red→green claim holds.
- Every bypass listed in the T1b Round 1 re-check is now **denied**. Probe file: scratchpad `probe.py` / `mon.txt` on a fake linked-worktree layout.
- How a monitor is identified: `main()` runs `monitor_git_denied` only when `agent_id` is set, and that function returns False unless the harness-set `agent_type` ends in `monitor`.
  - The leader (no `agent_id`) is never affected. Its `git -C <wt> add/commit/merge` stays allowed.
  - Developer, qc and reviewer git reads and writes are allowed: merge, `-c alias`, GIT_DIR, symbolic-ref were all probed.
  - The monitor's normal reads (log, diff, status, show, rev-parse, worktree list, config --get, branch --show-current) and the merge / rebase / cherry-pick inside its own team-rules worktree all stay allowed.
- `_command_at` and `sed_fanout_denied` threw nothing on odd input (empty, `(`, `env -u`, `env -C`, an unterminated quote, `; ; |`). An out-of-range index from `_command_at` is guarded by every caller.
- How exceptions are handled: `__main__` catches every exception and **allows** the call. For ordinary tool calls that is right: a guard bug must not break the session. For the monitor-only check it is wrong, see F3.
- HEAD check: a `.git` symlinked to the repo's `.git` is denied. A `gitdir:` pointing to the main repo is denied. A HEAD written as `ref: refs/heads/team-rules/../master` passes the guard, but git rejects that refname (check_refname_format), so it has no effect. Uncertain: I could not run real git here, because the ai-dev-team guard blocks commit-tree / merge in scratch.

## Findings

**[medium] leader-guard.py:894 `GIT_HISTORY`, :898 `CD_STEP`, :915 `VAR_GIT_VERB` — CWE-184: plain git calls on the main repo still pass (SEC-T18)**
- Data path: the monitor's Bash command goes to the regex denylist, then to `git merge` on master.
- Exploit: each of these is allowed, and the last three were also confirmed through the real hook entry:
  - `git -p -C <repo> merge team-rules/x`, also with `--no-optional-locks`, `--no-replace-objects` or `--exec-path=…` (`GIT_HISTORY` accepts only a closed set of global options; an unknown one means no match at all).
  - `git -C '' -C <repo> merge …` and `git -C "" merge …` with cwd = repo (`_plain_words` removes `""`, so `-C\s+\S+` swallows the verb).
  - `git \<newline> -C <repo> merge …`.
  - `cd -P <repo>; git merge …` or `cd -- <repo>; …` from the worktree (`-P` / `--` is taken as the directory, so it resolves to `<wt>/-P`, which is inside the worktree).
  - `v=merge; git -C <repo> $v x`.
- These are ordinary flags, not obfuscation. They also contradict the notes' BASE-9 claim that "unreadable forms are denied".
- Fix (monitor only): tokenize each simple command with `_line_tokens`. For any `git` word, skip *every* option. Deny when the subcommand is a `$…` / backtick, when a `-C` value is empty, or when a `\<newline>` appears. In `CD_STEP`, skip `cd` options (`-P|-L|-e|-@|--`). Add one case per shape to §14.

**[medium] leader-guard.py:934 `_in_monitor_worktree` — CWE-367: the HEAD check reads the state before the command, so a branch switch earlier in the same call moves master**
- Exploit: each of these is allowed:
  - `git -C <wt> checkout --ignore-other-worktrees master && git -C <wt> merge --ff-only team-rules/x`. The same works with `switch`. This is the same route as the symbolic-ref one this task closes.
  - `git -C <wt> checkout -B master team-rules/x`
  - `git -C <wt> rebase master <other-branch>` (out-of-scope item 1)
  - `git -C <wt> pull . team-rules/x:master`
- Fix: for a monitor, always deny `checkout|switch` that has `--ignore-other-worktrees`, `-B` or `-C`, and deny a `checkout|switch` to any branch in a command that also holds a worktree-local verb. Deny `rebase` with a second positional argument and `pull` with a `src:dst` refspec, as `fetch` already does.

**[low] leader-guard.py:926/955 and :1335 — CWE-636: the monitor check fails open, and a nested `.git` is not seen**
- Fail open: create `<state>/wt-q/.git` holding `gitdir: /x\0y`, then run `git -C <state>/wt-q merge x; git -C <repo> merge team-rules/x`. `_read_first_line` raises a ValueError (it catches only OSError), and the hook allows the call. Confirmed through the hook entry.
- Nested `.git`: `git -C <wt>/sub merge --ff-only team-rules/x`, with `<wt>/sub/.git` holding `gitdir: <repo>/.git`, is allowed. The guard reads the HEAD of the top `wt-*` folder, but git discovers the nested one, which is master.
- Fix:
  - Catch `(OSError, ValueError)` in `_read_first_line`.
  - Wrap the body of `monitor_git_denied` in `try/except Exception: return True`. Only monitor agents can be denied by that, so no false denials elsewhere.
  - Walk up from `where` to the first `.git`, as git does, and require it to be `<state>/wt-*/.git`.

**[minor] leader-guard.py:684/796 — COST-8: a second find or loop on one line is not checked, and one false denial**
- Not checked: `find /tmp/x -exec sed -i … {} + ; find src -exec sed -i … {} +` and `…; for g in src/*.rs; do sed -i … "$g"; done` are both allowed. `_fanout_scratch_only` reads only the first find / for, and `allowed` adds `{}` and *every* loop variable.
- False denial: `find src -exec grep -l 'sed -i' {} +` is now denied (the wider `-exec` regex at :602).
- Fix: run `_fanout_scratch_only` per `;` / `&&` segment. Count `{}` / a loop variable as scratch only inside its own segment. Require sed to be the `_command_at` word after `-exec`, not just any word.

## Out-of-scope list
- **Fix now** (each is one regex term next to F2): rebase with a second positional argument and pull with a refspec (both in F2). Also `git worktree remove [--force]` and `prune` for the monitor: `remove --force` of a developer worktree loses uncommitted work (MON-1), and `monitor-integrate.sh drop` already does the monitor's own cleanup.
- **P3**: `replace`, `tag -f`, `notes` (they do not move branch refs); multi-line or `while read` sed loops (COST-8 is a cost rule); scripts written to /tmp (no text guard can see them; the MON-5 text covers it).

## Rule check T1c
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff touches only the 2 mapped files |
| BASE-3 | pass | HEAD~1 guard → 29 problems; HEAD → ok (my scratch run) |
| BASE-4 | pass | trimmed outputs in notes, reproduced |
| BASE-9 | fail | the claim "unreadable forms denied" is contradicted by F1, F3 |
| BASE-16 | pass | `_command_at` shared by both sed paths |
| BASE-20 | pass | old env/command stripping replaced, no stale callers |
| BASE-50 | pass | reviewer: worktree `git status --ignored` clean; probes only in scratchpad |
| COST-8 | pass | listed shapes denied; residual gaps and one false denial in the minor above |
| SEC-T18 | fail | listed bypasses closed, but F1/F2 leave plain routes to master |

CHANGES_REQUESTED

## Round 1 re-check

Scope: `git diff 703bcc8` in the T1c worktree (uncommitted).

Files read:
- leader-guard.py — read (monitor allowlist, `_units` / sed per-item, `__main__`)
- check-team.py — read (§13 / §14 diff)

Verification:
- `check-team.py` from a scratch copy: ok, exit 0.
- My probes (scratchpad `probe5.py` plus the earlier `probe2.py` / `probe4.py`) ran against a scratch copy of the guard. The worktree stays clean.

### Earlier findings
- **F1: fixed.**
  - Denied: `git -p` / `--no-optional-locks` / `--exec-path` / `--output=`, `-C ''`, `$v` / `${v}` / backtick verbs, `cd -P`, and `\<newline>` between words.
  - Global options are limited to `-C <literal>`, `--no-pager` and `-P`. `--output*` is refused on every verb.
- **F2: fixed.** checkout, switch, rebase, pull, merge, reset, `worktree remove`, `tag -f` and `branch <new>` are denied everywhere. Branch, tag and config are accepted only in listing or get form.
- **F3: fixed.**
  - A NUL anywhere in the command denies.
  - The nested `.git` and a `gitdir:` holding a NUL no longer matter: those merges are denied outright.
  - At the hook entry, a non-dict `tool_input` or a list `command` denies for a monitor and is allowed for a developer.
- **F4: fixed.** These are denied: a second find or loop on the same line, a loop variable outside its own loop, `busybox` / `sudo` / `exec -a` / `s\ed`. `find src -exec grep -l 'sed -i' {} +` is allowed again.
- **Other agents:** developer, qc, reviewer and an empty agent type are never denied by the monitor check (merge, GIT_DIR, `g\it`, `-c`).

### Points the leader asked about
- **Read verbs.** rev-list, ls-tree, show-ref, blame, describe and shortlog belong on the list. None of them writes a ref, and none has an output-file option except the `--output` that is already refused. describe and status may refresh the index, which is harmless.
- **Word splitting.** These are all denied: `$(…)`, `<(…)`, backticks, `bash -c` / `python3 -c` / `ssh` strings, a heredoc fed to bash, `cat <<EOF | bash`, `printf … | sh`, `xargs sh -c`, `eval "$x"`, a shell function, `{git,merge}`, `alias g=git`, `strace` / `nice` / `timeout` wrappers, and `find -exec git`.
- **monitor-integrate.sh.** All 4 spellings are allowed, and a commit message that names `git merge` is treated as data. A `$(git merge)` in its arguments is still denied, and so is a command after it in the same call.
  - `/tmp/evil/monitor-integrate.sh` and `TEAM_BIN=/tmp/evil $TEAM_BIN/…` are allowed only as an ordinary unknown script. No special allowance applies to them: `_is_integrate` returns False. That is the accepted P3 "script the monitor writes and runs" class.
- **Errors fail closed for monitors only:** confirmed through the hook entry.

### New findings
**[low] leader-guard.py:1170 — CWE-180: a line continuation is joined with a space; the shell joins it with nothing**
- Exploit: `g\<newline>it -C <repo> merge team-rules/x` and `bash -c 'g\<newline>it -C <repo> merge …'` are both **allowed**. The guard reads `g it`; bash runs `git merge`.
- Fix: `re.sub(r"\\\r?\n", '', command)`. Add both cases to §14.

**[low] leader-guard.py:1153–1163 — CWE-155: a globbed program word is not seen as git**
- Exploit: `/usr/bin/gi? -C <repo> merge …`, `/usr/bin/g[i]t …` and `/usr/bin/g*t …` are **allowed**. Bash expands each to `/usr/bin/git`.
- Fix: in `_monitor_words_denied`, treat a word whose basename holds `*?[` (or a `{a,b}` brace list) as git when `fnmatch.fnmatchcase('git', name)` matches, or simply as unread. Add a §14 case.

Neither finding adds anything to the accepted P3 gap: `cat > /tmp/x.sh <<EOF … git merge … EOF; bash /tmp/x.sh` is allowed by design (MON-5 forbids it in text). The same holds for a Bash redirect that writes `<repo>/.git/config` (`core.fsmonitor`, `diff.external`) and so turns a read verb into code execution. Both new findings need deliberate obfuscation, so they are low and not blocking. Each fix is one line, so I recommend folding them into this commit.

### False denials
- Now denied: `command -v git`, `which git`, `git --version`, `awk '/git merge/'`, `python3 /opt/git/tool.py`, `cd ~/src/git-tools`.
- Still allowed: `ls` / `head` / `stat` of paths containing git, `cat .git/HEAD`, grep / rg / jq over "git merge" text, a note heredoc, `monitor-scan.py`, and piping git reads to `less`, `grep`, `xargs git show` or a file.
- None of the denied commands is part of a monitor's procedure: transcript scans, git reads, monitor-integrate.sh. The reason text names the alternatives. Acceptable: minor, no action needed.

### Rule check T1c (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | notes: new cases red on the r0 guard (54); my scratch run green |
| BASE-9 | pass | allowlist; unreadable words, NUL and errors deny for monitors; two obfuscation gaps filed low |
| BASE-20 | pass | removed helpers: no references left |
| BASE-50 | pass | reviewer: worktree untouched; probes only in scratchpad |
| COST-8 | pass | F4 shapes denied per item; the find-grep false denial is gone |
| SEC-T18 | pass | D105 allowlist: every round-0 route and 40+ new probes denied; residual gaps are low / P3 |

APPROVED

## Quick pass re-check

Scope: the uncommitted change on top of the round-1 tree. I diffed my round-1 scratch copy against the worktree.

Files read:
- leader-guard.py — read (`import fnmatch`, `_brace_words`, `_expanded_git`, the one call site, the line-continuation line)
- check-team.py — read (+10 deny / +3 allow cases)

Verification:
- `check-team.py` from a scratch copy: ok, exit 0.
- Probes: scratchpad `probe6.py`. Against the round-1 guard the same file shows the gaps; against the new guard they are closed.

### Round-1 findings
- **Line continuation: fixed.** `g\<nl>it …`, `gi\<nl>t …` and `bash -c 'g\<nl>it …'` are denied. `git log -3 \<nl> --oneline` is allowed.
- **Globbed / braced program word: fixed.**
  - Denied as the program word, directly or after `env`, `sudo -u` or `timeout`: `gi?`, `g[i]t`, `g*t`, `g[!x]t`, `g[^x]t`, `gi[[:alpha:]]`, `g{i,x}t`, `g{i,}t`, `{g,x}it`, nested `g{{i,j},x}t`, and the range `g{h..j}t`.
  - Denied as an argument: `strace -f /usr/bin/gi?` and `{git,x}`.
  - `g{h..j..1}t` (a stepped range) passes the guard but expands to `ght git gjt`. The program is then `ght`, or with `g{i..j..1}t` git gets the stray verb `gjt`, so nothing can be reached.
- **No false denials found:**
  - `monitor-scan.py --files /tmp/x/*.jsonl`, `ls /tmp/x/*.md`, `cat /tmp/{a,b}.md`, `ls …/{agents,skills}`, `wc -l run-?.log`, `rg … *.jsonl`
  - `git log -- 'assets/team/*'`, `git diff --stat -- '*.md'`
  - `find -name '*'`, `find … -exec cat {} +`, `echo {1..3}`, `python3 /tmp/x/scan[0-9].py`

### New finding
**[low] leader-guard.py `_subcommands` / `_expanded_git` — CWE-184: a program word picked at run time by find or xargs is not read**
- Exploit (all **allowed**; the routes were already open in round 1):
  - `find /usr/bin -iname GIT -exec {} -C <repo> merge x \;`
  - `find /usr/bin -regex '.*/g.t' -exec {} …`
  - `ls /usr/bin/g[^x]t | xargs -I{} {} -C <repo> merge x`
  - `printf /usr/bin/GIT | tr A-Z a-z | xargs -I{} {} …`
- Also allowed as an argument: `strace -f /usr/bin/g[^x]t …` and `…/gi[[:alpha:]]`. Python's fnmatch reads `[^x]` and `[[:alpha:]]` differently from bash.
- Fix:
  - In the parts `_subcommands` returns, treat as unread, and so deny, a program word that is `{}`, contains `{}`, or equals the xargs `-I` / `-i` / `--replace` string.
  - In `_expanded_git`, map a leading `^` inside `[…]` to `!`, and treat any bracket holding `[:` as matching.
  - Add §14 cases.
- Severity: low, not blocking. Like the round-1 lows, it needs deliberate obfuscation and adds nothing to the accepted P3 route (write a script to /tmp, then run it). Two small fixes; worth doing in this commit or in the P3 follow-up.

### Rule check T1c (quick pass)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | notes: red-qp.txt shows 9 problems on the round-1 guard; my run on the new guard is green |
| BASE-9 | pass | the two round-1 gaps are closed; the find/xargs `{}` program filed low |
| BASE-50 | pass | reviewer: worktree untouched; probes only in scratchpad. The developer's leftover qa-artifacts/T1c-team/leader-guard.py.qp is outside the tree and harmless |
| SEC-T18 | pass | D105 allowlist holds; residual gaps are low / P3 |

APPROVED
