# M7b — D2: user-level override (developer notes)

Worktree: .claude/worktrees/m7b (branch team/m7b, from master 67a877e). Target dir: target-m7b inside the worktree (kept until merge, D125).

## Progress
- 2026-12-01 read: plan-p3 AC-M12, row M7b, D2 bullets, risks (start_run/prepare_leader, `--append-system-prompt`); plan-p4 rows M5b/M7a/M7b notes; threat model SEC-M7, SEC-M9; USER-13; D125; 04_dev_M7a.md. Disk 32 GB free.
- mon_override.rs written (open_team/lock/read_capped/write_atomic, index with entry hash, list/sort_blocks, apply_d2, remove, proposal file, write_snapshot/SnapshotFile, for_leader) with tests in orch/mon_override_tests.rs (13). Next: usage.rs prepare_leader, mod.rs start_run, then compile.
- usage.rs: prepare_leader (allow TEAM_ALLOW + Read(snapshot), deny Edit/Write <state>/team/**, rule_path refuses glob/control chars), prepare_channel gains deny, SessionFiles.overrides; ai/mod.rs start_run: leader_overrides -> for_leader, --append-system-prompt in front of --mcp-config, VR_TEAM_OVERRIDES env only for the native leader (removed otherwise); usage_files takes the leader snapshot; team_native_tests assert_native expects the deny; tests ai/usage_leader_tests.rs (4); place_audit LOCAL_STATE + orch/mon_override.rs. Lib test build started (background).
- Lib test build (`--no-run`): `Finished test profile ... in 2m 47s`, no warnings or errors.
- First related run: 12 failed. Cause: the test fixture's CHANGES row was empty, which the schema refuses. Fixed the fixture. Second run: 3 failed. Two causes: (a) the folders the tests made were 0775, so the 0o022 check refused them; the tests now make them 0700 as vr-ide does; (b) the fake leader's log parser read the ENV value as a key. Third run `-- orch::mon_override ai::usage ai::team_start::native_tests place_audit` → `ok. 86 passed; 0 failed`. Disk ~30 GB free.

## HAND-OVER (leader stop at ~250k; no edits after this section; worktree unstaged)

### Done (all unstaged in .claude/worktrees/m7b)
- `crates/vr-ide/src/orch/mon_override.rs` (was a stub):
  - Files: `overrides.md` (0600, no-follow, temp+rename, 64 KiB cap that also leaves room for the system-prompt header), `overrides.idx` (`vr-ide overrides index 1` / `next <n>` / `OVR-<n> <proposal hash> <entry sha256>`), `overrides.lock` (flock), `proposals/<YYYYMMDD-HHMM>-<id>.md` (0600, exclusive, `-2`…`-9` on a clash).
  - `apply_d2(state, &D2Apply)`: Override destination only, `check_approval` on the D2 base, Text only, heading fields in a fixed shape; refuses the same body twice; entry numbers are never reused; the index is written first and put back if the file write fails.
  - `remove(state, n)`.
  - `list(state)`: Listing kept/dropped; reasons are "hash not in index", duplicate, malformed and over cap.
  - Snapshot: `write_snapshot(run, sid, text)` (0400, run folder checked by `check_run_dir`; a leftover name is unlinked, never followed); `SnapshotFile` removes its file on drop.
  - `for_leader`, `system_prompt`, and the constants HEADER (AC-M12 text word for word), ENV, SYSTEM_PROMPT_FLAG.
- `crates/vr-ide/src/orch/mon_override_tests.rs` (new, 14 tests).
- `crates/vr-ide/src/ai/usage.rs`:
  - `prepare_leader(state, exe, plugins_off, Option<SnapshotFile>)`: allow is `[mcp__vr-ide-team__*, Read(/<snapshot>)]`, deny is `[Edit(/<state>/team/**), Write(/<state>/team/**)]`.
  - `rule_path` refuses glob or control characters; the leader then fails closed to the prose path.
  - `prepare_channel` gains `deny`; `SessionFiles.overrides`.
  - Mounts `usage_leader_tests.rs`.
- `crates/vr-ide/src/ai/usage_leader_tests.rs` (new, 4 tests: native argv/env/settings/snapshot mode and removal on close; an ordinary claude gets none of it; the prose leader gets none; settings allow and deny exact; unusable paths refused).
- `crates/vr-ide/src/ai/mod.rs` `start_run`:
  - `leader_overrides` (snapshot `<run>/<pid>.leader-<n>-overrides.md`, named after the grant's config; dropped entries logged).
  - `--append-system-prompt <HEADER\n\nentries>` in front of `--mcp-config`, native grant only.
  - `VR_TEAM_OVERRIDES` set only for the native leader with a snapshot, removed from every other run.
  - `usage_files` takes the leader's snapshot.
- `crates/vr-ide/src/ai/team_native_tests.rs`: `assert_native` now expects the deny list (the contract changed).
- `crates/vr-ide/src/place_audit_tests.rs`: `orch/mon_override.rs` added to LOCAL_STATE with its reason. **For review: this widens the audit exception list, as M7a did.**

### Half-done
- Nothing half-written. The tree builds (lib tests compiled and ran green after the last edit).

### Left (gate not run)
1. Red proofs (none done yet). Copy to qa-artifacts/M7b/, Edit to mutate, run, cp back, cmp:
   - R1: `read_capped` without `NOFOLLOW` (or `write_atomic` without the link check) → `a_symlink_is_refused_and_never_followed`.
   - R2: `sort_blocks` keeps a block without an index match → `the_snapshot_keeps_only_entries_whose_hash_is_in_the_index_…`.
   - R3: `start_run` computes `overrides` without `grant` (or env always pushed) → `a_prose_leader_gets_no_overrides_env_allow_or_argv`.
2. `cargo fmt --all --check` (fix by hand), `cargo clippy --workspace --all-targets -- -D warnings`.
3. One `cargo test -p vr-ide --lib`; `--test remote_guard`, `--test hook_roots`, `--test no_vr_team`; flakes per gate 34 (3/3 alone, not in the diff).
4. `git diff -U0 | grep -nE '\|\| true|&& false'`, plus the same grep over the 3 new files.
5. Per-ID table (AC-M12, SEC-M7, SEC-M9, USER-13, D125) with the rule text quoted.

### Decisions (user away)
- DM7b-1: the index holds the entry's SHA-256 as well as the proposal hash, so an entry that copies a real header but changes its rule is dropped too.
- DM7b-2: the snapshot holds the kept entries; the argv carries HEADER + blank line + snapshot. Both are capped at 64 KiB by the same listing.
- DM7b-3: no kept entries → no snapshot, env, Read allow or argv. The deny of `<state>/team/**` is always on for the native leader.
- DM7b-4: a state or snapshot path with glob or control characters refuses the leader's settings, so it starts on the prose path (fail closed, never a settings file without the deny).
- DM7b-5: `--append-system-prompt` was not checked against `claude --help`, because running the real claude is forbidden here. It is claude's documented flag (the same family as the monitor's `--system-prompt`, P4-2b). QC on a real build should confirm it.
- Follow-ups for other rows:
  - M6b (runtime.rs `sweep_run_dir`) should also sweep the `<pid>.leader-<n>-overrides.md` files a crashed vr-ide leaves.
  - M8 shows `mon_override::list().dropped` ("dropped: hash not in index").
  - M5b lists entries with n above the grant start's highest n.
  - M9 calls `apply_d2` and `remove`.

### Nothing left running
All background cargo runs have finished.

## GATE (finished by the gate agent, 2026-12-01)
Logs and originals: .ai-dev-team/workspace/qa-artifacts/M7b/.
- Step 1 red proofs (copy, Edit, run, cp back, cmp identical for every file):
  - R1 `read_capped` without NOFOLLOW: `a_symlink_is_refused_and_never_followed` FAILED at mon_override_tests.rs:297 (red1.log). Restored.
  - R2 `sort_blocks` falls back to the first index line when no match: `the_snapshot_keeps_only_entries_whose_hash_is_in_the_index_and_reports_the_rest` FAILED at :420 (red2.log). Restored.
  - R3 `start_run` computes overrides and pushes `--append-system-prompt` with no grant: `a_prose_leader_gets_no_overrides_env_allow_or_argv` FAILED at usage_leader_tests.rs:245 (red3.log). Restored (ai/mod.rs cmp identical to the pre-mutation copy).
- Step 2: `cargo fmt --all --check` first reported 15 hunks (fmt.log); fixed by hand (no fmt write), re-check clean (fmt2.log). Whitespace/line-wrap only, in ai/mod.rs, ai/usage.rs, ai/usage_leader_tests.rs, orch/mon_override.rs, orch/mon_override_tests.rs. `cargo clippy --workspace --all-targets -- -D warnings` exit 0 (clippy.log).
- Step 3: `cargo test -p vr-ide --lib`: `ok. 2755 passed; 0 failed; 15 ignored` (lib.log, run after the fmt edits). `--test hook_roots` 9/0, `--test no_vr_team` 2/0, `--test remote_guard` 15/0 (integ.log). No failure, so no flake judgement (gate 34) needed.
- Step 4: `git diff -U0 | grep -nE '\|\| true|&& false'` no match; same grep over mon_override.rs, mon_override_tests.rs, usage_leader_tests.rs no match. (mon_override.rs was a tracked stub, so it is in the diff; the two untracked files are the test files.)
- Step 5: per-ID table in the gate report.
- Nothing left running; target-m7b kept (D125).

## Fix round 1
Findings of review_M7b.md. Logs and originals: .claude/worktrees/m7b/qa-artifacts/M7b/fix1/ (red.log, clippy.log, lib.log, integ.log, *.orig).

1. [major] this section and the table below.
2. [minor] Entry-number overflow. `heading_number` (orch/mon_override.rs) now treats a number above `MAX_ENTRY_NUMBER` (1_000_000) as no number (`Malformed`); `apply_d2` computes `next` with `checked_add` and returns `BadField("entry number")` on overflow. Test `a_hand_added_huge_entry_number_is_harmless`: a hand-added `## OVR-4294967295 (x)` is dropped as malformed, the next apply gets number 2, `remove` works, and an index counter at `u32::MAX` is refused, not wrapped.
3. [minor] ai/mod.rs `start_run`: when the native grant is retired for lack of a settings file, `usage_files(app, tool, None, ...)` is prepared again, so the prose leader keeps `--settings` (plugin off-list, statusLine). Test `a_refused_native_grant_leaves_the_prose_leader_its_settings` (state folder `My (work)`: `--settings` present, no permissions, no override argv or env). Judgement on `#` and `!`: a claude Read/Edit rule follows gitignore-style patterns, where `#` and `!` mean something only at the start of a pattern, and `rule_path` always starts the rule with `//`. They are no longer refused (`*?[]\{}()` and control characters still are); test `a_hash_or_bang_in_the_state_path_is_still_named_by_the_rules`. This rests on that reading of the pattern syntax; I did not run the real claude.
4. [low] `spawn::internal_vars` also lists `mon_override::ENV` (`VR_TEAM_OVERRIDES`), so workers, the monitor, terminals and remote do not inherit it; `start_run` sets its own value after the removal (the removal runs before the set in vr-term). Comment at ai/mod.rs (`Only a native leader's own snapshot`) now says that. Test: `ai::spawn::tests::path_and_env_are_cleaned` lists `VR_TEAM_OVERRIDES` and not `VR_TEAM_OVERRIDES_X`.

Red proof (items 2, 3, 4 together; copies in fix1/*.orig, Edit to mutate, run, cp back, cmp identical for all three files): with the bound and `checked_add` replaced by `wrapping_add`, the filter entry removed and the re-prepare removed, `path_and_env_are_cleaned` (spawn.rs:581), `a_hand_added_huge_entry_number_is_harmless` (mon_override_tests.rs:462) and `a_refused_native_grant_leaves_the_prose_leader_its_settings` (usage_leader_tests.rs:291) FAILED (red.log). Restored.

Gate:
- `cargo fmt --all --check`: first run one hunk in mon_override_tests.rs, fixed by Edit, re-check clean.
- `cargo clippy -p vr-ide --all-targets -- -D warnings`: exit 0 (clippy.log).
- `cargo test -p vr-ide --lib`: `ok. 2758 passed; 0 failed; 15 ignored` (lib.log).
- `--test remote_guard` 15 passed, `--test hook_roots` 9 passed, `--test no_vr_team` 2 passed, 0 failed (integ.log).
- `git diff -U0 | grep -nE '\|\| true|&& false'`: no match; same grep over mon_override.rs, mon_override_tests.rs, usage_leader_tests.rs: no match.
- Nothing left running; target-m7b kept (D125).

## Rule compliance
Rule texts are quoted from the plan, brief and review as I had them; the ID is the key.

| ID | Rule (quoted) | Result | Evidence |
|---|---|---|---|
| AC-M12 | "User-approved team rules (vr-ide overrides). They rank below user-rules.md, the guard and the SKILL safety rules and never lift one." (HEADER, word for word) | pass | `the_header_is_the_ranking_text_of_ac_m12`; the flag, `VR_TEAM_OVERRIDES` and `Read(<snapshot>)` only for a native leader (`a_native_leader_gets_the_ranking_header_and_the_snapshot_in_argv_env_and_settings`, `a_prose_leader_gets_no_overrides_env_allow_or_argv`); index gate and "hash not in index" in `the_snapshot_keeps_only_entries_whose_hash_is_in_the_index_and_reports_the_rest`; gate red proofs R1-R3 and fix-round red proof; lib 2758 passed |
| SEC-M7 | a hand-added or hand-edited override entry never reaches the leader (kept only when number and SHA-256 of its exact text match an index line) | pass | same index-gate test; `a_hand_added_huge_entry_number_is_harmless` (a hand edit no longer breaks the index); 0400 snapshot, no-follow opens, 0700 folders (`a_symlink_is_refused_and_never_followed`, `a_folder_others_can_write_is_refused`); `leader_settings_allow_and_deny_exactly` (deny Edit and Write under `<state>/team/**`) |
| SEC-M9 | the override store and the leader grant never reach `.claude/settings*`, `~/.claude`, hooks or permissions of the user | pass | `the_module_never_names_a_settings_or_hooks_path`; usage.rs writes only vr-ide's own `--settings` file; this round adds no such path (diff: mon_override.rs, ai/mod.rs, ai/spawn.rs, ai/usage.rs, tests) |
| USER-13 | vr-ide code is the primary decision maker: every decision code can make deterministically is made by code, not left to the model or the user | pass | gating, delivery through argv/env, fail-closed refusal, numbering, overflow refusal, and now the prose fallback and the env stripping are all code; the model only reads the text |
| D125 | target dir kept until merge; no account store, `~/.claude` or `~/.ssh` read | pass | `target-m7b` used; no read or listing of those places (run-heavy.sh only) |
| BASE | contracts followed, input validated at the boundary, reuse recorded, real passing output seen, no disabled tests | pass | BASE-9: heading number bounded, `checked_add`; BASE-2: no contract changed (deny list and allow list unchanged); BASE-16: reuses `sha256_hex`, `usage_files`, `internal_vars`; passing output in fix1/*.log |
| COST | heavy commands through run-heavy.sh, related tests then the mapped guards, nothing left running | pass | every cargo run through run-heavy.sh; one stopped queued job (TaskStop) and no other background task alive; targeted red run, then lib and three guard tests once |

## QC adoption and merge check
Base: team/m7b at 945d1d7 with master (DC3) merged; master has since moved to 68921d7 (FL8, touches ai/usage.rs and ai/mod.rs), not merged here. Changes are unstaged.

Adopted QC's 3 tests, `#[ignore]` and the `qc_m7b_` prefix dropped, every assertion kept, no call needed adapting:
- crates/vr-ide/src/orch/mon_override_tests.rs: `store_files_index_and_snapshot`, `cap_boundary_leaves_files_unchanged` (two lines wrapped by hand to satisfy rustfmt).
- crates/vr-ide/src/ai/usage_leader_tests.rs: `removed_entry_leaves_the_next_native_start`.

Merge check (logs in .ai-dev-team/workspace/qa-artifacts/M7b/merge/):
- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (clippy.log).
- `cargo test -p vr-ide --lib` (lib.log): 2794 passed, 2 failed, 15 ignored. The failures are in DC3 cleanup code this task does not touch: `cleanup::cat::docker::tests::a_process_left_holding_the_output_pipe_does_not_hold_the_scan` and `cleanup::tests::a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` (timing, run beside three other heavy jobs). Rerun alone (rerun.log): both pass, with the 3 adopted tests: 5 passed, 0 failed.
- `--test hook_roots` 9 passed, `--test no_vr_team` 2 passed, `--test remote_guard` ok (int.log).
- `git diff -U0 master...HEAD | grep -nE '\|\| true|&& false'`: no match (diff.txt, grep run on the file).
- changed.txt saved. It lists the committed diff only, so it does not include the two test files edited here.
Nothing left running.
