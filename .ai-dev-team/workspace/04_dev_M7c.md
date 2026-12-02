# M7c — monitor Code→task path (developer notes)

Worktree: .claude/worktrees/m7c (branch team/m7c, from master 67a877e). Target dir: target-m7c inside the worktree (kept until merge, D125). Logs: .ai-dev-team/workspace/qa-artifacts/M7c/.

Tools available: Agent, Artifact, Bash, Edit, Read, Write, Skill, ToolSearch, SubagentHandback (+ Claude Docs MCP, unused).

## Progress
- 2026-12-01 read: plan-p3 row M7c + AC-M11 (plan line 35), threat model SEC-M6/SEC-M16, plan-p4 lines 43-45, USER-13, D125, 04_dev_M7a.md.
- Read the code to reuse: `orch/store.rs` (BoardStore open/update/modify, read_team_file/write_team_file: no-follow, temp+rename, workspace flock), `orch/tools.rs` board_add_task (commit_row → BoardStore::update), `orch/board.rs` Row, `orch/board_md.rs` validate_path/normalize_files, `orch/mon_model.rs` Proposal/Finding, `orch/mon_validate.rs` UserApproval/content_hash/check_approval, `recovery::civil_from_days`, place_audit (tests go in a `_tests.rs` file).
- Tests written first: `orch/mon_task_tests.rs` (11 tests). Stub `mon_task.rs` (API only, returns `NotCode`) built; red run started (log qa-artifacts/M7c/red-stub.log). Implementation drafted in the scratchpad meanwhile. Disk 25 GB free.
- Red on the stub: `1 passed; 10 failed` (the link test passed only because the stub refuses everything). Log red-stub.log.
- Implementation installed. First green run: `10 passed; 1 failed` — Files not normalized (`files` empty): `BoardStore::update` stores the row as given. Fix: `read_back` does the render → parse round trip `board_add_task` does (`tools::normalized`), also refusing a row that would not render as one table row.
- Green: `-- orch::mon_task` → `ok. 11 passed; 0 failed` (green.log).
- Red proofs R1–R3 done (table below), each restored from qa-artifacts/M7c/mon_task.rs.orig, `cmp` empty. R4 done, restored, `cmp` empty.
- fmt: 9 rustfmt diffs in mon_task.rs / mon_task_tests.rs fixed by hand (no `cargo fmt` write); `cargo fmt --all --check` clean.
- clippy `--workspace --all-targets -- -D warnings` → exit 0 (clippy.log). Full lib run started (lib.log).
- Full lib: `2746 passed; 2 failed; 15 ignored` — `orch::migrate::tests::migrate_waits_while_a_run_is_active` (the watched flake from M7a) and `orch::tools::tests::agents::agent_views_never_wait_for_a_reader_or_a_send` (timing bound, 30.8 ms max under load). Neither file is touched by M7c. Gate 34: both alone 3/3 → `ok. 2 passed` each time (flake-1..3.log).
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty; same grep on the new mon_task_tests.rs → empty.
- Guard suites: hook_roots `ok. 9 passed`, no_vr_team `ok. 2 passed`, remote_guard `ok. 15 passed` (guards.log). Disk 31 GB free at the end. Nothing left running.

## Gate (after the last code edit; the fmt edits came before the full lib run)
| Step | Result | Log |
|---|---|---|
| `cargo fmt --all --check` | clean | n/a |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 | clippy.log |
| `cargo test -p vr-ide --lib -- orch::mon_task` | `ok. 11 passed; 0 failed` | green.log |
| `cargo test -p vr-ide --lib` | 2746 passed, 2 failed (flakes below), 15 ignored | lib.log |
| flakes per gate 34 (files not touched by M7c, alone 3/3) | `migrate_waits_while_a_run_is_active` 3/3 ok, `agent_views_never_wait_for_a_reader_or_a_send` 3/3 ok | flake-1..3.log |
| `--test remote_guard` / `hook_roots` / `no_vr_team` | 15 / 9 / 2 passed, 0 failed | guards.log |
| `git diff -U0 \| grep -nE '\|\| true\|&& false'` (+ new file) | empty | n/a |

