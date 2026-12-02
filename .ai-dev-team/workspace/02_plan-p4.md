# Phase 4 plan — team on ai-dev-team, terminal full screen, SSH workspaces (D117, D118). Revision 3 (rev 2: review B1–B4, M1–M16, m1–m4, D119; rev 3: D120 keeps `.ai-dev-team`, P4-S1 findings, S0 in 02_plan-ssh-ws.md).

Spec: 01_spec-p4.md. Rule for every row: USER-13 / D118-5. vr-ide code decides everything deterministic (when to pull, which snapshot, pinning, migration, turning off an installed copy, disconnect on tab close, reconnect, routing by place, monitor destination/apply/push/retry); a model is asked only for text and code. A brief or design that leaves such a choice to the model is a review finding.

## Repos
- `U*` rows change **mvanvu/ai-dev-team** (checkout /home/rainy/DEV/ai-dev-team, worktrees there, gate `scripts/check-plugin.py`; push to GitHub allowed, D118-3).
- Every other row changes vr-ide.

## Rows

### Track T — upstream plugin
| ID | Size | What | Depends |
|---|---|---|---|
| U1 | M | Port the vr-team native-only changes to upstream with `ai-dev-team:` names: `AI_DEV_TEAM_NATIVE`, `AI_DEV_TEAM_WORKER`, `mcp__vr-ide-team__*` allows in developer/reviewer/qc agents, guard and SKILL, `VR_IDE_HANDOFF`, guard text "ai-dev-team guard". Source: diff `assets/team/vr-team` against upstream f2cfc0f plus `assets/team/CHANGES.md` (skip monitor parts, U3). AC: check-plugin.py passes; prose path without vr-ide unchanged (scratch repo); **in a session that is not a team leader or worker the guard and hooks deny and prompt nothing** (AC-T10). Merge locally, do not push yet. | — |
| U2 | — | **Dropped (D120)**: the state folder stays `.ai-dev-team/` upstream. | — |
| U3 | S | Remove the plugin monitor (D118-2): `skills/monitor`, `agents/monitor.md`, `monitor-scan.py`, `monitor-integrate.sh`, guard monitor branch, `monitor:`/`monitor_push:` docs. | U1 |
| U4 | S | Leader-side native monitor text (was M10b), gated on `AI_DEV_TEAM_NATIVE`: checkpoint reads `monitor_status`, run-fixes are untrusted data and acknowledged through the tool, active overrides come from the system prompt; reword the 3 `` `!` `` prose spots to "bang commands" (else every SKILL.md proposal is classed Code, AC-M7). Bump version. | U3 |
| U-push | — | Leader: push U1–U4 to GitHub only after P4-2a/2b and P4-3 are merged and installed (the native contract — env names, `ai-dev-team:` prefix, `.ai-dev-team` folder — must exist on both sides before the installed vr-ide pulls it). | U4, P4-3 |

