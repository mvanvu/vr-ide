# Review T1e-team (reviewer, security)

## Fix re-check (T1e)

Scope: `git -C .claude/worktrees/team-t1e show 8790a96`, covering leader-guard.py, monitor-integrate.sh, check-team.py and the monitor docs. Bypasses were tried against a scratch copy of the 8790a96 guard, using real hook payloads (`python3 -I -S leader-guard.py`, agent_type `vr-team:monitor` / `vr-team:developer` / leader). The harness and copy are in the reviewer's scratch dir; nothing was written to the project tree.

### Files read
- assets/team/vr-team/hooks/leader-guard.py: read (the changed regions: `_private_*`, `guard_line_denied`, `bash_write_targets`, `_git_state_path`, `monitor_denied`, `_hidden_git`, `main()`)
- assets/team/vr-team/skills/project-profiling/references/monitor-integrate.sh: read (whole diff)
- assets/team/check-team.py: skipped (test cases only; their payloads are cross-checked against my own)
- monitor.md, monitor SKILL.md, monitor-checks.md, CHANGES.md: read (wording only)

### Status of the Phase 5 findings
| # | Finding | Status |
|---|---------|--------|
| M1 | Monitor allowlist skipped when there is no root, `leader_guard: off`, or after a monitor `cd` | **partly fixed**: the monitor check now runs before the root return (a monitor `git merge x` with cwd=/tmp is denied). Writes to local.md are still open (F1) |
| M2 | D105 bypass through indirection (python file, `.git` writes, branch code in land) | **partly fixed**: land runs no branch code and no hooks (fixed). A literal `.git` write is denied. Open: symlinks or a relative path after `cd` into `.git` (F2), and running a script file (F3) |
| m1 | `.monitor-src` / `.monitor-base` trusted | **fixed**: the metadata now sits in the admin folder, and the re-checks bind src (admin under its common dir, worktree listed) and base (`== main_branch(src)`). A forged meta file buys nothing even if written |
| m2 | `*/monitor-integrate.sh` and all-projects Read rules | **fixed**: exact `$here` paths and the project slug; the old rules are removed |
| m3 | Marker and cache in shared /tmp | **fixed**: a 0700 directory owned by the user, `O_NOFOLLOW`, uid checked; no trusted dir means no hotfix |
| m4 | `leader_guard: off` writable by leader and agents | **partly fixed**: direct Edit/Write/redirect/cp/mv onto `local.md` is denied. Bypasses in F1. A committed local.md is still honoured (not in scope; acceptable for P1) |
| m5 | Guard inactive until a board exists | not in scope. **Acceptable for P1**: the part that mattered for security (the monitor) now works without a root for `vr-team:monitor`. Before the board, what remains is process rules (leader edits, BASE-11/14/15). Keep it as a P2 item |

### Findings

1. [major] leader-guard.py `monitor_denied` (and `guard_line_denied` for everyone): the local.md protection matches the target path's basename only. **SEC-T18 / SEC-T13.**
   Exploit (all **allowed** in the payload runs):
   - `ln -s <root>/.ai-dev-team/local.md /tmp/l.md` (only the ln destination is checked), then Write `/tmp/l.md` with `leader_guard: off`. Works for monitor, developer and leader.
   - `cp /tmp/d/local.md .ai-dev-team/` (a directory destination).
   - `python3 -c "import os;os.rename('/tmp/l','.ai-dev-team/local.md')"`.

   Impact for a monitor: guard_off then turns off every non-monitor rule. Monitor checks keep running for `vr-team:monitor`, so M1's core holds, but MON-1 project writes depend on `active`.
   Fix:
   - Resolve every target with `os.path.realpath(os.path.join(cwd, t))` before the name check, and check the realpath's basename too.
   - For `cp`/`mv`/`install`/`rsync` with a directory destination, also check `dest/<basename(source)>`.
   - For `ln`, check the link source as well as the destination.
   - When an interpreter runs code that names `local.md`, treat it as a write.

