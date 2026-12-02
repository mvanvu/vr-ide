# Review S12: delete the process fence from the library crates

Verdict: **APPROVED** (code + security). Findings: 2 minor, 0 major, 0 blocker; security: none at medium or above.
Diff: `git -C .claude/worktrees/s12 diff 3d24fe4..5b1f5c6` (HEAD 5b1f5c6, 30 files).

## Answers to the brief's questions
- **Can a library entry point now touch the LOCAL disk for a server place?** No new path. Since S10a vr-ide arms the fence nowhere (`place_tests.rs:308` asserts `!fence::armed()`), so every removed `fence::check*` was already a no-op (`ARMED` false → `Ok(())`) in production. The removal changes no production behaviour. The guard is in the types, and the ported tests exercise it: `Backing::External` (`document.rs:511` `local()` runs first in save/save_as/save_as_seen/reload/disk_version), `PlaceFs` own-place refusal (file ops, children, is_dir, docs, watches), vr-git `Options::exec` routing (`exec.rs:105/112`; `probe_local`/`canonicalize_local` are reached only when `exec` is `None`), and vr-term `attach` versus `spawn_with`. The raw `&Path` library APIs (`ops::*`, `Tree`, `Watcher`, `DiskVersion::of_path`, `search_roots`, `LocalRunner`, `Terminal::spawn_with`) stay local-only, as they always were when unarmed. Their vr-ide callers are covered by `place_audit_tests` (S13a extends PATTERNS).
- **Is every removed check replaced?** Yes. The `..` refusal and the root strip_prefix in `tree.rs:98-113` are kept. Root containment in `replace.rs` is kept at plan time (`:156-168`, canonical path inside a canonical root) and at apply time (`:296-299`, re-canonicalized and `starts_with(p.root)`). The red proof d_search shows the apply check is tested.
- **Are the ported tests real?** vr-core, vr-fs and vr-git are: each one uses a local twin that is snapshotted (mtime and content) and calls the server path through the real typed entry point. In vr-git, the server path `shared/../repo` also exists locally (the local repo, branch `main`), and the test asserts `srv`, 0 shim spawns and an unchanged twin. vr-term's attach case is weak (minor 1 below).
- **vr-git `..`: "no repo" → "resolves on the server".** This is the intended semantics, not a lost guard. The fence's `..` refusal existed only because a `..` path could leave a lexical prefix on the local disk. A server path goes to that server's exec unchanged and never reaches the local disk (0 local spawns, twin unchanged). Root confinement on the server is vr-server's own concern.
- **`TermError::Fenced` removal.** No reference is left in the workspace (grep). The workspace clippy run in the notes compiled vr-ide.
- **remote_guard (D176 (2)).** Only the two named tests are edited. The library write is now caught by the harness decoy snapshot (`alarm: local decoy created …/x.txt`, `t.txt`, `late-lib.txt`, `slow.txt`). No alarm was dropped and no `#[ignore]` was added.

## Tests run (targeted, `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/S12/target`, through run-heavy.sh)
| Run | Result |
|---|---|
| vr-core `--test place` | 6 passed |
| vr-fs `--test place` | 13 passed |
| vr-fs `--lib placefs_mismatch_trap` | 1 passed |
| vr-git `--test place` | 3 passed |
| vr-search `--test racing_writer` (incl. `root_containment` ×3) | 5 passed |
| vr-term `--test place` | 2 passed |
| vr-ide `--test remote_guard -- --exact remote_guard_alarms_catch_local_writes_spawns_and_children remote_guard_reports_late_effects_of_a_step` | 2 passed (60.19 s) |

## Findings
[minor] crates/vr-term/tests/place.rs:95-130 — the attach port cannot fail on a server-path regression
Scenario: `Terminal::attach` takes no path, so nothing in vr-term could ever touch the decoy. The test stays green whatever vr-term does with a cwd, and the `link` symlink it creates (:99) is never used. The four ported cwd-refusal cases rest entirely on the vr-ide tests `remote_terminal_spawn_cwd_per_place` and `remote_terminal_new_terminal_in_ssh_place_starts_on_server` (both exist). Red proof e_term covers only the local missing-cwd case.
Fix: drop the unused `link`, and say in the test's doc comment that the per-place cwd guarantee is proved in vr-ide (S13a `spawn_cwd_per_place`). Alternatively, assert that `AttachOptions` carries no path field (the construction above already shows it).

[minor] crates/vr-ide/tests/remote_guard.rs:674, :148-160; crates/vr-ide/src/{app.rs:980, place_jobs.rs:555, commands/explorer.rs:369,471} — S13a carry-over: detectors and markers that now check nothing
Scenario: `assert!(fence::armed())` is now always true. The panic hook that records "fence violation:" can no longer fire. The four `// place: fenced` markers name a mechanism that refuses nothing. The harness no longer detects a local READ that does not reach the screen (the snapshot sees only writes). This is the known SEC-S9 gap (plan line 125, blocker for the master merge), which S13a closes with the PlaceFs mismatch trap.
Fix: in S13a, delete the shim, rename the markers to `local`/`guarded`, and arm `PlaceFs::set_mismatch_trap(true)` in the harness, as the plan states. Nothing to change in S12.

