# Review — spec 01_spec-team.md + P1 board 02_tasks-team.md (D100, D101)

Reviewer (opus), 2026-11-29. Checked against: /home/rainy/DEV/ai-dev-team at f2cfc0f, `claude --help` 2.1.332, vr-ide `ai/{mod,spawn,switch,restore}.rs`, `session.rs`, `vr-config/src/paths.rs`, the three Claude configs' `plugins/installed_plugins.json`.

Direction is sound: `--plugin-dir <dir>` (per session, no install, account-independent) is the right P1 vehicle, and an embedded tree plus a session marker is a base P2/P3 can build on without rework. The defects are in how the copy is keyed, how far the rename reaches, how the plugin is removed, and the missing plan/threat model.

## Blockers

**B1 — Version-keyed dir collides: the workspace version is fixed at `0.1.0`** (`Cargo.toml:6`, never bumped in 579 commits). Every build with different `assets/team` content maps to the same `<state>/team/0.1.0/`. Two vr-ide windows from different builds (or a rebuilt binary next to a running one) each see the other's copy as "tampered". Each rewrites it under the other's live sessions, and they keep flipping it back and forth. The spec edge case "old version dir stays until no session uses it" can never be true.
Change: key the dir by the embedded content hash (`<state>/team/<sha256-16>/vr-team`). Once written, the dir is never changed. A bad dir is renamed aside and a fresh one installed; it is never rewritten in place. Update spec Scope 2, AC-T4, the edge case and T3.

**B2 — "Rewrite every `ai-dev-team` reference" would break the project state.** The plugin uses `.ai-dev-team/` as the project state dir (`$TEAM_STATE`). It is hard-coded in `leader-guard.py` (`ALLOWED_DIRS`, `TEAM_WRITE`, `SCRATCH_PATH`, local.md, the board path), `run-heavy.sh` (local.md, `AI_DEV_TEAM_LOCK`, `/tmp/ai-dev-team-heavy.lock`), `golden-diff.py`, `monitor-scan.py`, `team-paths.md` §3–4, and `TEAM_TOOLS=~/.local/state/ai-dev-team/qa-tools`. That is 344 hits in 44 files. Applying T1's verify (`grep: no ai-dev-team`) would rename the state dir and orphan this repo's own board, decisions and rule ledger, and every other project's. It would also split the machine-wide heavy lock while the old plugin and vr-team run side by side.
Change: decision + spec line saying P1 keeps `.ai-dev-team/` as the project state dir. It also keeps the `AI_DEV_TEAM_*` env names, the heavy-lock path and `TEAM_TOOLS`. Rewrite only the plugin name, the `ai-dev-team:` namespace prefix (skill and agent names, `/ai-dev-team:dev-team` in guard regexes and messages), the plugin-cache path, and `plugin-src.sh`/marketplace/update logic. Also rename guard denial texts to `vr-team guard` so QC can tell the two guards apart. Narrow T1/T2/AC-T6 greps to exactly these patterns.

**B3 — Plugin removal (D101) is folded into the QC task, with no preconditions or sequencing.** Facts:
- (a) The plugin is enabled in **three** configs, not two: `~/.claude`, `accounts/mvanvu` and `accounts/vufixecom`.
- (b) This leader session and its agents run the guard hook and `TEAM_BIN` from `accounts/mvanvu/plugins/cache/mvanvu/ai-dev-team/1.0.46/`. If uninstall deletes that dir, `python3 -I -S <missing file>` exits with code 2. Exit 2 in a PreToolUse hook is a block, so every Edit/Write/Bash/Agent call of the session is denied. The leader can then neither write board notes nor re-run AC-T1. The `.in_use/<pid>` marker suggests deletion is deferred while the session lives, but this is unverified.
- (c) Unless the installed `vr-ide` (what the user starts on return) is rebuilt with P1 through `scripts/install.sh`, removal leaves the user with no team at all.