2. [major] leader-guard.py `_git_state_path` / `monitor_denied`: the `.git` write denial is textual and ignores both cwd and links. **SEC-T18.**
   Exploit (allowed, monitor):
   - `ln -s /home/rainy/DEV/vr-ide/.git/refs/heads /tmp/r`, then `printf <sha> > /tmp/r/master`, or Write `/tmp/r/master`. Either moves master.
   - `cd <repo>/.git/refs && printf <sha> > heads/master`: the target `heads/master` has no `.git` and no `refs/heads` run.
   - `cd <repo>/.git/refs/heads && cp /tmp/m master`.

   Fix:
   - Join every target with the hook `cwd` and with any `cd` earlier on the line, then `realpath` it (resolve the parent when the leaf does not exist) before `_git_state_path`.
   - For `ln`, deny a monitor link whose source is a git state path.
   - Deny a monitor `cd` into a `.git` path.

3. [major] leader-guard.py `_monitor_words_denied`: a monitor can still run a script file it wrote. **SEC-T18 / D105.**
   Exploit (allowed): Write `<root>/.ai-dev-team/workspace/m.py` containing `subprocess.run(["git","merge","x"])`, then Bash `python3 <root>/.ai-dev-team/workspace/m.py`. The same works with `bash x.sh` and `node x.js`. The allowlist never sees the git call.
   Fix: for monitor agents, deny an interpreter or shell (RUNNERS) whose first non-option argument is a file, except the copy's own `monitor-scan.py` / `monitor-integrate.sh` matched by realpath against `TEAM_BIN`. Alternatively, deny a monitor Write/Edit of `*.py|*.sh|*.js|*.mjs|*.rb|*.pl` outside the team-rules worktree.

Checked and holding:
- `_hidden_git`: `/srv/git/p` is allowed, while `G=git`, `'g'it`, a python list and `python -c` concatenation (`'gi'+'t'`) are denied.
- `git config --list k v` cannot write (git exits 129).
- A worktree `.git` file Write is denied.
- `_is_integrate` separators work.
- `core.hooksPath=/dev/null` applies to commit and rebase.
- The permissions slug matches Claude's projects naming.

## Rule check T1e
| Rule | Result | Evidence |
|------|--------|----------|
| SEC-T18 | fail | Monitor checks before the root return: pass. Land runs no branch code: pass. Meta re-checks: pass. `.git` writes through a symlink or after `cd`, and running a script file, still move master (F2, F3) |
| SEC-T13 | fail | Private marker dir: pass. Activation through the old plugin's monitor is left alone: pass. `leader_guard: off` reachable through a symlink, a directory-destination cp or a python rename (F1) |
| D105 (monitor allowlist) | fail | git as a program word is caught (C1 forms denied). Script-file indirection is allowed (F3) |
| MON-5 | fail | as SEC-T18 |

CHANGES_REQUESTED

## D107 re-check

Scope: `git -C .claude/worktrees/team-t1e diff 8790a96` (uncommitted): agents/monitor.md, leader-guard.py (`_monitor_state`, `_in_own_worktree`, `monitor_denied`, `guard_line_denied`), the monitor SKILL.md, monitor-checks.md, the dev-team SKILL.md roles row and watchdog step, CHANGES.md, check-team.py §14c. I tested a copy of the guard and of the plugin in my scratch dir, using real hook payloads against a built state folder that holds `wt-1`, a link `wt-2` to the project, a link `wt-3` to a folder elsewhere, links inside the worktree to local.md and to `refs/heads`, and a hard link.

### Files read
- assets/team/vr-team/agents/monitor.md: read
- assets/team/vr-team/hooks/leader-guard.py: read (whole round diff)
- assets/team/vr-team/skills/monitor/SKILL.md, references/monitor-checks.md, dev-team/SKILL.md (row 17, step 6): read
- assets/team/CHANGES.md: read
- assets/team/check-team.py: skipped (test cases; my payloads cover the same ground)

### 1. `tools` / `disallowedTools` take effect
I verified this without an account. I ran `claude -p --plugin-dir <copy> --agent vr-team:monitor --output-format stream-json --verbose` with a throwaway `CLAUDE_CONFIG_DIR` on claude 2.1.332. The `system/init` event lists the tools before the API call (that call then fails with "Not logged in"):
- As shipped: `['Read','Edit','Write','Skill','Grep','Glob']`, so no Bash.
- With `Bash` put back into `tools`, `disallowedTools: Bash` alone still gives the same list. Both fields work.
- Control, `vr-team:developer`: its list includes Bash.
- No vr-team skill has `allowed-tools`, so Skill cannot bring Bash back.