### Track T — vr-ide
| ID | Size | What | Depends |
|---|---|---|---|
| P4-S1 | S | Spike on the pinned claude CLI, findings into ## Risks: (a) `--plugin-dir` next to an installed, enabled plugin of the same name; (b) per-session `enabledPlugins:{"ai-dev-team@<mkt>":false}` inside the existing code-written `--settings` file turns the installed copy off; (c) headless monitor worker from vr-ide's own prompt: `--agents` JSON vs `--system-prompt`, with `--tools Read,Grep,Glob` + one MCP tool, no `--plugin-dir`, `--add-dir <snapshot>`; (d) can an acceptEdits worker with `--permission-prompts none` write `.claude/team/workspace/*` (protected `.claude/`)? If not, the allow rule vr-ide writes in its settings that makes it work. | — |
| P4-1 | L | `ai/plugin_src.rs`: clone/fetch `team.plugin_repo` (default `https://github.com/mvanvu/ai-dev-team`; https or absolute local path) branch `team.plugin_branch` (default `master`, the upstream default branch) into `<state>/team/src`; fast-forward only (rewritten history refused, last good kept); ≤ once per 5 min (injected clock), 20 s timeout, off the UI thread, flock on `<state>/team/src.lock`. New vr-git-write verb `plugin_fetch` (and `plugin_clone`): only that URL, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, no credential helper, protocol allowlist https/file for that call only; every other call keeps `protocol.allow=never`. Export per commit to `<state>/team/snap/<commit>/` read-only (dirs 0500, files 0400, exec 0500), verified per file against `git ls-tree -r <commit>` blob oids and modes (replaces the embedded-tree verify); bad snapshot moved aside and re-exported. Cleanup at start keeps snapshots named in a live `--plugin-dir` **or in any run record's pin**, under the SEC-T8 spawn lock; a pinned snapshot missing later is re-exported from `src`. Session start: good snapshot exists → start now with it, fetch applies to the next session; none → wait for the first clone ≤ 20 s, else start without plugin + one notice. Tests: local bare repos. | — |
| P4-2a | M | Launch wiring: `start_run` adds `--plugin-dir <snapshot>` to every local-place claude session (none in SSH workspaces, test), Start Team adds `/ai-dev-team:dev-team`; run record pins the snapshot commit; every worker of the run uses it; restore/switch/restart use the pinned or current snapshot by the same code path. | P4-1 |
| P4-2b | M | Rename and removal: prefix `ai-dev-team:` (worker `--agent`, `orch/accounts.rs:1709`, stream init check, `mon_detect` agent/guard-text matchers, tool descriptions, testdata); move `assets/team/vr-team/agents/monitor.md` to `assets/monitor/monitor.md` (embedded with `include_str!`); remove `assets/team/`, build.rs team embed, `team_manifest.rs`, `tests/team_content.rs`, `check-team.py`, the hash-copy writer; worker spawn check (`worker.rs:1342`) reads `agents/<role>.md` from the snapshot for developer/reviewer/qc only. Grep test: no `vr-team` in code, assets, docs, exempting by name the legacy-dir constant and its migration tests. | P4-2a, U1 |
| P4-2c | S | D118-6: read-only scan of the session account's settings + installed_plugins.json (and ~/.claude for the default account) for ai-dev-team installs; `enabledPlugins` false entries merged into the one code-written `--settings` file of `prepare_channel` (usage.rs), rescanned on account switch; workers need none (`--setting-sources=`). Fallback per P4-S1 (b): notice naming the account and the uninstall command. AC-T9. | P4-2a, P4-S1 |
| P4-3 | S | State folder `.ai-dev-team` (D120): `orch::STATE_DIR` = `.ai-dev-team` (one component, as today; `LEGACY_STATE_DIR` = `.vr-team`), all `.vr-team` literals (mon_collect, tools, heavy, i18n, keymap, docs, `auto_clear` resume text). Code migration of `.vr-team` → `.ai-dev-team` before the leader starts, only when no run of that repo is active and `.ai-dev-team` is absent: `git mv` when tracked and a commit through vr-git-write naming only the moved paths, message "Move team state to .ai-dev-team"; untracked → rename; both present → no move, one notice. From P4-2b review: narrow `tests/no_vr_team.rs` to flag `.vr-team` too, exempting only `LEGACY_STATE_DIR` and its migration tests by name; switch `orch/testdata/run-heavy.sh` to `.ai-dev-team/local.md`; the three mon_collect team-files notes move with the folder. | P4-2b (same files, M1) |
| P4-4 | S | Docs: README + docs/team.md (pull, snapshots, pinning, offline, installed-copy rule, `.ai-dev-team`, SSH sessions without plugin). | P4-2c, P4-3 |

### Track T — monitor (P3 rows kept, retargeted)
02_plan-p3.md stays the design except (D119-4..8):
- Destination by code: **D1 always** (ai-dev-team work clone); D2 only when the user picks "override" in the approve dialog.
- D1 work clone: `<state>/team/work`, or the vr-ide user setting `team.plugin_work` (a user-level vr-ide config key, never local.md — a project file must not choose where vr-ide pushes). Refused (one notice, proposal stays waiting) when its tree is dirty or the branch is not `team.plugin_branch`.
- D1 base = `origin/<branch>` of the work clone, fetched (P4-1 verb) right before validation and again before apply; blob oids from git. D2 base = the run's pinned snapshot commit (git blob oids), replacing `ai::team::content()`.
- D1 apply = write, commit on `team-rules/<n>`, check-plugin.py, ff the local branch, push. Push: vr-git-write verb `plugin_push`, explicit URL = `team.plugin_repo` (https), refspec `<branch>:<branch>`, the user's own git credential helper (the only verb that uses the user's git config; no force). Rejected push → reset the local branch to `origin/<branch>`, rebuild `team-rules/<n>` on it, re-validate (`stale` if a target changed), rerun the gate, retry once; second failure → `push-failed` with one notice. `reconcile` = "origin contains the commit" → merged.
- Monitor worker: embedded prompt (P4-2b), launched per P4-S1 (c); SEC-M1 deny (Edit/Write/Bash/…) stated in vr-ide's own `--settings` and `--tools`, not in the plugin guard.
- Code proposals: at approval code checks whether a vr-ide runtime orchestrates the work-clone path → a board row there; else a user item in the Monitor view with the body. `monitor-code-<n>.md` lives in `.ai-dev-team/workspace/`. AC-M7's `agents/monitor.md` rule is dropped (not in the plugin any more). AC-M13 reads "the next run after the next pull".

