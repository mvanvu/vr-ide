# Review U1 — native mode port to upstream ai-dev-team (e5dda6f on f2cfc0f)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.
Skills loaded: ai-dev-team:code-review-checklist, ai-dev-team:security-review-checklist.

Verdict: **CHANGES_REQUESTED**

## Findings

[major / high] hooks/leader-guard.py:1653 — CWE-284: a native worker turns the guard off by writing `.ai-dev-team/local.md`
Data path: worker Write / Bash `echo 'leader_guard: off' >> .ai-dev-team/local.md` → `guard_off(root)` → `main()` returns before every everyone / agent rule.
Exploit (proved through the real hook, scratch repo, `AI_DEV_TEAM_WORKER=developer`): the Write and the Bash append of the `leader_guard: off` line are both allowed. After that, a worker's process-kill command and its inline-python project write are allowed, where they were denied before. Only the native board and settings rules still hold. A worker runs unattended with edits auto-accepted, so one prompt-injected or confused worker switches off the shared-tree, COST-8, BASE-50 and leader rules for the whole run, including the leader. The vr-team copy that vr-ide runs today has `guard_line_denied` (vr-team `leader-guard.py:375-431`: no tool call adds or changes a `leader_guard` line, and local.md changes only through Edit / Write). After D118 the port drops it, so native runs lose a protection they have now. This also fails the brief's SEC line ("cannot be switched off … by a project file").
Fix: port `GUARD_LINE` / `guard_line_denied` and call it under `native_session()` before the `guard_off` return. That keeps the prose path byte-equal (U1-a). Simpler alternative: ignore `guard_off` when `native_session()` is true, so vr-ide decides on/off (CLAUDE.md: code decides). Add both cases to check-plugin §12.

[minor] hooks/leader-guard.py:744, :573 — the native rules fail open on some errors, though the docstring says "an error inside these rules denies"
Scenario: `tool_input` is not a dict (for example a string) → `AttributeError` is not caught here → caught by the top-level `except Exception: pass` → allowed (probe 12). The harness does not send such payloads, so nothing can reach it today. But the documented contract is wrong.
Fix: catch `Exception` in `native_board_denied` and `settings_write_denied`, or narrow the docstring.

[low] hooks/leader-guard.py:711-745 — the board rule sees only "known forms": an interpreter write to `board-*.json` / `02_tasks*.md` is allowed
Scenario: a worker runs `python3 -c "open('<ws>/board-main.json','w')…"` → allowed. The agents' COST-8 rule also exempts `.ai-dev-team/`. The vr-team copy has the same residual, so U1 adds no new path. Whether it matters depends on vr-ide's store detecting a foreign write (uncertain; not seen).
Fix (optional, U1 or later): in native mode, deny an agent Bash command that names a `board-*.json` / `02_tasks*.md` path with an interpreter (`python`, `node`, `perl`, `ruby`) in the same segment.

## Judged open points (no finding)
- **Agent call with an unidentifiable leader let through — not a bypass.** An agent shares the leader's `session_id`. The leader's first guarded call after the Skill load writes the `ai-dev-team-leader-v2-<sid>` cache, so the agent hits the cache. Without the cache, the `/subagents/` split falls back to the leader transcript. A native worker is a team session by env, whatever the transcript says. The only way to defeat it is to remove both the cache and the Skill entry from the leader's own transcript under `~/.claude/projects`. Leader rules already depend on that same identification upstream.
- T10 literal allowlist, migrate-state / resolve / disk modes, BASE-55 and gate item 35 are not native-gated in vr-team. Leaving them out is right for U1-a.
- A prose leader writing `.claude/settings*.json` is upstream behaviour; it is gated to native mode, which is correct for U1-a.
- Notes say "U2 moves to `.claude/team`". D120 dropped U2, so the note is stale (no code impact).

## Files read
- CLAUDE.md — read
- agents/developer.md, agents/qc.md, agents/reviewer.md — read
- hooks/leader-guard.py — read (diff, plus `main`, `leading_run`, `find_run_root`, `guard_off`, `prompt_check` in full)
- scripts/check-plugin.py — skipped line by line; gate run: `ok: 40 files, 21 rule packs …`
- skills/dev-team/SKILL.md, references/rule-packs.md, references/team-paths.md — read
- Reference: vr-team `hooks/leader-guard.py` (`main`, `guard_line_denied`), CHANGES.md rows 2026-11-29 / 2026-11-30

Probe harness: /tmp/claude-1000/-home-rainy-DEV-vr-ide/0aecf216-8f84-47af-b695-15eda5ba90da/scratchpad/u1/probe.py, probe3.py (scratch repo, real hook through `python3 -I -S`).

## Rule check U1
| Rule | Result | Evidence |
|---|---|---|
| BASE-7 | pass | `git log -1 --format=%B e5dda6f`: no attribution trailer |
| BASE-25 | pass | `python3 scripts/check-plugin.py` in the worktree → `ok: 40 files, 21 rule packs` |
| AC-T10 | pass | `main()` returns at `if not team_session(data)` after the run root; prompt note gated; probe 7: plain agent → allowed; Stop needs `leading_run` |
| U1-a | pass | without env: `native_board_denied` returns at its first line, settings rule under `native_session()`, `find_root` glob gated by `native`; the only other changes are the AC-T10 gate and the prompt note |
| U1-b | pass | the native rules (board, settings / hooks, worker as agent, find_root feature board), Headless worker sections, Native tools, VR_IDE_HANDOFF and "ai-dev-team guard" text are all present; monitor is left for U3 |
| SEC (no switch-off / bypass) | fail | a worker writes `leader_guard: off` to local.md → guard off (finding 1) |
| SEC (no new write path to board / settings / hooks) | pass | the settings / hooks Write and the `..` path are denied (probes 10, 16); the interpreter residual existed before (finding 3, low) |