Change: a separate task T7 after T6 **and** the final review. Preconditions:
1. `scripts/install.sh` has been run and the installed binary embeds the P1 hash.
2. A team session started from the installed binary passes AC-T1.
3. Board notes are written first, with the exact uninstall commands per config and the reinstall command for rollback.
4. A check (in a scratch config, or by reading the Claude docs) of whether uninstall deletes an in-use cache dir.

Uninstall is the session's **last** action. The user decides about `~/.claude`, or the leader logs it as a decision (D101 says "both").

## Major

**M1 — No plan, contracts or threat model for a `security_sensitive: yes` feature.** The board's `SEC (state-dir rules of D79/SEC-19 style)` names no testable requirements, and T3 leaves `build.rs` vs `include_dir` to the developer.
Change: add a short `02_plan-team.md` that fixes the following:
- Embedding: `build.rs` generates a manifest of `(path, mode, include_bytes!)` plus the hash, using the workspace `sha2` (no new crate), with `rerun-if-changed=../../assets/team`. `include_dir` does not track changes on stable.
- The `team.rs` API (`ensure(state) -> Result<PathBuf, TeamError>`).
- The `start_program` signature change, which today has no session context and has four callers: `spawn_started`, the restart at `mod.rs:1292`, `switch.rs:909`, and restore through `spawn_started`.
- The session field.
- The first-prompt rule (M4) and the prune rule (M3).

Add SEC-T1..n, for example:
- No-follow walk (`openat`/`O_NOFOLLOW`).
- `<state>` and `<state>/team` are owned by the uid, not symlinks, and `mode & 022 == 0`.
- Refuse a relative state dir (the `./.vr-ide` fallback in `paths.rs`).
- Exact entry set: an extra file (a planted agent, skill or `hooks.json`) counts as tamper.
- Unique temp dir + `rename`; when `rename` fails with `ENOTEMPTY`, verify the winner's copy and delete the own temp dir.
- Exec bits come from the build manifest (the git 100755 set: run-heavy.sh, rule-checks.sh, monitor-*.{sh,py}, golden-diff.py), never from the disk.
- Files 0400/0500 and dirs 0500 after the write, so agents cannot edit `$TEAM_BIN` by accident and python cannot drop `__pycache__` into the copy.
- The session file stores no path (SEC-8/18).
- State the scope: a same-uid attacker is out of scope, the check is for accidents and partial writes, and TOCTOU between check and use is accepted on that basis.

**M2 — T1 is not one sonnet M job.** It combines a mechanical copy and rename with judgement work: Phase 0 version/update logic, the `plugin-src.sh permissions` path, the monitor's landing target and the D100 approval gate, `team-paths.md`, and check-plugin's version/changelog check. It is also the foundation T2 and T3 wait on.
Change:
- **T1a** (S, sonnet): copy + namespace rename + notices per B2/m1.
- **T1b** (M, opus): remove the plugin-specific logic.
- T2 and T3 depend on T1a only.
- Define the P1 monitor in the spec. Proposed: it lands rule changes only on a `team-rules/*` branch of the vr-ide repo and never merges; a merge plus rebuild is the user's approval (D100); otherwise it is report-only until P3. Add an AC for it.

**M3 — Old dirs: "kept while a session uses them" has no mechanism.** Several vr-ide processes run at once, and deleting a dir a live session uses blocks all its tools (the exit-2 effect from B3). Change: P1 deletes nothing except at vr-ide start. It then removes only dirs that are not current and that no same-uid `/proc/*/cmdline` names in `--plugin-dir`. Add an AC and a test.

**M4 — Start and restart semantics are underspecified, and T4 is too big.**
- `/vr-team:dev-team` must go only into a New start, as the last argv word.
- A switch or restore by id (`Start::Id`) must never send it again.
- Restore with accounts and no id falls back to New (`spawn::again`/`new_without_id`), and the tab menu has a "fresh" restart. Decide whether those send the prompt again (proposed: yes, because a team tab without the skill leaves the guard inactive).
- Add the Enter-restart path (`mod.rs:1292`) to AC-T3.
- `session.rs` (`AiSession`, `#[serde(default)]`) is missing from T4 Files. Store `kind = "team"` (a string, so P2 roles can extend it), never the path.
- Split into **T4a** (command, palette, `/team`, picker, args, i18n, key binding) and **T4b** (marker through switch, restore, restart and the session file, with the fake-claude argv replay).