## Deleted tests → coverage
| Deleted file | Covered by |
|---|---|
| crates/vr-core/tests/fence.rs | vr-core tests/place.rs (6 tests), vr-fs tests/place.rs `placefs_server_ats_*` (watch cases), vr-fs `placefs_mismatch_trap_panics_on_a_foreign_path_and_document`; unit `permitted` cases → vr-core place.rs `local_path_only_for_the_local_place` (notes table verified) |
| crates/vr-fs/tests/fence.rs | vr-fs tests/place.rs: 4 new tests + the extended trap unit test (place.rs:707-723) |
| crates/vr-git/tests/fence.rs | vr-git tests/place.rs (3 tests); trap panic half → vr-ide `remote_git_tests::git_scopes_to_active_place` (exists) |
| crates/vr-search/tests/fence.rs | racing_writer.rs `root_containment` (3 tests); place half → `remote_search_tests::{remote_search_ssh_active_finds_only_server_and_opens_server_file, remote_search_replace_on_server_results_refused_once_writes_nothing}`, `place_tests::local_only_refused_when_ssh_active` (all exist) |
| crates/vr-term/tests/fence.rs | vr-term tests/place.rs (2 tests; see minor 1); vr-ide `remote_terminal_tests::{remote_terminal_spawn_cwd_per_place, remote_terminal_new_terminal_in_ssh_place_starts_on_server}` (exist) |
| fence.rs unit tests (`permitted`) | the behaviour no longer exists (no allow-list); the place split is covered by vr-core place.rs |

## Files read
| File | Status |
|---|---|
| Cargo.lock | read (2 lines: vr-core edge removed from vr-git and vr-term) |
| crates/vr-core/src/document.rs | read |
| crates/vr-core/src/fence.rs | read |
| crates/vr-core/src/lib.rs | read |
| crates/vr-core/src/safe_replace.rs | read |
| crates/vr-core/src/watch.rs | read |
| crates/vr-core/tests/fence.rs | read (deleted; test list compared) |
| crates/vr-core/tests/place.rs | read |
| crates/vr-fs/src/file_index.rs | read |
| crates/vr-fs/src/ops.rs | read |
| crates/vr-fs/src/place.rs | read |
| crates/vr-fs/src/tree.rs | read |
| crates/vr-fs/tests/fence.rs | read (deleted; test list compared) |
| crates/vr-fs/tests/place.rs | read |
| crates/vr-git/Cargo.toml | read |
| crates/vr-git/src/cmd.rs | read |
| crates/vr-git/src/exec.rs | read |
| crates/vr-git/src/repo.rs | read |
| crates/vr-git/tests/fence.rs | read (deleted; test list compared) |
| crates/vr-git/tests/place.rs | read |
| crates/vr-ide/tests/remote_guard.rs | read |
| crates/vr-search/src/project.rs | read |
| crates/vr-search/src/replace.rs | read |
| crates/vr-search/tests/fence.rs | read (deleted; test list compared) |
| crates/vr-search/tests/racing_writer.rs | read |
| crates/vr-term/Cargo.toml | read |
| crates/vr-term/src/terminal.rs | read |
| crates/vr-term/src/types.rs | read |
| crates/vr-term/tests/fence.rs | read (deleted; test list compared) |
| crates/vr-term/tests/place.rs | read |

## Rule check S12
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff = the plan row's files + repo.rs comment + Cargo.toml/lock (D176 (3)) + the two remote_guard tests (D176 (2)) |
| BASE-2 | pass | public API change limited to the planned `TermError::Fenced` removal (plan §1 line 51); no remaining user (grep) |
| BASE-6 | pass | English comments; they explain the per-place guard, no bug history |
| BASE-7 | pass | commit messages 9b30ef9/5b1f5c6 are imperative English with no AI trailer |
| BASE-8 | pass | only dependencies removed (vr-core from vr-git/vr-term); no new dependency, so no audit needed |
| BASE-9 | pass | the typed place guards and the replace root containment remain; no new input path (security checklist: path traversal re-checked in tree.rs/replace.rs) |
| BASE-12 | pass | nothing written outside the repo except qa-artifacts |
| BASE-16 | pass | tests reuse `common::Fixture`, `unsupported_op/doc`, `Spy`, and harness `alarm()` |
| BASE-20 | pass | `grep fence` over library src: only a comment in vr-fs place.rs; vr-ide call sites kept through the shim (D176 (1)) |
| BASE-21 | pass | no secrets in the notes or logs |
| BASE-22 | pass | test names and helpers follow neighbouring files (`twin`, `snapshot`, `to_shared`) |
| BASE-25 | pass | guard2.log in the notes: fmt + clippy exit 0 |
| BASE-32 | pass | D173 (targeted tests only), D176 (1)(2)(3) all honoured |
| BASE-35 | pass | USER-13: no decision moved to the model; library-only refactor |
| BASE-36 | pass | no feature added |
| BASE-38 | pass | rustfmt run only on the changed test files (notes, Agent 2 step 1) |
| BASE-42 | pass | no change to test parallelism or timeouts |
| BASE-50 | pass | reviewer added or edited no file in the worktree (`git status` clean at 5b1f5c6) |
| BASE-23, 26, 27, 28, 30, 33, 37, 39, 44, 45, 46, 47, 48, 52, 53, 55 | n-o | not applicable: no UI, schema, rewrite, shared data, runtime defect or outside system in this library refactor |
| SEC-S1 | pass | place confusion: the typed guards are proved by the vr-core/vr-fs/vr-git place tests (re-run, green; red proofs a/b/c in the notes) |
| SEC-S6 | pass | library side: `spawn_with` refuses a missing cwd (e_term red proof); a server shell has no local path (attach); per-place choice in vr-ide tests |
| SEC-S9 | n-o | defence in depth (trap and sweep) is S13a's, before the master merge; see minor 2 |