CHANGES_REQUESTED

## Re-check round 1
Scope: the uncommitted fix on top of e5dda6f (`git diff e5dda6f`): hooks/leader-guard.py, scripts/check-plugin.py, CLAUDE.md. Probes: scratchpad u1/probe3.py, probe4.py (real hook, `AI_DEV_TEAM_WORKER=developer`). Gate re-run: `ok: 40 files, 21 rule packs`.

**Finding 1 (major / high): still open.**
What is fixed (probes 20-22): a Write of a `leader_guard` line, a Bash append and a python one-liner with the literal `leader_guard` are all denied.
What still gets through: an interpreter one-liner that names `local.md` literally but builds the word at run time.
- Probe 23: `python3 -c "open('<repo>/.ai-dev-team/local.md','a').write('leader_'+'guard: off')"` → **allowed**.
- End to end: after that write, the worker's process-kill command is allowed (probe 29). The guard is off again.
Cause: `hooks/leader-guard.py` `guard_line_denied`, Bash branch. `bash_write_targets` cannot see an interpreter's writes and `unread` is False, so `local.md` in the command is checked only against `targets`. The interpreter regex runs only when the literal `leader_guard` appears in the command. Probe 24 builds the file name as well (`'local'+'.md'`), so no text match on the command can close this.
Fix (preferred, deterministic): when `native_session()` is true, `main()` does not honour `guard_off`; vr-ide decides whether the guard runs (by not starting the session in native mode). Then no write to `local.md` can switch the guard off, and `guard_line_denied` becomes a courtesy message. If the local.md off switch must stay in native mode, at least deny every Bash command in a native session that names `local.md` together with an interpreter word (`INTERPRETER_WORD`). Probe 24 then remains as a documented residual, but that is weaker.

**Finding 2 (minor): fixed.** Both native rules and `guard_line_denied` catch `Exception` and deny; probe 28 (a string `tool_input`) → denied.

**Finding 3 (low): fixed for literal names.** Probes 13, 14 and 27 → denied. Building the board name at run time (probe 26) is still allowed. That is acceptable as a low, documented residual: the board json is vr-ide's store and vr-ide validates it, and no rule of this guard can parse the writes an interpreter makes.

No new issue: a read-only `grep leader_guard` is allowed (probe 31), a prose agent without the env is unchanged (probe 30, U1-a), and the CLAUDE.md row matches the code.

### Rule check rows changed
| Rule | Result | Evidence |
|---|---|---|
| SEC (no switch-off / bypass) | fail | probe 23 → allowed, then probe 29 → allowed (guard off) |
| SEC (no new write path to board / settings / hooks) | pass | literal interpreter board writes now denied; built names a documented low residual |

CHANGES_REQUESTED

## Re-check round 2
Scope: the uncommitted fix on top of e5dda6f (D123): `guard_off` returns False under `native_session()`, `guard_line_denied` is kept, check-plugin §12b is added, CLAUDE.md is updated. Probes: scratchpad u1/probe5.py, probe6.py (real hook). Gate re-run: `ok: 40 files, 21 rule packs`.

**Finding 1: fixed.**
- The interpreter writes still succeed (probe 23: name literal, word built at run time; probe 24: name and word built at run time). They no longer matter.
- With `leader_guard: off` in local.md:
  - a worker's process-kill command → denied (probe 29);
  - the native leader's process-kill command → denied (29b);
  - a worker's inline-python project write → denied (29c).
- `guard_off` has two callers, the Stop check and `main()`. Both go through the same native test, so a native session ignores the switch everywhere.

**Residual (low, no change asked):** a native worker can still plant an off line with an interpreter (probe 24). A later prose run on that machine would honour it. `guard_line_denied` blocks every readable form of that write, and a prose run already lets anyone write local.md (upstream).

**Prose path (U1-a): unchanged.**
- A prose team agent (leader transcript holds a real Skill load) without an off line: kill denied (probe 40).
- The same agent with `leader_guard: off`: kill allowed (probe 41), so the user's switch still works.
- A prose agent writing local.md: allowed (probe 30), as upstream.

**AC-T10: unchanged.** A plain agent's kill (probe 7) and a plain session's kill (probe 7b) are both allowed.

**Findings 2 and 3:** still fixed (probes 12, 13, 14, 27 deny).

### Rule check rows changed
| Rule | Result | Evidence |
|---|---|---|
| SEC (no switch-off / bypass) | pass | probes 29, 29b, 29c denied with the off line present; probes 23 and 24 are harmless in native mode |
| U1-a | pass | probes 40 / 41: prose switch honoured; probe 30 unchanged |
| AC-T10 | pass | probes 7 and 7b allowed |

APPROVED