**M5 — Drift from the live source during P1.** This run's monitor and fixes keep landing in /home/rainy/DEV/ai-dev-team after the T1 import. Change: record the import commit (`assets/team/IMPORTED_FROM`). T6 must show `git log <base>..HEAD` in the source is empty or ported, and T7 removes nothing until it is. Alternatively, turn off monitor landing for this run after T1.

**M6 — Verify columns are not feasible as written.**
- No "vr-ide test account" exists; only mvanvu and vufixecom are logged in.
- Until T7, the old plugin is loaded beside vr-team, so proofs must rely on vr-team-only names and messages (B2).
- Change T6: real claude on a scratch repo with the two existing accounts for AC-T1/T2. A fake claude logging argv for AC-T3/T7. AC-T1 re-run after removal in a new session (T7).
- T2: check-plugin.py §7–11 are the guard's behaviour tests (they run leader-guard.py), and a Rust port of only the structural checks loses them. Keep the adapted checker as `assets/team/check.py` (not embedded) and have `team_content.rs` call it, plus Rust checks for the manifest, modes and hash. T2 becomes M.

## Minor
- **m1** Licence and notices are required, not "if needed": carry the ai-dev-team MIT LICENSE and the Cloudflare and Nayuki notices into `assets/team/vr-team/` (embedded) and a top-level `THIRD-PARTY-NOTICES.md`. Exclude `icon.png`, `marketplace.json`, `.claude/`, `CLAUDE.md` and `scripts/icon-source.svg`. Include `.claude-plugin/plugin.json` (the board's import list omits it).
- **m2** `TEAM_BIN` is already derived from the skill base dir (`team-paths.md`), and that works under `--plugin-dir`. Do not hard-code `<state>/team/<version>`. `$CLAUDE_PLUGIN_ROOT` is not in the leader's Bash env. Just drop the `~/.claude/plugins/cache` fallback.
- **m3** The no-warning edge case cites SEC-19, which is the no-follow history-migration rule. The account-folder read ban is SEC-16 (as amended). Not detecting in vr-ide is acceptable. Optionally add a check to vr-team's Phase 0, which runs as Claude where SEC-16 does not apply: if any `ai-dev-team:` skill is listed, tell the user once.
- **m4** The non-functional rule "no write outside `<state>/team`" is true only for vr-ide itself. Team scripts write to `/tmp` (lock, guard cache) and `~/.local/state/ai-dev-team`. Say so.
- **m5** AC-T4's "replaced or refused" must say which case gets which: content mismatch or extra entry → aside + rewrite; symlink, wrong owner or group-writable state or team dir → refuse, the team does not start. Also "one notice" per what (per start)?
- **m6** Start Team when `ai_tools` has no `claude` entry → one notice. Mark the team tab (label) so it can be told apart.
- **m7** T3: check with real claude whether 2.1.332 writes into a `--plugin-dir` folder (the cache dirs get `.in_use/`). If it does, the exact-entry rule in M1 must allow that one name.
- **m8** The board has no critical-path line. Proposed: T1a → T3 → T4a → T4b → T6 → final review → T7, with T1b ∥ T3, T2 after T1b, T5 after T4b.

## Coverage
AC-T1…T8 are each covered by a task. Not covered until the changes above: prune (M3), first-prompt rules (M4), monitor in P1 (M2), removal preconditions (B3), import drift (M5).

## Verdict
CHANGES_REQUESTED — fix B1–B3 and M1–M6 in the spec and board (and add `02_plan-team.md` with SEC-T*). A re-review then only checks those changes.

## Re-review (round 2) — changes only

Read: D103, 02_plan-team.md (new), 01_spec-team.md, 02_tasks-team.md (revised), against 02_threat-model-team.md.

| Finding | Status | Where |
|---|---|---|
| B1 hash-named write-once copy | resolved; spec Scope 2/3, AC-T4, edge case and NFR still said `<version>` / 0700-0600 / "rewritten", fixed below | plan §2, T3, SEC-T3 |
| B2 rename scope | resolved | D103, spec Scope 1, T1a |
| B3 removal | resolved (all three configs, T7, preconditions, rollback, last action); the T7 preconditions lacked the final review and SEC-T15 item 5, fixed below | D103, T7 |
| M1 plan, contracts, threat model | resolved | 02_plan-team.md, 02_threat-model-team.md |
| M2 T1 split + P1 monitor | resolved | T1a, T1b, D103 |
| M3 cleanup only at start, unused dirs only | resolved | plan §2, T3, SEC-T7 |
| M4 first prompt / restart / session kind / T4 split | resolved; "typed" vs SEC-T11's argv word was inconsistent, fixed below | plan §3, T4a, T4b |
| M5 import drift | resolved | `assets/team/IMPORT`, T6, T7 |
| M6 verify feasibility, checker kept | resolved | D103, T2 (M), T6 |

All 18 rules are in a Rules column: SEC-T1–T7 and SEC-T16 in T3; SEC-T8, SEC-T10, SEC-T11, SEC-T12 and SEC-T14 in T4a; SEC-T9 and SEC-T11 in T4b; SEC-T13 and SEC-T18 in T1b; SEC-T4 in T2; SEC-T17 in T1a, T6 and T7; SEC-T15 in T7.

One-line text fixes made by the reviewer:
1. Spec Scope 2: the copy is written once to `<state_dir>/team/<content hash>/vr-team/`, read-only (0500/0400/0500), and a bad copy is moved aside and never edited in place (was: per version, 0700/0600, rewritten).
2. Spec Scope 3: `--plugin-dir <state>/team/<content hash>/vr-team`; the first prompt is passed as the last argv word when a new conversation starts; a fresh restart **or a fallback to a new conversation** passes it again.
3. Spec AC-T4: the copy is read-only (dirs 0500, files 0400, scripts 0500) and matches the embedded content (was 0700/0600).
4. Spec edge case "upgrade": each build has its own hash dir, and old dirs are removed only at start when no process uses them (SEC-T7).
5. Spec NFR: written once per content hash (was per version).
6. Plan §2: dirs 0500 (was "0500/0700"), with `<state_dir>/team` itself 0700. Cleanup patterns now match the plan's names (`<hash>.bad-*`), and stale `.tmp-*` dirs are removed too (SEC-T5).
7. Plan §3 and board T4b: the prompt is "passed as the last argv word", never "typed" into the terminal (SEC-T11).
8. Board T1b: TEAM_BIN stays derived from the dev-team skill base dir (as today). The revision had switched to `$CLAUDE_PLUGIN_ROOT`, which the leader's Bash shell does not have, so TEAM_BIN would come out empty.
9. Board T4a Files: added `ai/switch.rs` (start_program call site only). Changing the signature breaks that caller, so T4a would not build without it.
10. Board T7: the preconditions now include "P1 passed QC and the final review" and "SEC-T15 item 5 recorded". All uninstalls and the read-back run in one Bash call, so a deleted hook cannot block the read-back.

Remaining notes (non-blocking, no change needed before the build):
- T3: SEC-T16 decides whether claude needs to write into the plugin folder. If it does, the 0500 dirs (SEC-T6) must leave that one entry writable, or claude's write must be shown to fail harmlessly.
- Spec NFR "no write outside `<state_dir>/team/`" is true for vr-ide only; team scripts write `/tmp` and `~/.local/state/ai-dev-team` (m4). T5 docs can say so.

APPROVED — build may start.
