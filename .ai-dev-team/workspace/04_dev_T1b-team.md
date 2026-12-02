# T1b — remove plugin-only logic from the imported team tree

Worktree: .claude/worktrees/team-t1b (branch team-t1b, base b82e838). Side fe. Edits only under assets/team/.
Tools available: Bash, Read, Write, Edit, Skill, Agent, Artifact, ToolSearch, SubagentHandback (+ Claude Docs MCP, unused).

## Progress
- read: board row, plan §1, threat model SEC-T13/17/18, D100/D103, T1a notes + review, plugin-src.sh, monitor-integrate.sh, monitor skill/agent/checks, dev-team SKILL Phase 0, team-paths.md, profiling SKILL, check-team.py, leader-guard.py, hooks.json.
- code: plugin-src.sh removed; monitor-integrate.sh rewritten (team-rules branches); monitor skill/agent/checks, dev-team SKILL, team-paths.md, profiling SKILL, guard texts, plugin.json description updated; CHANGES.md created; check-team.py ported (+§12).
- tests: check-team.py on tree (ok) and on 5 seeded bad copies (all exit 1); mi-test.sh scratch test of monitor-integrate.sh (all ok); claude plugin validate (passed); guard via run-heavy (background).

## Files changed (worktree-relative), removed / changed per file
- `assets/team/vr-team/skills/project-profiling/references/plugin-src.sh` — **deleted** (resolve / set / sync / version / update / permissions / auto-update; marketplace, plugin cache, clone, `claude plugin marketplace update` + `plugin update`, `/reload-plugins`, `known_marketplaces.json` autoUpdate). References checked before deleting (BASE-20): monitor SKILL, dev-team SKILL, profiling SKILL template, monitor-integrate.sh — all rewritten; no other caller (`grep -rn plugin-src assets/team` → only the checker's detector).
- `assets/team/vr-team/skills/project-profiling/references/monitor-integrate.sh` — rewritten. Subcommands now: `source <repo>` (repo root when it holds `assets/team/vr-team` named vr-team + `assets/team/check-team.py`, else `none`), `start <repo> <slug>` (worktree under `~/.local/state/ai-dev-team/monitor/wt-*` on new branch `team-rules/<YYYYMMDD>-<slug>` from master/main; slug sanitised to `[a-z0-9-]`, ≤40), `land <wt> <msg>` (refuses worktrees outside the state folder or not on `team-rules/*` (exit 2), refuses changes outside `assets/team/` (exit 4), commits, replays only the team-rules branch on the main branch tip, runs `check-team.py` + `claude plugin validate assets/team/vr-team` under the flock, removes the worktree, keeps the branch unmerged), `drop`, `pending <repo>` (unmerged `team-rules/*` branches with commits), `permissions <repo>` (moved here from plugin-src.sh; no plugin-source dir any more). Removed: `push` (version bump + git push), fast-forward merge into the checkout's branch, `plugin-src.sh sync`, `claude --plugin-dir . plugin details ai-dev-team`, `scripts/check-plugin.py`.
- `assets/team/vr-team/skills/monitor/SKILL.md` — `on [<path>|none]` → `on`; new `## Rules source` (rules_src from `monitor-integrate.sh source`; vr-ide repo → team-rules branches, else proposals; nothing searched/cloned/fetched); removed plugin-src resolve/set/permissions steps, `monitor_push`, the "push and load" stop point (`monitor-integrate.sh push`, `plugin-src.sh update`, `/reload-plugins`, TEAM_BIN re-resolve); stop point now only shows `pending` to the user; status uses `pending`.
- `assets/team/vr-team/skills/monitor/references/monitor-checks.md` — §1 judges against the session's own copy (`$TEAM_BIN/../../`), no plugin source; finding class `plugin` → `rules`; §3 reads `assets/team/CHANGES.md` (instead of the plugin source's `CLAUDE.md`), works via `start <rules_src> <slug>`, edits only `assets/team/`, adds a change-log row, never touches `plugin.json` (no version bump); exits 3/4/5; proposals target `assets/team/vr-team/`; check 5 rewritten: team-rules branches only, nobody merges/pushes/rebases/resets main or writes the running copy; check 8 wording.
- `assets/team/vr-team/agents/monitor.md` — description and text: rules instead of plugin, `rules_src`, `landed <branch> <commit>`, "never merge, push, rebase or reset its main branch (MON-5)".
- `assets/team/vr-team/skills/dev-team/SKILL.md` — team table monitor row; "Installed as the ai-dev-team plugin" → "Loaded as the vr-team plugin (--plugin-dir, read-only copy)"; removed **Plugin current before leaving** paragraph (marketplace copy) and "plugin update" from the away hand-off list; **New plugin checks** → **New team content checks** (another content hash); Phase 0 `plugin` step: replaced plugin-src.sh version/update/auto-update + /reload-plugins + `plugin-update` file text with "report the vr-team copy from its path only — version from `$d/.claude-plugin/plugin.json`, hash = folder holding `$d` (`<state>/team/<hash>/vr-team`), or `checkout <path>`; no network, no update, no clone"; checklist sample `plugin ✓ (vr-team 1.0.n · <hash>)`; step 4 "Plugin updated during a run (/reload-plugins …)" → "Team content changed during a run (session restarted from a newer vr-ide build)", dropped the per-config update sentence; step 6 TEAM_BIN from the loaded skill's base dir instead of "the installed plugin".
- `assets/team/vr-team/skills/dev-team/references/team-paths.md` — TEAM_BIN = `<dev-team skill base directory>/../project-profiling/references` kept; plugin-cache fallback removed and replaced by "no other source: reload /vr-team:dev-team; never search the disk; never `$CLAUDE_PLUGIN_ROOT` (hooks only, not the leader's shell)"; "installed plugin" wording → loaded vr-team copy; settings sentence names the monitor `permissions` exception.
- `assets/team/vr-team/skills/project-profiling/SKILL.md` — TEAM_BIN text without the plugin-cache fallback; `local.md` template: removed `monitor_push:` and `plugin_src:` lines.
- `assets/team/vr-team/hooks/leader-guard.py` — text only (5 lines): docstring line 1, REASON "Installed plugin:" → "Loaded vr-team copy:", MON-1 reason "rule changes … team-rules worktree", Stop monitor-scan reason `plugin_src` → `rules_src`, one docstring. Behaviour unchanged (no code line changed; diff in qa-artifacts vs `leader-guard.orig.py`). Denials all start `vr-team guard` (T1a; `grep -c '"vr-team guard' ` unchanged). PLUGIN_ROOT/TEAM_BIN come from `__file__`, no cache path.
- `assets/team/vr-team/hooks/hooks.json` — unchanged: it holds only `${CLAUDE_PLUGIN_ROOT}/hooks/leader-guard.py`, the variable Claude Code sets for hooks of the plugin being loaded (the `--plugin-dir` copy), not the old plugin root/cache; no plugin-src.
- `assets/team/vr-team/.claude-plugin/plugin.json` — description: "monitor that proposes rule improvements" (was "improves the plugin"). Version 1.0.46 kept.
- `assets/team/CHANGES.md` — **new**: how changes reach the team (merge + rebuild + new session), working rules taken from the source repo's CLAUDE.md (English, numbered checks, `vr-team:` names, no project names, no installers, run the two checks), empty change-log table. Decision on point 3: **replaced** (not dropped) the monitor's read of the plugin source's CLAUDE.md with `assets/team/CHANGES.md`.
- `assets/team/check-team.py` — ROOT = `assets/team/vr-team` (or argv[1] for seeded copies); problem paths relative to `assets/team`; no README.md / CLAUDE.md / version-row assumptions; §3 `vr-team:` names + stale `ai-dev-team:<name>` prefix in every tree file; §6 plugin name `vr-team`, CHANGES.md table header, frontmatter `name` + `description`; §7–11 kept and runnable, renamed to `vr-team:` transcripts, plus SEC-T13 cases (typed `/ai-dev-team:dev-team` and Skill `ai-dev-team:dev-team` do not activate the guard; an `ai-dev-team:developer` spawn does not make a monitor scan due); new §12 installed-plugin logic detector (`plugins/cache`, `plugin-src`, `marketplace`, `reload-plugins`, `known_marketplaces`, `installed_plugins.json`, `claude [--plugin-dir X] plugin update|details|install|uninstall|enable|disable`).