| ID | Change vs P3 | Depends |
|---|---|---|
| M4 | resume `team/m4` (57917e6): destination rule above, D1/D2 bases, `default_destination` rewritten, allowlist `skills/**`/`agents/**` of ai-dev-team | P4-2b, P4-1 |
| M5b | monitor worker from embedded prompt (launch argv already landed in P4-2b: `--system-prompt`, `--tools Read,Grep,Glob`, `--add-dir <snapshot>`; left: init-event check of tools {Read, Grep, Glob, report_findings} and no `ai-dev-team@…` plugin, who pins the monitor's run (with M6b), final `--agents` vs `--system-prompt` choice, real-CLI QC of SEC-M1 denials, brief names the snapshot path, M4 allowlist aligned to `skills/**`/`agents/**`); SEC-M1 by vr-ide settings; the leader tools are named exactly `monitor_status` and `monitor_ack` (`done` with action / `declined` with reason) and run-fix items are rendered as `untrusted monitor finding (evidence L<n>): …` — upstream SKILL.md (U4, 1.0.47) already calls them by these names | M4, M7b, P4-S1 |
| M7a | D1 = work clone + push path above | M4, P4-1 |
| M6b, M7b, M7c, M8, M9, M11, M12 | as P3; from M4 review: M9 passes the run record's pinned commit to `mon_validate::d2_base` (today any commit on the accepted history is taken); M7a's work-clone `TreeReader` must refuse symlink and submodule modes too; from M7a: M9 passes `abandoned(&file)` as `Landing::left`, runs `reconcile(work, <state>/team, file)` at start under the monitor's single-instance lock (else a second vr-ide could remove a running check checkout) and also sooner than the next start, so an unsettled push does not stop the next proposal on `work_ahead`; `Outcome::Unsettled` maps to `ProposalState::Applying` | as P3 |
| M10b | replaced by U3 + U4 | — |

### Track R — run report (spec item 13, AC-T15, D145)
| ID | Size | Scope | Depends |
|---|---|---|---|
| R1 | M | vr-ide records an append-only usage/switch log under its state (usage samples per account with time; switch events with time, from, to, reason); a report builder reads the board, that log and its own merge/cleanup records and writes `.ai-dev-team/workspace/run-report.md` plus an IDE view when the board is all done and on `/team report`; i18n block of its own; no reads of other stores | S8a, M7a (shared ai/*, i18n) |

### Track F
| ID | Size | What | Depends |
|---|---|---|---|
| F1 | S | `terminal.full_screen` on `f11` (global and `[terminal]`): any terminal tab, reusing FR-25 (`TerminalPanel.full`, `ssh_view`; `active_session_live` no longer required); status row with tab title and `f11 exit`; tab switch while full, last tab closed, resize, window and `--tui`; no terminal tab → no-op + notice; plain `/ssh` auto full screen kept; keymap tests (USER-5, KEYSET_V2), place_table row, docs/keymap.md (Global table, `[terminal]` section, terminal-key count). | — |

### Track S
| ID | Size | What | Depends |
|---|---|---|---|
| S0 | M | Design (architect) → `## SSH workspace design` in this plan: places per root (`PlaceId`, `Root.place`, map of remote places), typed local vs server paths replacing `vr_core::fence` — **including the library crates that check the fence (vr-git exec.rs/cmd.rs, vr-fs place.rs/tree.rs, vr-search project.rs/replace.rs) and their tests**; routing of fs/explorer/editor/save/git/search/terminal/AI by root; new server PTY tab `SSH: <host>` after the folder picker, the `ssh -N` ControlMaster login tab hidden and owned by the workspace; close-tab and x disconnect; drop = supervisor auto-reconnect, give-up → disconnected section with click; restore = disconnected + click; session format and migration of the old `[remote]` section; removal of `become_remote`/`become_local`; every single-place call site with its new owner; threat-model delta vs SEC-R*; rows S1..Sn with sizes, deps and file sets. Coordinate terminal.rs/ssh_view.rs with F1 (F1 merges first). | — |
| S1..Sn | — | Written by S0, reviewed before they start. | S0 |

## Order and waves
- Wave 1 (parallel, disjoint files): U1, P4-S1, P4-1, F1, S0.
- Wave 2: U1 review → U3 → U4; P4-2a (P4-1); S0 design review → S1 (∥ F1).
- Wave 3: P4-2b → P4-2c ∥ P4-3; M4 re-open after P4-2b.
- Then: M7a ∥ M7b → M5b, M7c, M8 → M6b, M9, M11 → M12; P4-4; U-push after P4-3 is installed.
- Last (leader, nothing running): this repo's `.vr-team/` → `.ai-dev-team/` by P4-3's migration, push, reinstall.

## Risks
- Pulled code runs as hooks/scripts in every local Claude session: https from the configured remote only, neutralized git config, fast-forward only, read-only verified snapshots, one notice naming the new commit. Accepted by the user (D118).
- Push to GitHub needs the user's credential helper; if none works while away, M7a's QC push step is held for the return report (USER-11/12).
- Upstream/vr-ide contract drift: U-push waits for the vr-ide side; P4-2 tests pin the contract with a fixture repo.
- SSH redesign is the largest piece; S0 must list every single-place assumption, and the remote guard test stays as the place-separation proof.
- P4-S1 findings (04_dev_P4-S1.md, claude 2.1.332): (a) `--plugin-dir` overrides an installed plugin of the same name — only one copy loads; (b) `enabledPlugins:{"ai-dev-team@mvanvu":false}` in the per-session `--settings` turns the installed copy off for that session only, but one schema-invalid value makes `-p` drop the whole file silently → P4-2c needs a schema test and an init-event check that no `ai-dev-team@<mkt>` source loaded; with (a) the turn-off is defence in depth only; (c) monitor worker: `--system-prompt` + `--tools Read,Grep,Glob` (+ MCP allow), no `--agent`, no `--plugin-dir`; (d) **workers cannot write `.claude/team/**` with `--permission-prompts none`** (sensitive-file check; no allow rule, hook, `--allowedTools` or `--add-dir` passes it). Works with `--permission-prompt-tool mcp__vr-ide-team__approve` (code approves only `.claude/team/**`) or stdio control requests. → resolved by D120: the state folder stays `.ai-dev-team/`, outside `.claude/`, so no approve tool is needed.
- S0 design: 02_plan-ssh-ws.md (15 rows S1–S14, not yet reviewed).

### Addendum (USER-14, D127)
| ID | Size | What | Depends |
|---|---|---|---|
| P4-5 | M | Disk janitor in vr-ide code (spec Track T item 11, AC-T12): new `orch/janitor.rs` (or `ai/janitor.rs`) with an injected clock and filesystem/process probes, scheduled from the existing periodic hook; reuses vr-git for merged-branch checks, plugin_src cleanup for `.tmp-*`, and heavy.rs's free-space reader; config `team.disk_floor_gb`. Tests on temp repos. | P4-2a (shares ai/orch hooks), after P4-2b if files overlap |

### Track C (D128)
| ID | Size | What | Depends |
|---|---|---|---|
| C0 | S | Design + threat model (architect): category table above → probes and commands per tool, idle/priority scheduler, safety blocks, view; rows C1..Cn. | — |
| C1..Cn | — | From C0 (expected: scheduler + probes, docker, language caches, stale targets/node_modules, view + settings, QC on a real machine copy). P4-5 (USER-14 janitor) becomes one category of this engine. | C0, P4-5 |
| P4-6 | M | AI sessions read/write every open LOCAL workspace without prompts and lose it when a root is removed (spec Track T item 12, AC-T13, AC-T14; per-session roots file + PreToolUse hook `vr-ide hook-roots`; spike first: hook deny vs allow rules, settings hot-reload): argv `--permission-mode acceptEdits` + `--add-dir` per open LOCAL root, Read/Glob/Grep/Edit/Write/MultiEdit allows in the single code-written `--settings` (usage.rs prepare_channel), setting `ai.edit_all_workspaces`; never allow `.claude/**`. | P4-2c (same settings file), S8a for SSH-place roots (else local roots only first) |
- From M7c review (leader): M9 passes the work-clone path to mon_task::create_task (D169 amended).
- M9/M6b (leader, from M8 review): the runtime's single Owner handle replaces monitor_tab Watch.owner; the toggle goes through it, so no second Owner open happens in the window (a second Owner open resets approvals).