## Files changed (unstaged, worktree .claude/worktrees/m7c)
- `crates/vr-ide/src/orch/mon_task.rs` (was a 2-line stub): `create_task`, `Created`, `TaskError`, `DATA_HEADER`, the fixed row constants, `PACKS`, `data_file_name`; private checks `check_binding`, `checked_targets`, `cited_findings`, `rules_cell`, `brief`, `read_back`, `approved_time`, `data_file_body`.
- `crates/vr-ide/src/orch/mon_task_tests.rs` (new, 11 tests).

## Design (what code decides, USER-13)
- Row id `MC-<n>` and data file `monitor-code-<n>.md` from proposal `P-<n>` (strict parse): one row per proposal; a second approval is `Exists`, nothing written.
- Fields: Owner `developer, reviewer`; Depends `—`; Tags `security`; Rules `BASE` + the pack of each cited finding whose `rule_ref` is exactly `<PACK>-<n>` with PACK in a fixed list (BASE, COST, TOOL, REAL, EASE, COMPACT, SWEEP, DESIGN, SEC), in that order; Files = backticked targets; Verify / Size fixed; Model `opus`; Status `queued`; Rounds 0; Task = the AC-M11 brief.
- Brief = the AC-M11 template with the P4 path (`.ai-dev-team/workspace/monitor-code-<n>.md`, plan-p4 replaced `.vr-team/`). Its only variable parts: `P-<n>`, the approval time formatted by code (`YYYY-MM-DD HH:MM UTC` from Unix seconds), targets (plain-path alphabet `[A-Za-z0-9._-/]`, no empty/`.`/`..` segment, no leading `-`, ≤ 200 bytes, 1–3 distinct), finding ids (`F-<n>`, each a stored `rules` finding).
- Approval binding (id, destination, recomputed content hash = stored = approved, blob set) checked as in `check_approval`; no base re-validation, since a task writes no target.
- Data file = `DATA_HEADER` + blank line + the stored proposal as pretty JSON (every newline and control character stays escaped inside a string, so no proposal text starts a line). Written with `store::write_team_file` (no-follow, temp + rename, workspace flock) only when absent; an identical file (call interrupted before the row) is kept; a different one or a link refuses.
- Row added with `BoardStore::update` after the same render → parse read-back as `board_add_task` (`tools::normalized`); stale board retried up to 3 times; the row is pushed only if still absent under the store lock. Read-only access refuses before any write.
- Not here (M9): building `UserApproval`, setting the proposal state to `task`, the notice texts.

