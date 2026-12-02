# Review P4-6 (code + security) — CHANGES_REQUESTED

Scope: `git diff master...HEAD` in `.claude/worktrees/p4-6` (commit f9a2202). Docs checked directly against code.claude.com/docs/en/{hooks,permissions,permission-modes,settings,tools-reference}.md (fetched 2026-12-01; claude was not run).

Spike claims: confirmed. permissions.md: "A hook that exits with code 2 stops the tool call before permission rules are evaluated". hooks.md: `"ask"` "prompts the user to confirm". `onFailure` "Requires Claude Code v2.1.295 or later". Without it, a crash, a timeout or a hook that cannot start is a "non-blocking error", and "the action goes ahead". Invalid settings entries are skipped and the rest of the file stays in effect (settings.md). Parentheses in rule content are literal (permissions.md:472).

## Findings

1. [blocker / high] crates/vr-ide/src/ai/roots.rs:53 (MATCHER has no Bash), :57 (ACCEPT_EDITS), ai/mod.rs start_run splice, usage.rs allow extend. CWE-863: a removed root can still be written through Bash, and in every root Bash runs `rm`/`mv`/`cp`/`sed` with no prompt.
   Docs (permission-modes.md:269): "`acceptEdits` mode auto-approves common filesystem Bash commands: `mkdir`, `touch`, `rm`, `rmdir`, `mv`, `cp`, and `sed` … inside your working directory or `additionalDirectories`". Redirects and `tee` are checked against "your `Edit` allow … rules" (permissions.md:326,331).
   Scenario: root B is removed, but it is still `--add-dir` and still has `Edit(//B/**)`. Claude runs `rm -rf B/src`, `sed -i … B/x`, `mv B/a B/b`, `echo x > B/f` or `cp B/secret A/`. Every one runs with no prompt, and while away nobody sees it. That breaks AC-T14/D132. Even with no removal, this contradicts spec item 12 ("Bash … unchanged (still asked)"), D130 ("Bash prompts unchanged") and the README line "Shell commands still ask". Glob and Grep are absent by default on Linux (tools-reference.md:36-37), so searches go through read-only Bash (`grep -r`, `find`), which never prompts. Read revocation therefore covers only the Read tool.
   Fix (code decides, USER-13):
   (a) Add `Bash|PowerShell|Monitor` to the matcher. When the roots file has any revoked root, the hook denies a command whose text holds any form of a revoked root (absolute, lexical, resolved, or its path relative to `cwd`) or whose `cwd` is in one. It answers "ask" for every other Bash call until restart; under dontAsk that means refused.
   (b) After a revocation, restart each affected session on its conversation at its next idle point, using away.rs `plan_restarts`/`restarts`. `--add-dir` and the static allows then lose the root for good.
   (c) Drop `--permission-mode acceptEdits`. `Read(//root/**)`/`Edit(//root/**)` already make Read/Edit/Write in roots prompt-free in default mode, so AC-T13 still holds. Keeping it needs a recorded leader decision that `rm`/`mv`/`cp`/`sed` in roots become prompt-free (that is D130's open Bash question, answered by code without asking).
   Add hook tests: `Bash rm <B>/x` and `echo > <B>/f` after removal are not Silent.

2. [medium] roots.rs:145 `allow_rules`, roots.rs:409 `decide`. CWE-732: a session can rewrite its own roots file and vr-ide's state.
   Scenario: the user opens `~` as a root (open question 3). `Edit(//home/u/**)` + acceptEdits covers `~/.local/state/vr-ide/ai-usage/<stem>.roots`, the away state `<state>/ai-away` and `~/.config/vr-ide/settings.toml`. Claude protects the `--settings` file, but not these. A prompt-injected session writes `+/B` back into its roots file and revocation is undone; or it turns away mode off.
   Fix: the hook denies every write tool (and Bash text, per 1a) inside vr-ide's state and config folders. The state folder is the roots file's grandparent; write the config folder into the roots file header. `allow_rules` skips a root that contains the state folder or is `$HOME` (it keeps `--add-dir` only). Record the home-root answer.

3. [major] app_tests.rs:25 + team_native_tests.rs:253. SEC-O9 contract masked by the harness (question 7).
   SEC-O9: "Leader: `permissions.allow` gains only `mcp__vr-ide-team__*`". With the grant on (production default), a native leader's settings get the Read/Edit allows for every root and its argv gets acceptEdits. The test pinning `{"allow": [TEAM_ALLOW]}` passes only because `test_app` turns the grant off. Nothing records the conflict between spec item 12 ("every Claude session") and SEC-O9. The switch, restart and native-leader starts with the grant on have no test.
   Fix: the leader decides (grant the leader or not) and writes a D-entry. Run that test with the grant on and assert the exact allow list. Add one switch test and one restart test with the grant on.

4. [medium, the leader's extra question] roots.rs:367 `run_hook`, usage.rs hook entry. Fail-open on a claude that does not honor `onFailure`.
   The exit-2 path does not depend on `onFailure`: every failure the code detects already exits 2. Fail-open stays on claude < 2.1.295 when the hook:
   - panics (exit 101);
   - is killed;
   - cannot start (the exe was moved or removed during the session);
   - hangs past 10 s (`symlink_metadata` on a hung NFS/FUSE mount inside `resolve`; a stdin that is never closed).
   Fixes in vr-ide code:
   - (a) In `run_hook`, a `std::panic::set_hook` that exits 2.
   - (b) A watchdog thread that prints BROKEN and exits 2 at about 5 s, before claude's 10 s timeout.
   - (c) Grant only when the claude that will run is ≥ 2.1.295. limits.rs already knows the versions folder. An unknown version means no grant: today's prompts, plus the existing `grant_failed` notice.
   Restarts already pass only the current roots (`for_session` at each `start_run`). 1(b) makes that the end state after a revocation.
   Rating: low on this machine (2.1.332 per away.rs/limits.rs); medium for a user on an old claude. Before merge: (a) and (b), which are cheap. (c) before merge if a version read is at hand, else it can wait for QC's real-claude check, which should also confirm that `onFailure` is accepted in a `--settings` hook.

5. [minor] roots.rs:437. `.claude/**` asks on reads too.
   AC-T13 needs only that `.claude/settings.json` "still prompts". Writes already prompt: claude's protected-path check runs before allow rules (permission-modes.md:783). Asking on Read/Glob/Grep adds prompts for reads that were free before; under away mode (dontAsk) those reads are refused. It is also inconsistent: a Grep over the root reads `.claude/` content silently.
   Fix: ask only for Edit/Write/MultiEdit/NotebookEdit, or leave `.claude` to claude.

6. [minor] roots.rs:131 / :299. A root whose path holds `\n` still gets `--add-dir`, but `render` drops it from the roots file, so it is never revoked.
   Fix: `for_session` keeps only roots `render` can write.

7. [minor] roots.rs:99 `local_roots`. Grant scope is one window's workspace. The user's words in D130 are "tất cả các workspaces" and the spec says "all roots of all open workspaces". A session in window 1 still prompts for window 2's folders. The deviation is not in the notes.
   Fix: record a D-entry or add a confirm-on-return question.

8. [low, uncertain] TOCTOU check→use in `decide`/`resolve`: inherent, and claude's own symlink check is also done before use. Swapping a link needs `ln` (prompts) or an auto-approved `mv` of an existing link, which is covered by finding 1. No separate fix beyond 1.

## Answers to the brief
- Q2: `..` folding, link resolution, dangling links, 40 hops, `/proc/self/*` magic links (read_link targets), relative paths with `cwd`, Glob/Grep without a path (cwd; a missing cwd is denied), and parse failure → deny all hold in code and tests. The file tools cannot reach a removed root. Bash can (1). `.claude/**` is never allowed by a rule; writes there prompt (claude's own check).
- Q3: 0700 folder, 0600 file, `O_EXCL|O_NOFOLLOW` create, `write_at` tmp+rename, read with NOFOLLOW + regular-file check + 1 MiB cap. Another local user cannot tamper. The same uid can, which is out of scope, except the session itself (finding 2).
- Q4: rules with odd characters are skipped (metacharacters, control characters, `/`); parentheses are literal per the docs. Home root: finding 2. `.claude` ask: finding 5.
- Q5: `dontAsk` for sessions started away is right and matches D140. A session started at home keeps acceptEdits when away turns on, so its `rm`/`mv`/`sed` in roots run unattended (finding 1).
- Q6: remote: `for_session`/`local_roots`/`sync` return first, and `switch_workspace` closes sessions before `take_place`, so no local session keeps a stale roots file in a remote window. Workers are unchanged.
- Q7: yes, finding 3.
- Q8: not caused by this diff. away.rs gains only a read-only accessor, and the `test_app` flag gates `start_run` only. The file held count 3 (line 675 passed), yet the summary said 1. That is away::set's "write waits on a busy lock → this window's count alone" branch (away.rs:811-816): a timing flake that was already there. Open its own row.
- Q9: mA/mB/mC logs show 7/5/5 red, matching the table. The `|| true` / `&& false` grep on added lines is empty (exit 1).
- Q10: see the table.

## Rule check P4-6
| ID | Result | Evidence |
|---|---|---|
| USER-13 | fail | Finding 1: code can deny or ask Bash into a revoked root and restart the session; today revocation of shell writes is left to the model. Finding 4 (a)/(b) likewise. |
| USER-4 | pass | Only `<state>/ai-usage` files are written; no user or account claude settings are touched. |
| D125 | pass | Tests use tempdirs; the integration test sets HOME/VR_IDE_STATE_DIR. This reviewer did not read the stores either. |
| AC-T13 | pass (code side) | `a_new_claude_tab_gets_every_local_root`, `the_setting_off_grants_nothing`, `a_file_outside_every_root_is_left_to_claude`. |
| AC-T14 | fail | File tools are denied; Bash writes into B are not (finding 1). |
| D131 | pass | `remote_ai_sessions_get_no_workspace_grant` (red under M7). |
| D132 | fail | Finding 1. |
| D137 | pass | `[ai_roots]` in en/vi; both texts read and correct. |
| D140 | pass | Outside paths are Silent: `a_file_outside_every_root_is_left_to_claude`. |
| SEC-O9 | fail | Finding 3. |
| BASE-49 | pass | Docs only. |
| BASE-51 | pass | mA/mB/mC logs. |
| BASE-16 | pass | Reuses `write_at`, `open_private_dir`, sweep, `shell_quote`, the settings file. |
| Rule compliance section | n-o | Draft only in the notes (HAND-OVER); finalise it with the fixes. |

## Files read
crates/vr-ide/src/ai/roots.rs read; ai/usage.rs (diff) read; ai/mod.rs (diff) read; ai/away.rs (diff + set/module doc) read; cli.rs, main.rs read; app_tests.rs, place_audit_tests.rs read; i18n en/vi read; vr-config settings.rs, defaults, tests/config.rs read; README read; ai/roots_tests.rs read (harness + test list; bodies sampled); remote_ai_tests.rs diff skimmed; tests/hook_roots.rs read (asserts).

---

# Re-check P4-6 fix round 1 (edd2766 vs f9a2202) — CHANGES_REQUESTED

## Earlier findings
| # | State | Check |
|---|---|---|
| 1 blocker | fixed | No `--permission-mode` in the argv. MATCHER includes Bash, PowerShell and Monitor (roots.rs:58-68). `shell()` denies a command that runs in a revoked root or names one: absolute, relative to the cwd and to `cd /abs` targets, `..`, links, `~`, `$HOME`/`$PWD`, `x=`, `x:`, `-C/x`, and globs that can reach a revoked root (roots.rs:667-762). `sync` plans a restart on the session's conversation (away.rs `plan_roots_restart`), and `restarts()` runs whether away mode is on or off. Text matching is best-effort, as D141 records. It misses paths built at run time (`$VAR`, `$(…)`, encodings) and a relative `cd ..` followed by a relative path. Since acceptEdits is gone, those writing commands meet claude's own prompt (refused while away), and the restart removes `--add-dir` and the allow rules. Residual risk: low. Accepted. |
| 2 medium | fixed | `grantable` refuses `$HOME`, a root holding the state or config folder (so `/` too) and a root with a line break, comparing written and resolved forms. Edit tools and shell commands are denied inside own folders. The hook adds the state folder it lives in whatever the roots file says. New problem: R1-1. |
| 3 major | fixed | A native leader gets no grant (mod.rs `if grant.is_some() { None }`). `team_start_native_leader_gets_config_allow_and_env` runs with the grant on and asserts exactly `["mcp__vr-ide-team__*"]`, no `--add-dir`, no hook (N3 red). Switch and restart tests now run with the grant on. |
| 4 medium | fixed | `guard`: the panic hook exits 2, and a 5 s watchdog thread prints BROKEN and exits 2 (roots.rs:524-530). The version gate requires 2.1.295 or later, read from `versions/<x.y.z>`; an unknown version means no grant plus one notice. Hook spawns in tests are capped at 20 s (`bounded`). |
| 5 minor | fixed | `.claude` asks only for the edit tools (roots.rs:649). |
| 6 minor | fixed | A root with a line break is not grantable. |
| 7 minor | recorded | D143, confirm-on-return. |

Adopted QC tests (tests/hook_roots.rs: `the_real_hook_follows_a_running_session`, `the_roots_file_is_never_torn_while_rewritten`, `no_grant_gives_none_of_it`, plus the watchdog and derived-state tests) drive the real binary and the real file code. Every spawn is bounded. `[ai_roots]` en/vi texts: correct.

BASE-51: in R1, N1/N2/N3/N5/N6/N7/W were stacked in one build. Each has its own test, and each red is traced by its message; N4/N8/N9/N10 ran one at a time. A process deviation only; accepted. The `|| true` / `&& false` grep on `git diff f9a2202..HEAD` added lines is empty (exit 1). The two away-test failures are the known lock-timing flakes, and this diff does not touch the away state or lock code.

## New findings
R1-1. [major] crates/vr-ide/src/ai/roots.rs:146-154 (`own_folders` exempt list). The hook refuses the session's own auto-clear hand-off file.
- `VR_IDE_HANDOFF` is `<state>/ai/handoff/<id>` (auto_clear.rs:5-8, :118; mod.rs:1198-1210). That folder is under the state folder, which is own, and is not exempt.
- Scenario: the context is nearly full, so vr-ide types ASK_PROMPT ("write a one-line resume prompt to the file named by $VR_IDE_HANDOFF"). Claude writes it with the Write tool to that absolute path, or with `echo … > /home/u/.local/state/vr-ide/ai/handoff/<id>`. The hook answers Deny(OWN), "AI sessions may not change". No hand-off is written, auto-clear never clears, and the user gets ASK_WAIT's notice 15 minutes later. Before this round, the same Write only prompted.
- Only `> "$VR_IDE_HANDOFF"` still passes, because the variable is not expanded. Both settings are on by default (`ai_auto_clear = true`, `ai_edit_all_workspaces = true`).
- Fix: add `<state>/ai/<auto_clear::DIR>` to `exempt` in `own_folders`. Or, tighter: put the run's own hand-off file in its roots file as a `%` line. Add a test: Write and `echo >` to `<state>/ai/handoff/<id>` are Silent, while `<state>/ai-away` stays Deny(OWN).

R1-2. [minor] roots.rs:746 vs README "No session may write into vr-ide's state or config folder" and F5 "Reads stay free". Shell reads of own folders are also denied: `cat ~/.config/vr-ide/settings.toml` and `ls <state>/logs` get Deny(OWN), while the Read tool on the same path is Silent. Fix: say so in README and D143, or deny shell words in own folders only when the command can write. The simple, safe option is the doc change.

## Rule check P4-6 (round 1)
| ID | Result | Evidence |
|---|---|---|
| USER-13 | pass | The grant, the gate, the hook (file and shell tools), the restart and fail-closed (panic, watchdog, version) are all decided by code. |
| USER-4 | pass | Only `<state>/ai-usage` files are written. |
| D125 | pass | Tempdir fixtures; HOME/VR_IDE_STATE_DIR set in the integration test. |
| AC-T13 | pass (code side) | `a_new_claude_tab_gets_every_local_root` (N10 red). Real-claude check is QC's. |
| AC-T14 / D132 | pass (code side) | Shell and file denial (N1, N9), restart (N2). |
| D130 / D141 | pass | No acceptEdits; Bash only ever denied or left to claude. |
| D142 / SEC-O9 | pass | Leader test with the grant on (N3). |
| D143 | pass with R1-1 | `grantable` (N4), own-folder deny (N8). The hand-off file is wrongly inside the denied area. |
| HU-0 (auto-clear hand-off) | fail | R1-1. |
| D137 | pass | en/vi `[ai_roots]`; literal keys; i18n tests green. |
| BASE-51 | pass (process note) | Stacked R1, mapped by message. |
| BASE-49 | pass | Claude never run. |

## Files read (round 1)
roots.rs (whole), away.rs (diff), mod.rs (diff), usage.rs (diff), ai_tests.rs (diff), README (section), i18n en/vi `[ai_roots]`, tests/hook_roots.rs (structure + bounded + watchdog test), roots_tests.rs (own-folder and grantable tests), team_native_tests.rs / ai_switch_tests.rs (via the notes' test table and N3/N10 reds; skimmed). auto_clear.rs header and mod.rs:1195-1212 (the hand-off contract this diff touches).

---

# Re-check P4-6 fix round 2 (f9a8a15) — APPROVED

- R1-1: fixed. `start_run` now makes the run's hand-off name before the usage files and adds only that file to `Grant.exempt` (mod.rs:1153-1168). It is written as a `%` line in that session's roots file.
  - `new_path` only names a file (its folder is made once, with one sweep), so moving it earlier leaks nothing on an early return.
  - Another session's hand-off file and `<state>/ai-away` stay Deny(OWN).
  - A link planted at the hand-off path is still caught. The resolved form of a Write lands in an own folder, and an `ln -s` command names the own target.
  - `a_session_may_write_only_its_own_hand_off_file` covers the edit tools and `echo >` for the session's own file, another session's file and `ai-away`, across two sessions. Red proofs: H1 (no exemption) and H2 (the whole folder exempt), each run alone and restored with cmp.
- R1-2: settled by the leader's decision. The shell deny of vr-ide's own folders, reads included, is now stated in the README ("Shell commands that name vr-ide's state or config folder are refused, reads included … the `Read` tool may read those folders"). Code and docs now agree.
- The `|| true` / `&& false` grep on the commit's added lines is empty (exit 1).
- The two lib failures under load (`ai_team_tests::enter_restart_…` at a lock wait, `ai_switch_tests::a_team_tab_switches_…` at a screen wait) run with the grant off. The only change on their path is that the hand-off name is made earlier in `start_run`, with no file written. Both passed on the module rerun. I judge them load flakes, not caused by this round.

No new findings. The open items are QC's real-claude check (AC-T13/AC-T14, `onFailure` accepted in a `--settings` hook) and the confirm-on-return questions in D143 and D130.

## Rule check P4-6 (round 2)
| ID | Result | Evidence |
|---|---|---|
| HU-0 | pass | Own hand-off writable; other sessions' not (H1/H2 red). |
| D143 | pass | Own folders unwritable except this run's hand-off file. |
| USER-13 / USER-4 / D125 | pass | Unchanged from round 1. |
| BASE-51 | pass | H1 and H2 one at a time, cmp restored. |

## Files read (round 2)
crates/vr-ide/src/ai/mod.rs (diff), README.md (diff), crates/vr-ide/src/ai/roots_tests.rs (new test), crates/vr-ide/src/ai/auto_clear.rs (`new_path`).