Limit: this proves the agent definition as the main-thread agent (`--agent`). The subagent spawn path (Agent tool) uses the same agent file, but I could not run it without an account.

### 2. F1, F2, F3 for a monitor
| Payload | Result |
|---|---|
| F1: Write through a link in the worktree to local.md; Write local.md directly | deny, deny |
| F2: Write through a link in the worktree to `refs/heads`; the worktree's `.git` file; `assets/.git/config` | deny ×3 |
| F3: Write a script into `$TEAM_WS`; a Bash call | deny (Write); Bash is no longer a tool. The guard's Bash rules stay as a backstop |
| Leader Write through a link to local.md adding `leader_guard` | deny (realpath first) |

### 3. Escaping the worktree-only rule
- Denied:
  - `wt-2` as a link to the project, and `wt-3` as a link elsewhere (a link at the wt level).
  - The state folder reached through a link path.
  - `..` in a Write path and in a NotebookEdit path.
  - `/tmp/wt-1/x` (a wt-* name outside the state folder).
  - `notwt/` in the state folder, the worktree root itself, and a relative path from the project cwd.
  - MultiEdit and NotebookEdit outside the worktree.
  - A Write outside the worktree from cwd=/tmp (no run root).
- Allowed, and fine: Write / Edit / new subfolder / NotebookEdit inside `wt-1`, `./`, `//`.
- **Hard links: acceptable.** A monitor cannot make one (no shell, and Write does not link). `git worktree add` does not create them. Only the leader or an agent with Bash could plant one, which is the same-user case D107 leaves out of scope.
- **Note (acceptable for P1):** "own" worktree means any `wt-*`. A monitor can also write into another session's or a stale worktree, or create a new `wt-x/` folder in the state dir. land/drop refuse a folder git does not list, and only one apply agent runs per session, so the impact is mix-ups, not git state. P2: let the brief name the worktree and have the guard compare against it (for example a `wt-*` name recorded in the private guard dir by the leader's `start`).

### 4. The leader procedure is complete and coherent
- Scan: the leader runs `monitor-scan.py … > $TEAM_WS/monitor-scan.md` and passes that file.
- Apply: the leader runs `start`, then passes the worktree and transcript paths; with `rules_src` `none` it gets proposal text and saves it.
- Landing covers each exit: 0 tells the user, noting check-team / cargo were not run; 3 sends a new apply agent to the same worktree; 4 or all-dropped means `drop`; 5 goes to the user.
- `off` drops the leftover worktree. The watchdog step and the roles row match.
- No skill or agent file still tells the monitor to run a script, `--peek` or `git` (grep over vr-team/).

### 5. What the monitor needs
- Scan reads the scan file and the board (Read).
- Apply confirms a finding with Grep on the transcript. The `permissions` rule `Read(/<cfg>/projects/<slug>/**)` covers this, subagent transcripts included.
- Apply edits under `assets/team/` and the CHANGES.md row in its worktree (allowed). The commit message goes to the leader.
- Nothing is lost.
- Remark (not new): a background apply agent's Edit/Write in `~/.local/state/ai-dev-team/monitor/wt-*` may still meet a permission prompt outside acceptEdits mode, as before this round. If unattended apply should never stop there, `permissions` could add `Edit(/<state>/ai-dev-team/monitor/wt-*/**)`. This is optional.

### Rule check T1e (D107 round)
| Rule | Result | Evidence |
|------|--------|----------|
| SEC-T18 | pass | The monitor has no shell (init tool list). Writes are confined to `wt-*` by realpath, with no link at any level and no `..`. F2/F3 denied. land runs no branch code (round 0) |
| SEC-T13 | pass | Private marker dir (round 0). local.md is judged after realpath for everyone. The old plugin's monitor with no root is left alone. Bash-indirect local.md writes by the leader or a developer are out of scope by D107 |
| D105 / MON-5 | pass | All git work is the leader's, through monitor-integrate.sh. The monitor Bash rules stay as a backstop |
| MON-1 | pass | Project and `.ai-dev-team/` writes by a monitor are denied |

APPROVED