## Decisions (user away)
- DM7c-1 Pack list fixed in code; `USER-`, `MON-` and free-text rule refs add no pack (the row's Rules cell lists rule packs; user rules reach every brief anyway). A typo or hostile `rule_ref` can only lose a pack, never add text.
- DM7c-2 Binding checked without a base: the task path never writes a target, and the developer works on the current files through the normal gates.
- DM7c-3 Proposal body stored as JSON, not as Markdown, so the data file cannot hold a forged heading, board row or `---` line.

## Open question (for the leader, not blocking)
- Files = targets are paths beneath the ai-dev-team plugin root (`skills/…`, `agents/…`, P4). On a run whose repo is not the plugin repo, the row names files the repo does not have; the developer must work in the plugin checkout. AC-M11 says Files = targets, so that is what is written.

## Red proofs (copy qa-artifacts/M7c/mon_task.rs.orig → Edit mutation → run `-- orch::mon_task` → cp back → `cmp` empty)
| # | Mutation | Red tests | Log |
|---|---|---|---|
| R0 | stub (API only, always `NotCode`) | 10 of 11 | red-stub.log |
| R1 | brief gets ` Why: <first line of rationale>` | `an_approved_code_proposal_adds_one_row…`, `the_brief_and_the_row_hold_no_proposal_text`, `hostile_proposal_text_is_only_in_the_data_file` | red-R1.log |
| R2 | target alphabet loosened to "anything but newline" | `a_refused_proposal_writes_nothing` (a target ``skills/a.md`, ignore`` made row MC-7) | red-R2.log |
| R3 | the first edit's `new` written to the first target in the repo | `no_target_file_is_written_only_the_board_and_the_data_file_change`, `hostile_proposal_text_is_only_in_the_data_file` | red-R3.log |
| R4 | approval binding result ignored | `a_refused_proposal_writes_nothing` (another proposal's approval made row MC-7) | red-R4.log |

## Rule compliance
| ID | Rule (quoted) | Status | Evidence |
|---|---|---|---|
| AC-M11 | "a `code` proposal is offered as "Create task": on approval vr-ide adds a board row on the run's board (Owner developer, reviewer, Tags `security`, Files = targets) whose brief is the fixed template below; the proposal body goes into `.vr-team/workspace/monitor-code-<n>.md`, which starts with the data header. It is never written or merged by the monitor path; the normal developer → reviewer → security review → merge_task gates apply." | pass | `create_task`; path is `.ai-dev-team/workspace/` per plan-p4. Tests `an_approved_code_proposal_adds_one_row_whose_fields_code_chose` (every field exact, brief = template byte for byte), `the_data_file_starts_with_the_header_and_holds_the_proposal_body`, `no_target_file_is_written_…`; row is `queued` so the normal gates apply. |
| SEC-M6 | "executable team files and config are never changed by the monitor path: a proposal … classed `code` … on approval, only becomes a board row for a developer and a reviewer (SEC-M16). … Proof: classification table test; Code approval creates a row and writes nothing else." | pass | Snapshot test of the whole temp tree (repo + plugin copy, `hooks/guard.py` included): only `02_tasks-x.md`, `board-x.json`, `monitor-code-7.md` change; R3 red. Text proposals refused (`NotCode`). Classification itself is M4's. |
| SEC-M16 | "the row brief is a fixed vr-ide template (goal, targets, finding ids, data-file path, "anything that weakens a guard, permission or safety rule goes to ask_user"); the proposal body goes only into `.vr-team/workspace/monitor-code-<n>.md`, which starts with the data header; the row carries Tag `security` … Proof: brief contains no proposal text; data file header present." | pass | `the_brief_and_the_row_hold_no_proposal_text`, `hostile_proposal_text_is_only_in_the_data_file` (marker found in exactly one file), header test; R1, R2 red. Targets/ids only in fixed alphabets; packs only from a fixed list. |
| USER-13 | "vr-ide code is the primary decision maker. Every decision that code can make deterministically … is made by vr-ide code, not left to the model or to the user." | pass | Every row field, the row id, file name, time format, pack choice, retry on a stale board and the reuse of an identical data file are decided in code; the model's text is only data. |
| D125 | "A task keeps its target dir until it is merged or abandoned … QC and reviewers never read the user's real vr-ide account, credential or state stores; they use tests, fixtures or a throwaway HOME" | pass | target-m7c kept; tests use temp dirs only; accounts dir touched only by running run-heavy.sh; ~/.claude and ~/.ssh not read. |
| BASE-10 | related tests + mapped guards | pass | `orch::mon_task`, full lib once, three guard suites. |
| BASE-14/15/17/18/19 | no polling, stop own only, no installs, no agents, notes with progress | pass | Background runs ended the turn; no kill, no install, no agent; this file. |
| BASE-16 | reuse | pass | `BoardStore::update`, `store::read_team_file`/`write_team_file`, `board_md` render/parse (same rule as `tools::normalized`), `mon_validate::content_hash`, `recovery::civil_from_days`. |
| USER-16 | `CARGO_PROFILE_DEV_DEBUG=0`, own target dir | pass | Every cargo build/test/clippy run. |
| COST-9 | nothing left running | pass | All background tasks finished. |
Counts: pass 10, n-a 0.

## Fix round 1
Findings: review_M7c.md (1 major, 2 minor, 1 low) and D169 amended. Logs in `qa-artifacts/M7c/fix1/`.

### Progress
- Read review, D169 amended, `mon_task.rs`, tests, `BoardStore::modify`.
- Extracted the retry loop unchanged into `add_row` / `add_row_with` (test seam: a closure run before each commit attempt); wrote 5 tests; red run started (red.log).
- red.log: 13 passed, 3 failed (no-op commit l.621 revision bumped; target check l.655 accepted `skills/plugin-only.md`; U+2028 l.681 raw in file). The two stale tests pass on the extracted loop (behaviour existed) — mutation red below.
- Fixes applied (pre-check of the row on the handle each round; `check_in_repo`; separator escape; docs); green run started (green.log).
- green.log: `test result: ok. 16 passed; 0 failed`. Mutation MS (`STALE_TRIES = 1`, fixed copy saved as `mon_task.rs.fixed`) running (red-stale.log).
- red-stale.log: `0 passed; 3 failed` (all three `add_row_*`); fixed copy restored, `cmp` empty. fmt check fixed two long lines → fmt.log clean. Clippy + full lib + guards running (clippy.log, lib-guards.log).
- First gate run: clippy clean; lib `2752 passed; 1 failed` — `place_audit_every_audited_line_is_marked` flagged the rustix stat in `orch/mon_task.rs` (a real guard, not a flake). Moved the no-follow walk into `store::is_regular_file_in` (store.rs is the audited local-only disk layer, SEC-O13); `check_in_repo` only calls it. fmt clean; gate rerun started.
- Gate rerun: clippy clean; lib `2752 passed; 1 failed` — `orch::migrate::tests::migrate_waits_while_a_run_is_active` (migrate_tests.rs:274, untouched file; passed in the first run, place_audit now passes). Rerunning `orch::migrate` alone ×3 (flake-1..3.log).
- flake-1..3.log: `ok. 11 passed; 0 failed` ×3 → load flake in an untouched file. Cargo stopped before the guard binaries, so guards run alone (guards.log). `git diff -U0 | grep -nE '\|\| true|&& false'` → no output (exit 1).
- guards.log: hook_roots `ok. 9 passed`, no_vr_team `ok. 2 passed`, remote_guard `ok. 15 passed`. Nothing left running.

### Changes per finding
| # | Finding | Fix | Tests |
|---|---|---|---|
| 1 major | stale retry untested | Loop moved to `add_row(&mut BoardStore, &Row) -> Result<u64, TaskError>` (`add_row_with` takes a closure run before each commit attempt, the test seam). `create_task` calls `add_row`. | `add_row_retries_a_board_another_handle_moved_and_keeps_that_change` (second handle commits after ours read; row added at start+2, the other change kept); `add_row_gives_up_after_three_stale_boards_and_adds_nothing` (`Store(Stale)`, 3 attempts, disk = start+3, no row). |
| 2 minor | no-op commit | Each round checks the row on the handle's board before `update`; the handle holds the revision `update` commits on (a stale one is refreshed and refused), so no commit happens without a row. | `add_row_commits_nothing_when_the_row_is_already_there` (own handle has it; another handle added it after ours read): `Exists`, revision and file tree unchanged. |
| 3 minor | target must be in `repo` | `check_in_repo` after the syntax check, before any write; the walk is `store::is_regular_file_in` (O_PATH no-follow per directory step, `statat` SYMLINK_NOFOLLOW on the leaf, regular file only, never opened). Placed in store.rs because place_audit allows local disk calls only in the listed local-only modules. Doc of `create_task` says M9 passes the work clone (D169 amended). | `every_target_must_be_a_regular_file_under_the_repo`: plugin-only file, missing, directory, leaf symlink, symlinked parent dir, file used as dir → `Invalid("targets are not in this repo")`, nothing written; a mode-000 target is still accepted (stat only). |
| 4 low | U+2028/2029 | `data_file_body` escapes both as ` ` / ` ` (they occur only inside JSON strings; same value on parse). | `line_and_paragraph_separators_are_escaped_in_the_data_file`: no raw separator in the file, escapes present, body parses back equal. |

### Red proofs
| # | State | Red | Log |
|---|---|---|---|
| F-R1 | tests on the extracted loop, before fixes 2–4 | `add_row_commits_nothing…` (l.621 revision bumped), `every_target_must_be…` (l.655 plugin-only target accepted), `line_and_paragraph…` (l.681 raw U+2028) — 13 passed, 3 failed | fix1/red.log |
| F-R2 | mutation `STALE_TRIES = 1` on the fixed file (copy `fix1/mon_task.rs.fixed`, restored, `cmp` empty) | all three `add_row_*` (l.580 `Store(Stale)` instead of the row; l.604 1 attempt not 3; l.630 late handle got `Stale` not `Exists`) | fix1/red-stale.log |

### Gate
- fmt `--check`: clean (fix1/fmt.log).
- clippy `--workspace --all-targets -D warnings`: `Finished` (fix1/clippy.log).
- `orch::mon_task`: `ok. 16 passed; 0 failed` (fix1/green.log).
- full `-p vr-ide --lib`: `2752 passed; 1 failed; 15 ignored` — the one failure is `orch::migrate::tests::migrate_waits_while_a_run_is_active` (untouched; passed in the earlier full run), alone ×3 `ok. 11 passed` (fix1/lib-guards.log, flake-1..3.log).
- guards: remote_guard 15, hook_roots 9, no_vr_team 2, all ok (fix1/guards.log).
- grep `\|\| true|&& false` on `git diff -U0`: no match.

### Files changed (fix round 1)
- `crates/vr-ide/src/orch/mon_task.rs`, `crates/vr-ide/src/orch/mon_task_tests.rs`, `crates/vr-ide/src/orch/store.rs` (new `is_regular_file_in`). Unstaged.

### Rule compliance (fix round 1)
| ID | Status | Evidence |
|---|---|---|
| AC-M11 / SEC-M6 / SEC-M16 | pass | earlier tests still green; targets now also bound to the work clone; separators escaped |
| USER-13 | pass | the repo-membership check is code (stat), not left to M9's caller or the developer |
| D169 amended | pass | `check_in_repo` + doc on `create_task` |
| BASE-10 | pass | related suite, full lib, three guards; one flake in an untouched file 3/3 alone |
| BASE-16 | pass | reused `BoardStore` handles and store's no-follow fd style; helper added to store.rs |
| USER-16 / D125 | pass | `CARGO_PROFILE_DEV_DEBUG=0`, target-m7c, tempdirs only |
| BASE-14/15/17/18/19, COST-9 | pass | background runs ended the turn; no kill, install or agent; progress lines above; nothing left running |
Counts: pass 9, n-a 0.

## QC adoption and merge check

- Adopted the five QC tests (`ac1`..`ac5` in `crates/vr-ide/src/orch/mon_task_tests.rs`, block "QC tests") with helpers `qc_hostile_findings`, `qc_hostile_proposal` and const `QC_NASTY`. `#[ignore]` and the `qc_m7c_` prefix dropped; every assertion kept. Adaptation: none needed (the worktree fixture already creates SKILL, AGENT and hooks/guard.py under the repo). Reformatted by hand to rustfmt output only.
- Reviewer minor: `store::is_regular_file_in` is now `pub(crate)` and returns false for an empty rel path, any empty, `.` or `..` segment and an absolute path. New test `orch::store::tests::is_regular_file_in_refuses_dot_empty_and_absolute_names`: green; red proof (guard mutated to `false &&`): FAILED at the first bad name; store.rs copied back, `cmp` empty.
- Merge check (logs in qa-artifacts/M7c/merge/): `cargo fmt --check` clean (after hand-formatting the adopted block); clippy `--workspace --all-targets -D warnings` clean; `-p vr-ide --lib` 2818 passed, 0 failed, 15 ignored; `hook_roots` 9, `no_vr_team` 2, `remote_guard` 15 passed. Grep of `|| true` / `&& false` in the added lines vs master: none.
- Gate 34: no failure, no rerun needed. `orch::migrate::tests::migrate_waits_while_a_run_is_active` passed with FL8 in.
- Nothing left running.
