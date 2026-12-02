# M1 — Monitor model and store (developer notes)

Worktree: .claude/worktrees/m1 (branch team/m1). Target dir: target-m1 (inside the worktree, deleted at the end).

## Progress
- 2026-11-30 07:43 read: plan-p3 rev 2 (M1 row, Architecture mon_model/mon_store, AC-M1/M9/M15), threat model SEC-M10/SEC-M12, D114, USER-13, BASE §3.
- 07:47 tests first: mon_model.rs (types + 5 tests, logic bodies `todo!()`), mon_store.rs (API + 12 tests, bodies `todo!()`), 8 stubs, `pub mod mon_*` lines in orch/mod.rs. Red run started.
- red: `cargo test -p vr-ide --lib -- orch::mon_store orch::mon_model` → `test result: FAILED. 1 passed; 16 failed` (every failure a `todo!()` panic; `wire_names_match_the_plan` passed red because it checks serde derive attributes, which are the declaration itself).
- code: mon_model logic (LineId parse/Display, DigestLine::render, Finding::within_caps, ProposalState::at_start); mon_store (repo_key, open chain with no-follow/owner/mode checks, flock, revision check, corrupt aside, temp+rename 0600, approvals reset at open). place_audit_tests.rs: `orch/mon_store.rs` added to LOCAL_STATE (needed by the audit; outside the row's file list, see Scope).
- green: `-- orch::mon_store orch::mon_model place_audit` → `test result: ok. 36 passed; 0 failed`.
- fmt: `cargo fmt --check` showed diffs only in my two files; `rustfmt --edition 2024` on those two files only (BASE-38); recheck clean.
- clippy: `cargo clippy -p vr-ide --all-targets -- -D warnings` → `Finished dev profile … in 1m 46s`, exit 0.
- lib: `cargo test -p vr-ide --lib` → `test result: ok. 2142 passed; 0 failed; 13 ignored`.

- remote_guard: `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed` (117.85s).
- BLOCKED-STEP: delete `.claude/worktrees/m1/target-m1` — `rm -rf` denied by the permission system; left for the leader (untracked, not to be committed).

## Files
- `crates/vr-ide/src/orch/mod.rs` (10 `pub mod mon_*` lines)
- `crates/vr-ide/src/orch/mon_model.rs` (types + 5 tests)
- `crates/vr-ide/src/orch/mon_store.rs` (store + 12 tests)
- stubs (doc comment only, owner row named): `mon_collect` (M2), `mon_detect`/`mon_digest` (M3), `mon_validate` (M4), `mon_run` (M6a), `mon_apply` (M7a), `mon_task` (M7c), `mon_override` (M7b)
- `crates/vr-ide/src/place_audit_tests.rs`: one LOCAL_STATE line (scope deviation: the source audit refuses every unmarked `rustix::fs`/`canonicalize` line, and mon_store is vr-ide state like orch/store.rs)

## Design notes for later rows
- `MonitorStore::open(state, repo, store::Access)`: the writer is the instance holding the repo's `OrchestratorLock` (`Access::Owner`); a viewer (`Access::ReadOnly`) never creates, moves or writes anything. Every write checks `lock.held()` under the store flock (`Released`).
- The store cannot check that the lock belongs to *this* repo (OrchestratorLock's `team_id` is private to store.rs, outside M1's files); the runtime passes the lock it holds for the repo it opens. Follow-up for M6b if wanted: a `pub fn is_for(&self, repo)` on OrchestratorLock.
- Approvals reset (`approved`/`applying` → `waiting`) happens at open only (owner writes it back with a revision bump), not on every update read, so M7a's `applying` survives its own updates during a run.
- `update` does not validate caps on write; mon_validate (M4) is the gate before anything is stored. A file holding a finding over its cap is set aside at the next open as not written by vr-ide.
- `Cursor { sources: BTreeMap<String, u64> }` is a generic per-source offset map for M2/M6a.
- local.md `monitor:` line: no native code reads it (nothing to ignore in M1).

## Reuse
| Need | Looked in | Result |
|---|---|---|
| no-follow store with flock, revision, corrupt aside | orch/store.rs | pattern reused (same steps); not callable directly (bound to `.vr-team/workspace`, private helpers) — new in mon_store |
| SHA-256 hex | orch/board_md.rs `sha256_hex` | reused |
| euid | orch/peer.rs `euid` | reused |
| writer identity | orch/store.rs `Access`, `OrchestratorLock` | reused |
| 0700 owner dir check | orch/mcp.rs `check_run_dir` | pattern only (path-based, McpError); new fd-based `open_dir` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | row files + one LOCAL_STATE line in place_audit_tests.rs (reason above) |
| BASE-2 | pass | types per plan Architecture `mon_model.rs`; store path/modes per `mon_store.rs` |
| BASE-3 | pass | red run 16/17 failed on `todo!()`; wire_names is a declaration check (see progress) |
| BASE-4 | pass | outputs quoted in Progress |
| BASE-5 | pass | every cargo test/clippy run through run-heavy.sh |
| BASE-6 | pass | English, comments say why |
| BASE-10 | pass | targeted tests + the lib run the brief asked for |
| BASE-11 | pass | no stash/checkout/reset; worktree only |
| BASE-14 | pass | heavy runs as background tasks, no wait loop |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | this file from 07:43 |
| BASE-24 | pass | no git index command run |
| BASE-25 | pass | fmt check, clippy, place_audit, remote_guard as the brief names |
| BASE-38 | pass | rustfmt on my two files only |
| BASE-54 | pass | target dir `target-m1` in the worktree only; its delete was denied (BLOCKED-STEP above), left for the leader |
| BASE-55 | pass | approval reset, owner/mode/link refusals, revision check all in code; nothing asks a model |
| AC-M1 | pass | `the_toggle_persists_across_opens_and_a_viewer_cannot_change_it`, `nothing_is_created_under_the_repo` (command/view/board header are M8) |
| AC-M9 | pass | `a_hand_edited_approved_or_applying_state_loads_as_waiting`, `approved_and_applying_go_back_to_waiting_at_start` |
| AC-M15 | pass | `a_full_state_round_trips_with_private_modes` (state from the store on reopen) |
| SEC-M10 | pass | store in `<state>`, viewer `ReadOnly` refused (toggle test), `a_viewer_never_creates_the_store`; remote refusal is per entry point (M8) |
| SEC-M12 | pass | `symlinked_folders_and_files_are_refused_and_their_targets_untouched`, `foreign_owned_folders_and_files_and_open_modes_are_refused`, `a_stale_revision_is_refused_and_the_handle_refreshed`, `a_corrupt_or_unknown_schema_file_is_set_aside_with_one_notice`, `a_finding_over_its_cap_on_disk_is_set_aside`, `a_released_lock_writes_nothing_more` |
| USER-13 | pass | as BASE-55 |

n-a: BASE-7 (no commit; leader commits) · BASE-8 (no dependency change) · BASE-9 (no network entry point; input = own state file, validated by decode) · BASE-12, BASE-13, BASE-17, BASE-21, BASE-22, BASE-27, BASE-29..31, BASE-33, BASE-36, BASE-39..44 (no external system, secret, schema DB, container, UI or account) · BASE-15 (no process stopped) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-23 (one entry path: the store API) · BASE-26 (no rewrite) · BASE-28 (own code) · BASE-32 (D114 kept: approval in memory only) · BASE-34 (no blocked step) · BASE-35 (USER-13 above; no screens) · BASE-37 (no runtime defect) · BASE-45 (criteria from the spec) · BASE-46 (no runtime evidence) · BASE-47 (no fixed value) · BASE-48 (no machine state) · BASE-49 (no program usage probed) · BASE-50, BASE-51 (not a verifier; red proof by writing tests before the code) · BASE-52 (no request closed) · BASE-53 (no outside value with a reset) · COST (heavy runs through run-heavy.sh, scoped tests, no polling)