## Commands run (trimmed real output)
```
$ python3 assets/team/check-team.py
ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)
exit=0
# red: seeded copies under qa-artifacts/T1b-team/seed (removed after the run)
== prefix       vr-team/skills/qc-x.md: stale prefix ai-dev-team:developer (use vr-team:developer)          exit=1
== cache        vr-team/skills/dev-team/references/team-paths.md: line 67: installed-plugin logic `plugins/cache`  exit=1
== frontmatter  vr-team/agents/qc.md: frontmatter description is missing                                    exit=1
== guard        (guard LOAD_SKILLS also accepting ai-dev-team:dev-team) leader detection should be False for case 7 (+ stale prefix)  exit=1
== changes      CHANGES.md: missing, or without the change log table header                                 exit=1

$ grep -rnE 'plugin-src|plugins/cache|reload-plugins|marketplace' assets/team
assets/team/check-team.py:21-22  (docstring of §12)
assets/team/check-team.py:351    (the §12 detector regex)
-> only the checker that forbids them; nothing in vr-team/ or CHANGES.md.

$ claude plugin validate assets/team/vr-team
... skills vr-team:* (11), agents vr-team:* (4), hooks PreToolUse/UserPromptSubmit/Stop
⚠ ICON_MISSING (plugin-directory warning only, does not change the result)
✔ Validation passed

$ bash qa-artifacts/T1b-team/mi-test.sh <monitor-integrate.sh> assets/team    (scratch repos + XDG_STATE_HOME under qa-artifacts; log mi-test.log)
ok source of the vr-ide checkout · ok source of another project (none) · ok start in another project refused (2)
ok start (0) · ok branch name (team-rules/20261129-add-rule-x-y) · ok land with a file outside assets/team refused (4)
landed on team-rules/20261129-add-rule-x-y (not merged; the user reviews and merges): 45a4789 Add a test row
ok land (0) · ok master unchanged after land · ok repo HEAD still master · ok worktree removed · ok pending (0)
ok land with failing checks refused, worktree kept (3 yes) · ok drop (0) · ok land on a folder that is no monitor worktree (2)
ok land on the repo itself (2) · ok land on a non team-rules branch (2) · ok master unchanged at the end
exit=0
```

