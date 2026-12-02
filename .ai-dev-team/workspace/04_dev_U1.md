# U1 — port vr-team native-only changes to upstream ai-dev-team

Repo: /home/rainy/DEV/ai-dev-team, worktree `.worktrees/u1`, branch `team/u1` from f2cfc0f (upstream branch is `master`, not `main`).
Commit: e5dda6f "Add native mode for runs vr-ide orchestrates and keep the guard inert outside team sessions". Not merged, not pushed.

## Method
- Copied `assets/team/vr-team` to the scratchpad, mapped names back (`vr-team guard` -> `ai-dev-team guard`, `.vr-team` -> `.ai-dev-team`, `vr-team:` -> `ai-dev-team:`, `vr-team` -> `ai-dev-team`; `vr-ide-team` untouched), then `diff -ru` against the worktree at f2cfc0f, read with CHANGES.md.
- Ported only what is gated on `AI_DEV_TEAM_NATIVE`, `AI_DEV_TEAM_WORKER`, the `mcp__vr-ide-team__*` tools or `VR_IDE_HANDOFF`.

## Ported, file by file
- `agents/developer.md`, `agents/qc.md`: appended "## Headless worker (vr-ide)" (applies only when the worker tools are listed). Byte-identical to the mapped vr-team copy.
- `agents/reviewer.md`: same section + `tools:` lists `mcp__vr-ide-team__report_done, ask_leader, run_heavy, heavy_status`.
- `skills/dev-team/SKILL.md`: "## Native tools (vr-ide)" section before Phase 0 (dropped vr-ide-internal IDs `AC-O10`, `P2-10b`, `BoardStore::open`, "content hash"; worker sentence now points to AI_DEV_TEAM_WORKER and the agents' Headless worker section); "(native mode: the run notes ...)" at presence, watchdog, phase0 checklist, Plugin updated step 4, fable-policy, eta lines; native note on workspace archive (`mv` denied, ask the user); Phase 0 step 7 `VR_IDE_HANDOFF` hand-off (+ "Without that env there is no hand-off file").
- `skills/dev-team/references/rule-packs.md`: verdict gate "Native tools" bullet.
- `skills/dev-team/references/team-paths.md`: §5 "Native mode" bullet.
- `hooks/leader-guard.py`: docstring (native mode + team-sessions-only paragraph; also fixed the garbled "are left alone" sentence); imports fnmatch, glob; native block (EDIT_TOOLS, _tool_target, NATIVE_ENV/WORKER_ENV, worker_session, worker_role, settings rule `_claude_dir` .. `settings_write_denied`, `_native_find_denied`, board rule `native_board_denied` and helpers, `bash_write_targets` and the shell token helpers `_line_tokens`, `_command_at`, `_segments`, `_split_substitutions`, `_drop_note_heredocs`, `_settings_file`); `find_root` knows `02_tasks-<feature>.md` only in native mode; `main()` worker handling (agent_id `headless-worker`, agent_type from role, no Stop / prompt check), native board + settings rules before the run-root return.
- New (AC-T10): `native_session()`, `_leader_transcript()`, `team_session()`; `main()` returns after the run root unless `team_session(data)`; the UserPromptSubmit hotfix note goes only to a team session or a prompt that types `/ai-dev-team:dev-team`.
- `scripts/check-plugin.py`: sections 12 (native board / settings / worker, plus no-env prose cases, find_root), 13 (AC-T10), 14 (SKILL native text + agent sections), all through the real hook (`python3 -I -S`), vr-ide env names stripped first.
- `CLAUDE.md`: guard bullet mentions native rules and the plain-session rule; change log row `1.0.47` (no version bump: 1.0.47 rows already ahead of the pushed 1.0.46).

## Skipped on purpose (not native-only, or monitor = U3)
- Monitor: agents/monitor.md, skills/monitor, monitor-scan.py, monitor-integrate.sh, guard monitor branch, SKILL monitor-retired text, plugin.json description.
- Non-native hardening that would change the prose path: T10 literal-command leader allowlist (`bash_denied` / `_leader_cmd_ok`), `TEAM_FILE` / `_no_link` in edit_denied, leader `_settings_file` denial without env, settings rule for prose runs (vr-team applied it to "every session of a run"; here native/worker only), local.md `leader_guard` line rule, private 0700 marker dir, `rule-checks.sh resolve` / `migrate-state` / `disk` / `restore-team-file`, `git -C` rewrites, items 35 / BASE-55, COST-22 text, `.vr-team` state folder (U2).
- Choice: settings/hooks rule gated on native_session() only, so a prose leader's `.claude/` writes stay allowed as upstream had them.

## AC-T10 finding
Upstream f2cfc0f decided "in a run" only by `find_run_root` (cwd or a named path under a repo whose `.ai-dev-team/workspace/02_tasks.md` exists). Everyone-rules (shared-tree `git stash`/`checkout --`, `pkill`, `nohup`/`&`, `sleep` loops, substitution writes, hotfix-marker rule) and agent rules then ran for ANY session in that repo, also a plain one; the hotfix prompt note was also added there. Fix: deterministic `team_session(data)` = `AI_DEV_TEAM_NATIVE=1` or `AI_DEV_TEAM_WORKER` set, or the session's transcript holds a real dev-team load (`leading_run`), or an agent call whose leader transcript (the path before `/subagents/`) holds one. Stop check already needed `leading_run`.
Proof: sanity run with the gate removed from a copy -> check-plugin reports 9 AC-T10 problems (`git stash`, `pkill`, sleep loop, `nohup`, marker in a plain session and its agent); with the gate -> 0.

## Prose path unchanged (diff of each conditional)
- `native_board_denied`: first line returns False unless `AI_DEV_TEAM_NATIVE == '1'` or AI_DEV_TEAM_WORKER set.
- settings rule: called only under `native_session()`.
- worker block in main(): only under `worker_session()`.
- find_root: the feature-board glob is `native and glob(...)`; `02_tasks.md` test as before.
- team_session gate: a prose leader has `leading_run` true (the same test the old code applied before every leader rule); its agents share the session / leader transcript. Only sessions that are no team session lose the everyone-rules (the AC-T10 intent).
- UserPromptSubmit: marker writes unchanged; the note is kept for team sessions and typed dev-team commands.
- Removed upstream lines in the diff: only the docstring lines, the old find_root test line, and two lines of main() that are re-added with the conditions above. No other upstream logic changed.
- Tests: section 12 no-env cases (leader board Edit/Write allowed, agent cp onto board allowed, leader project Write denied, `.claude/settings.json` write/read by an agent allowed as before, find_root(feature-only repo) None) and section 13 leader-session reference denials.

## Gate
- `python3 scripts/check-plugin.py`: `ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)`
- `claude plugin validate .`: passed with the pre-existing warning (CLAUDE.md at plugin root not loaded).
- The repo has no other hook tests (check-plugin.py holds them).

## Open
- Residual: an agent call whose payload has neither the leader's session cache nor a resolvable leader transcript is now left alone (fail-open, like any guard error).
- SKILL / guard name `.ai-dev-team/` as the state folder (D120 dropped U2: it stays `.ai-dev-team/`).
- Not merged into master; leader merges (plan: merge locally, push at U-push).

## Fix round 1
Review: review_U1.md (CHANGES_REQUESTED). Changes left uncommitted on top of e5dda6f (the leader commits, BASE-24).
Before any change I copied `hooks/leader-guard.py` and `scripts/check-plugin.py` (e5dda6f state) to `qa-artifacts/U1/`. Red was shown by adding the new tests first against the unchanged guard, so no file was mutated for the demonstration and nothing needed restoring.

1. [major] A worker could write `leader_guard: off` → ported `GUARD_LINE`, `_edited_text`, `_brace_words`, `_matches_name`, `guard_line_denied` from vr-team (only the names changed). It is called in `main()` only under `native_session()`, before the `find_run_root` / `guard_off` return, and fails closed (`except Exception`). Without the env it is never called, so the prose path is byte-equal in behaviour. I chose this over "ignore guard_off in native mode" because the user's own `leader_guard: off` (edited outside the session) keeps working; no tool call of a native session can add or change the line, and local.md changes only through Edit / Write. Denial text: "ai-dev-team guard (native mode): only the user turns the guard off ...".
2. [minor] `native_board_denied` and `settings_write_denied` now catch `Exception` (was ValueError / OSError / TypeError); `guard_line_denied` does too. Docstrings agree: "any error inside denies".
3. [low] `native_board_denied`: a Bash command with an interpreter word (`python*`, `pypy*`, `node`, `nodejs`, `perl`, `ruby`, `php`, `deno`, `bun`, `lua`, `tclsh`, `osascript`, any path) that names a board file (`02_tasks*.md`, `board-*.json`, case-folded) is denied. Residual: an interpreter that builds the name at runtime (string concatenation, env variable) is not seen.
- Docs: guard docstring, `CLAUDE.md` guard bullet and the 1.0.47 row, and the check-plugin header item 12 now name the local.md rule, the interpreter rule and fail-closed handling.
- Tests (check-plugin §12b/12c/12d, real hook):
  - 12b, local.md: worker Write / leader Edit adding the off line, worker Bash append, a Bash write of local.md after `cd`, and an interpreter line naming leader_guard are all denied. Two allowed cases: a worker Edit of local.md that leaves the guard line alone, and a `grep` of it. Prose unchanged: with no env a leader Write and an agent append of the line are allowed. End-to-end exploit: whatever the hook lets through is applied to local.md, then the worker's `pkill -f vite` must still be denied.
  - 12c: malformed (string) `tool_input` for Bash and Write is denied with NATIVE and WORKER, and allowed with no env.
  - 12d: python one-liner, node one-liner, python heredoc, perl -pi on a case-folded name, and an interpreter by absolute path are all denied. Allowed: print(1), the notes file, and grep of a board. No-env agent python write: allowed (prose unchanged).
- Red (unchanged guard, new tests), saved in `qa-artifacts/U1/red.txt`: 14 problems:
  - local.md (7): Write, Edit, Bash append, Bash write, interpreter, and the end-to-end process kill after Write and after Bash.
  - malformed `tool_input` (4): Bash and Write, each with NATIVE and WORKER.
  - interpreter board writes (3): python one-liner, python heredoc, absolute-path interpreter.
  - The node and perl cases were already denied before the fix (the known-form write parser reached them); they stay as regression cases.
- Green, saved in `qa-artifacts/U1/green.txt`: `ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)`

## Fix round 2
Finding: review_U1.md re-check round 1, finding 1 (major/high). An interpreter that builds the `leader_guard` word (probe 23) or the file name too (probe 24) at run time wrote the off line, and the worker's process kill was then allowed (probe 29). Decision D123: a native session ignores local.md's `leader_guard` line entirely.
Before any change, the round-1 state of the 3 files was copied to `qa-artifacts/U1/round2/`. Red was shown by adding tests first, on the unchanged guard. No file was mutated, so nothing needed restoring.
- `hooks/leader-guard.py` `guard_off(root)`: returns False when `native_session()` is true (new docstring cites D123). It covers both callers: the `main()` return before the everyone / agent / leader rules, and the Stop check. Without the env the function is byte-equal to before, so the prose path is unchanged (U1-a).
- `guard_line_denied` is kept. Its comment in `main()` now says why: it stops a native session from planting an off line that a later prose run on the same machine would honour. Its denial text is unchanged.
- The module docstring ("A native session ignores that line entirely ..."), the `CLAUDE.md` guard bullet and the 1.0.47 row, and the check-plugin header item 12 now state the D123 rule.
- Tests (`scripts/check-plugin.py` §12b, real hook):
  - Probe 23 and 24 end to end, for WORKER and NATIVE (4 cases). The built-word and built-word-plus-built-file-name python one-liners run for real when the hook allows them. The worker's process kill must then still be denied.
  - The user's own off line in local.md: a worker's kill and a native leader's `git stash` are still denied.
  - Prose path, no env: with the off line, an agent's kill and a leader's `git stash` are allowed (the switch works). Without the line, the agent's kill is denied (control case).
- Red (new tests, unchanged guard), `qa-artifacts/U1/round2/red.txt`: 6 problems (4 end-to-end interpreter cases, plus the 2 "off line is ignored in native mode" cases). The prose cases were already green.
- Green, `qa-artifacts/U1/round2/green.txt`: `ok: 40 files, 21 rule packs (BASE:54, COST:23, SWEEP:4, TOOL:4, ARCH:7, COMPACT:13, LIST:4, LIFE:11, QUERY:6, PTR:10, DESIGN:26, REAL:13, EASE:5, CONN:6, FEEL:12, PWA:5, CAP:6, CAPFEEL:7, ABUSE:9, RESEARCH:6, MON:9)`
- Reviewer probe4.py re-run: 23 and 24 still allowed (the write itself is harmless now); 29 (kill with the off line present) → DENY; 30 (prose, no env) → allow; 31 → allow.
- Residual (unchanged, documented): a board file name built at run time by an interpreter (probe 26) is not seen. Low; vr-ide validates its own board store.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-7 | pass | no commit made by me; e5dda6f has no attribution trailer |
| BASE-11 | pass | no checkout / restore / stash used; backups by cp only |
| BASE-24 | pass | changes left uncommitted for the leader |
| BASE-25 | pass | `python3 scripts/check-plugin.py` → ok line above (round 2) |
| BASE-51 | pass | round-1 files copied to qa-artifacts/U1/round2 before changes; red shown with new tests on the unchanged guard (no mutation to restore) |
| COST | pass | only the gate and the reviewer probe were run; nothing left running |
| AC-T10 | pass | §13 unchanged and green |
| U1-a (prose unchanged) | pass | `guard_off` changes only under `native_session()`; the no-env cases in §12b (off switch works, control denies) are green |
| SEC (no switch-off) | pass | §12b: interpreter built word / built name end to end, and the user's off line, are all ignored in native mode; probe 29 → DENY |