## Deviations / open items for the leader
- SEC-T18's proof line also names "a guard test in check.py — a monitor `git merge`/`git push` to the main branch … is denied". The brief says to keep the guard's behaviour identical, so I added no new guard denial. SEC-T18 is enforced in `monitor-integrate.sh` (no merge/push/reset/rebase of main in any subcommand; land refuses non-`team-rules/*` worktrees; proven by mi-test.sh) and stated in MON-5 and the monitor agent. Adding a guard rule for monitor-agent `git merge|push|reset|rebase` on the main branch is a separate guard behaviour change; it should be its own task if wanted (with a §7–11-style case in check-team.py).
- Finding class renamed `plugin` → `rules` (monitor skill, checks, agent). The guard does not read the class.
- `${CLAUDE_PLUGIN_ROOT}` in hooks.json kept (needed by Claude Code to find the hook in the `--plugin-dir` copy).
- dev-team SKILL Phase 0 step 2 still rewrites old profile commands holding a versioned `…/ai-dev-team/<version>/…` path to `$TEAM_BIN/…` — kept on purpose (migrates profiles written by the old plugin); it matches none of the forbidden patterns.

## Out-of-scope noticed
- none.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| landing script | existing `monitor-integrate.sh` | extended/rewritten in place (lock, worktree, drop kept) |
| settings for unattended monitor | `plugin-src.sh permissions` | moved into `monitor-integrate.sh permissions` |
| change-log rules | source repo CLAUDE.md (read only) | relevant rules copied into `assets/team/CHANGES.md` |
| checker | `check-team.py` (T1a copy) | ported, sections 7–11 kept |

## Guard
`(cd <worktree> && $TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings')` (background task, finished):
```
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/team-t1b/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 03s
exit=0
```
Log: .ai-dev-team/workspace/qa-artifacts/T1b-team/guard.log. No Rust changed (`git status --short` shows only assets/team/**; nothing staged).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only assets/team/** (11 paths + CHANGES.md) |
| BASE-2 | pass | plan §1 / D103: TEAM_BIN derivation kept (team-paths.md:40), monitor lands on team-rules/* only (monitor-integrate.sh), state names unchanged |
| BASE-3 | pass | checker red on 5 seeded copies before accepting (prefix, cache, frontmatter, guard, changes → exit 1), green on tree; mi-test.sh cases |
| BASE-4 | pass | trimmed output above (checker, validate, mi-test, guard) |
| BASE-5 | pass | guard through run-heavy.sh; checker/validate/mi-test are light single-file runs |
| BASE-6 | pass | all edits English; comments explain why (monitor-integrate.sh header, rebase comment) |
| BASE-7 | pass | no commit, nothing staged (`git diff --cached --stat` empty) |
| BASE-10 | pass | only checker on tree + seeds, plugin validate, mi-test and the profile guard |
| BASE-11 | pass | no stash/checkout/restore/reset on the shared tree (scratch repo git ops only inside qa-artifacts/T1b-team/mi) |
| BASE-14 | pass | guard run as background task, turn ended, resumed on notification |
| BASE-15 | pass | no processes stopped; the only background task (guard) finished on its own |
| BASE-16 | pass | `## Reuse` table |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created before the first change; progress lines |
| BASE-20 | pass | plugin-src.sh callers grepped and rewritten before deletion; `plugin_src`/`monitor_push` grep → none left |
| BASE-24 | pass | no index/history command in the repo (an attempt to `git rm --cached` was denied by the guard before running; file removed with `rm` instead) |
| BASE-25 | pass | profile guard exactly as written, exit 0 |
| BASE-38 | pass | no formatter run (no Rust changed; `cargo fmt --check` only) |
| BASE-49 | pass | usage of `claude plugin validate` and the old scripts read from their files/output, not probed |
| BASE-51 | pass | originals copied to qa-artifacts (dev-team-SKILL.orig.md, leader-guard.orig.py, check-team.orig.py); mutations done only on throwaway seed copies, never on the tree |
| BASE-54 | pass | scratch (seeds, scratch repos, XDG_STATE_HOME, logs) only in .ai-dev-team/workspace/qa-artifacts/T1b-team/; cargo output in the worktree's own target/ |
| COST-1 | pass | guard via run-heavy |
| COST-3 | pass | no sleep/poll loops |
| COST-5 | pass | nothing started that needs cleanup |
| COST-8 | pass | Write/Edit/perl -pi edits, no `python3 -` heredocs typed into files |
| COST-9 | pass | nothing left running: the one background task finished (exit 0) |
| COST-10 | pass | related set = check-team.py (the only test reading the tree; T2's Rust test does not exist yet) + mi-test for the changed script |
| COST-13 | pass | scratch under $TEAM_WS/qa-artifacts/T1b-team; nothing written to $TEAM_TOOLS |
| COST-16 | pass | guard output to guard.log, tail quoted |
| AC-T5 | pass | TEAM_BIN stays `<dev-team base>/../project-profiling/references` (team-paths.md:40, profiling SKILL.md:23), which resolves inside the written copy; no cache fallback (checker §12) |
| AC-T6 | pass | checker fails on stale `ai-dev-team:` prefix, missing frontmatter field and `plugins/cache` reference (seed runs above) |
| SEC-T13 | pass | guard behaviour unchanged apart from the two addendum fixes below (before them the diff was 5 text lines vs leader-guard.orig.py); addendum tests §9 (harness prompts) and §13 (sed fan-out) red on the old guard, green on the new; denials say `vr-team guard`; hooks.json only `${CLAUDE_PLUGIN_ROOT}`; checker §9 cases: old `ai-dev-team:dev-team` load does not activate; §10 old-prefix spawn not counted; §7–11 pass |
| SEC-T18 | pass | monitor-integrate.sh has no merge/push/reset of main; land refuses non team-rules worktrees and files outside assets/team; mi-test.sh "master unchanged" ×2; MON-5 + agent text. Fix round 1: guard test check-team.py §14 (monitor merge/push/rebase/cherry-pick/pull/reset --hard/update-ref/branch -f/ref-writing fetch denied outside `<state>/wt-*`, including through the real hook), red on the pre-fix1 guard |

n-a: BASE-8 (no dependency) · BASE-9 (no service entry point; script inputs validated: slug sanitised, worktree path confined to the state folder) · BASE-12 (nothing written outside this repo except scratch in $TEAM_WS) · BASE-13 (no untracked files deleted besides my own scratch) · BASE-17 (nothing installed) · BASE-21 (no secrets in output) · BASE-22 (names follow D103: team-rules/*, rules_src) · BASE-23 (single entry path per subcommand) · BASE-26, BASE-28, BASE-29, BASE-30, BASE-31, BASE-33, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-47, BASE-53 (no rewrite, third-party code, browser, app data, container, other system, schema, outward write, credentials, test settings, access rule, fake data, computed value or stored value in this task) · BASE-27 (no shared data) · BASE-32 (decisions D100/D103 kept, see BASE-2) · BASE-34 (no blocked step) · BASE-35 (no USER rule applies to these files) · BASE-45 (AC-T5/T6 are in 01_spec-team.md) · BASE-46 (evidence taken on the final tree) · BASE-48 (no machine state reported) · BASE-50 (developer, not verifier) · BASE-52 (no request closed) · COST-2 (developer runs only its own tests) · COST-4, COST-11, COST-18 (no full suite/e2e) · COST-6 (no audit) · COST-7 (no API/DOM reads) · COST-12, COST-22 (leader rules) · COST-14 (no CI) · COST-15, COST-17 (no goldens) · COST-19, COST-20, COST-21 (qc rules) · COST-23 (no long run)

Counts: pass 33, n-a 44 (+ AC/SEC rows all pass). The addendum changes no counts.

## Addendum (leader, mid-task): two guard bugs from the monitor scan (SEC-T13)
- progress: backed up the guard to qa-artifacts/T1b-team/leader-guard.pre-addendum.py, fixed both bugs and added tests. The new tests fail on the old guard and pass on the new one.
1. **Hotfix from harness prompts**: `prompt_check` ran HOTFIX_ON / HOTFIX_OFF / the dev-team prompt check over every UserPromptSubmit text. Agent hand-backs and task notifications that mention "hotfix" therefore turned hotfix mode on (or off). Fix: `HARNESS_PROMPT` (leader-guard.py, just above `prompt_check`). A prompt that starts with `Another Claude session sent a message`, or contains `<agent-message`, `<task-notification>`, `[SYSTEM NOTIFICATION` or `[Subagent hand-back]`, returns None before the marker is touched. Tests (check-team.py §9): 5 harness prompts never start a hotfix; 6 never end one, including a notification that carries `/vr-team:dev-team`. User prompts still work: `hotfix: …`, `hotfix off`, `Another Claude session? no - hotfix …` (not the harness prefix), `end the hotfix`. The marker is removed after the test.
2. **COST-8 in-place sed fan-out over scratch**: `sed_fanout_denied` denied multi-file, glob, find, xargs and loop in-place sed runs even on the scratchpad and qa-artifacts. Fix: `SED_SCRATCH`, `_sed_scratch`, `_line_tokens`, `_fanout_scratch_only`.
   - The token branch allows a fan-out when every file is under `/tmp/` (the scratchpad), `$TMPDIR/` or a `qa-artifacts/` folder, with no command substitution.
   - The find/xargs/loop branch allows a line only when it names at least one path word and every path word is scratch. `find .`, relative project paths and an address such as `/x/d` keep it denied.
   - The deny text (`WRITE_REASON`) now says "several project files" and that scratch files stay allowed.
   - Multi-file `perl -pi` over project files is **kept allowed**. The rule text recommends `perl -pi -e` for one substitution across many files, and that use meets the rule's intent (no re-typing of file contents through ad-hoc scripts). A test pins that it is not matched.
   - Tests (check-team.py §13), 8 deny cases: two project files, glob, `find src -exec`, `find . -exec`, xargs, loop, a mix of /tmp and a project file, `$(git ls-files)`.
   - 7 allow cases: one file, scratchpad files, /tmp glob, qa-artifacts files, `find <qa-artifacts> -exec`, loop over /tmp files, `perl -pi` over project files. Plus a check of the deny text.
```
# new tests against the pre-addendum guard (seed copy, removed afterwards): 16 problem(s), exit=1
a harness prompt must not start a hotfix: ... (x5) / must not end a hotfix: ... (x5)
fan-out guard should allow: scratchpad, /tmp glob, qa-artifacts, find in qa-artifacts, loop over /tmp (x5)
the COST-8 denial should say that only project files are covered and scratch stays allowed
# against the fixed guard
$ python3 assets/team/check-team.py   ->  ok: 40 files, 21 rule packs (... MON:9)  exit=0
$ claude plugin validate assets/team/vr-team  ->  Validation passed
```
- The guard of this session (the installed old plugin) still has both bugs: it denied my own notes append because the text quoted in-place sed patterns, so these notes were written with the Edit tool. Per the leader, the installed plugin stays as it is (D101).
- Rust guard: no Rust changed after the guard run above, so its exit 0 still holds.

## Fix round 1 (review_T1b-team.md, base d048c4f)
- progress: backed up the guard to qa-artifacts/T1b-team/leader-guard.pre-fix1.py, made fixes 1–6, extended check-team.py and mi-test.sh, proved the new tests red on the old code and green on the new code, then ran the guard.

Reply per finding:
1. [major, SEC-T18] **fixed.** leader-guard.py has `monitor_git_denied` + `MONITOR_GIT_REASON`, wired in `main()` for agent Bash calls right after the shared-tree check. It applies only to an `agent_type` ending in `monitor`:
   - Always denied: `git push`, `update-ref`, `branch -f/-d/-D/-m/-M/-c/-C` (and their long forms), and a `fetch` whose refspec writes a local ref (`a:b`).
   - Denied unless the git call acts inside `<XDG_STATE_HOME or ~/.local/state>/ai-dev-team/monitor/wt-*`: `merge`, `rebase`, `cherry-pick`, `pull`, `am`, `revert`, `reset --hard/--merge/--keep`. The directory is the session cwd, then any `cd` before the call, then `-C`; it is resolved with links followed, so a `wt-*` symlink into the repo does not count.
   - Treated as unknown and denied: `$VAR` dirs, `--git-dir` and `--work-tree`.
   - The text in `bash -c '…'` is checked too; words only searched or stored (grep patterns, notes) are not.
   - `AGENT_GIT` already denies `reset`/`update-ref` for every agent, so those stay denied in the worktree as well. `land` is unaffected because the script makes those calls itself.
   - Tests in check-team.py §14: 17 deny cases, 8 allow cases, a developer agent not affected, and 2 runs through the real hook (stdin JSON, `python3 -I -S`): a monitor merge in the repo is denied with MON-5; a rebase in the worktree is allowed.
2. [minor, COST-8] **fixed.** Changes in leader-guard.py:
   - `_sed_scratch(path, line)` applies `normpath` and `realpath` and accepts only paths under `/tmp`, `tempfile.gettempdir()` or the TMPDIR from the environment, or under a `.ai-dev-team/workspace/qa-artifacts` folder. `src/qa-artifacts` no longer counts.
   - `$TMPDIR` counts only from the environment, and never when the line assigns it (`TMPDIR=`, `export TMPDIR=`, `env TMPDIR=`). Any other variable or substitution makes a path non-scratch.
   - `_fanout_scratch_only` was rewritten. For find: every root must be scratch (find with no root is denied) and every sed file word other than `{}` must be scratch. For a loop: every list word must be scratch and every sed file word other than the loop variable must be scratch. xargs never counts as scratch, because its input cannot be checked.
   - Also fixed: the token branch skipped a sed prefixed by `VAR=x` or `env` entirely, so `TMPDIR=… sed -i a b` was never seen as sed.
   - Tests in check-team.py §13: the reviewer's six cases, plus `qa-artifacts/../../../src` mixed with /tmp, `export TMPDIR`, find without a root, a stray file word in `-exec`, a stray file in the loop body, `find … | xargs`, `$HOME/…`, a `/tmp` link into `/usr` (denied), and `$TMPDIR/…` from the environment (allowed).
3. [minor] **fixed.** In monitor-integrate.sh, `land` still refuses staged files outside `assets/team/` before committing, so removing the stray file and running `land` again still works. After the rebase it also checks `git log --format= --name-only $base..HEAD`: any commit on the branch that touches a file outside `assets/team/`, however it was made, gives exit 4 (header: `drop` and start again). An empty branch gives exit 2 (nothing to land).
4. [minor] **fixed.** After the checks pass, `land` writes `refs/team-rules-landed/<slug>` = the landed tip. `pending` lists a branch only while its tip equals that mark, so a branch whose land failed, or one changed after its land, is not offered. `drop` deletes the mark. The header and monitor-checks.md §3 were updated.
5. [minor] **fixed.** monitor/SKILL.md says `rules_src` is not stored: re-run `monitor-integrate.sh source <repo root>` whenever it is not in context (after a summary, for `status`, before a scan or apply brief). The status and scan-brief lines name the command.
6. **done.** New `assets/team/.gitignore` with `__pycache__/` and `*.pyc`, placed outside `vr-team/` so it is not part of the embedded content or its hash. Proof: a scratch `vr-team/hooks/__pycache__/x.pyc` shows as `!! assets/team/vr-team/hooks/__pycache__/` (ignored) in `git status --ignored`; removed afterwards. Note for T3: build.rs walks the disk, so it should still skip or refuse `__pycache__` on its own. The gitignore only keeps it out of commits.
- P3 item (review minor 4, left as is per the leader): `land` runs the worktree's own check-team.py, and the `Bash(*/monitor-integrate.sh *)` allow rule also matches the worktree's editable copy, so code the monitor wrote runs without a prompt. This was already true in the old plugin. P3: narrow the allow rule to the session's `$TEAM_BIN` path and run checks from the read-only copy.

Files changed in this round: assets/team/vr-team/hooks/leader-guard.py, assets/team/check-team.py, assets/team/vr-team/skills/project-profiling/references/monitor-integrate.sh, assets/team/vr-team/skills/monitor/SKILL.md, assets/team/vr-team/skills/monitor/references/monitor-checks.md, assets/team/.gitignore (new). Test harness (scratch): .ai-dev-team/workspace/qa-artifacts/T1b-team/mi-test.sh.

```
# new check-team.py against the pre-fix1 guard (seed copy, removed afterwards): 14 problem(s), exit=1
sed fan-out guard should deny: /tmp/../r/src… · src/qa-artifacts/../… · qa-artifacts/../../../src mix · TMPDIR=… · export TMPDIR · find /tmp/x src
  · -exec … src/c.rs · loop /tmp/a src/*.rs · loop body src/c.rs · git ls-files | xargs · find | xargs · /tmp link into /usr   (12)
no monitor_git_denied: a monitor's merge / push / rebase is not guarded (SEC-T18)
hook run for a monitor 'git -C …/repo merge team-rules/x': denied=False, want True
(log: qa-artifacts/T1b-team/red-fix1-guard.log)

# new mi-test.sh against monitor-integrate.sh at d048c4f
FAIL a branch whose land failed is not pending: want 1 got 2
FAIL land refuses a branch with an earlier commit outside assets/team: want 4 got 0
FAIL that branch is not pending: want 1 got 2
FAIL a landed branch changed after its land is not pending: want 0 got 2

# fixed code
$ python3 assets/team/check-team.py
ok: 40 files, 21 rule packs (BASE:54, COST:23, … MON:9)      exit=0
$ bash qa-artifacts/T1b-team/mi-test.sh <monitor-integrate.sh> assets/team   -> 23 ok, 0 FAIL, exit=0 (log mi-test-fix1.log)
$ claude plugin validate assets/team/vr-team   -> ✔ Validation passed
$ grep -rnE 'plugin-src|plugins/cache|reload-plugins|marketplace' assets/team   -> only check-team.py:21,22,383 (the §12 detector)
$ (cd worktree && $TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings')
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.18s
exit=0      (no Rust changed; log qa-artifacts/T1b-team/guard-fix1.log)
```
- The SEC-T18 row in `## Rule compliance` now also rests on the guard test: check-team.py §14 (17 deny cases, 8 allow cases, 2 runs through the real hook), red on the pre-fix1 guard. The old "Guard-level denial not added" deviation is resolved. COST-8 row: §13 bypass cases. BASE-3: the new tests failed on the old code before passing. Nothing left running; nothing staged.
