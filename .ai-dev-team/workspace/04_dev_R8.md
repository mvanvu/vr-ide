# R8 vr-fs: WorkspaceFs, WatchSet, Seen, LocalFs, conformance suite, fence checks in vr-fs and vr-search (+ D46 safe_replace, D47 watch_dirs)
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-acac31ed0a7b0fd3f (branch worktree-agent-acac31ed0a7b0fd3f).
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch (deferred: TaskStop, Monitor, ...), Artifact, Agent (not used, BASE-18), SubagentHandback.

## Progress
- worktree HEAD was b90dac5 (no R3 fence, no R1 crates) although the brief says "from current master"; clean tree, so `git merge --ff-only master` → 353efd1 (fast-forward of my own isolated branch, no commit, nothing staged). Task base = 353efd1.
- (context lost: run stopped by the leader on ENOSPC, disk freed to 59 GB, resumed.) ENOSPC check: every changed/new file reviewed — git diff of all 9 modified files reads whole and as intended; the 5 new files (`crates/vr-fs/src/{place,conformance}.rs`, `crates/vr-fs/tests/{place,fence}.rs`, `crates/vr-search/tests/fence.rs`) end at a closing brace, no NUL bytes, `git diff --check` clean; all compile and pass. No half-written file found. `target/debug/incremental` removed to free space; builds run with `CARGO_INCREMENTAL=0`.
- Fixed clippy `cloned_ref_to_slice_refs` (4x `&[x.clone()]` → `std::slice::from_ref(&x)`) in the two new fence tests; rustfmt on the files of this task.
- Added R8 entries to `.ai-dev-team/capabilities.md` (vr-fs section).

## Files changed
- vr-core (D46/D47): `crates/vr-core/src/safe_replace.rs` (`fence_both` in `replace_if_unchanged`, `create_if_absent`, `exchange_files`, `rename_noreplace`), `crates/vr-core/src/watch.rs` (`watch_dirs` checks the canonical path while armed), `crates/vr-core/tests/fence.rs` (+3 tests).
- vr-fs: `crates/vr-fs/src/place.rs` (new: `WorkspaceFs`, `WatchSet`, `Seen`, `SaveHow`, `PlaceKind`, `LocalFs` + unit tests running the conformance suite), `crates/vr-fs/src/conformance.rs` (new, feature `test-util`), `crates/vr-fs/src/lib.rs`, `crates/vr-fs/src/ops.rs` (`fenced` on every op), `crates/vr-fs/src/tree.rs` (`fenced_dir` in `children`), `crates/vr-fs/src/file_index.rs` (root check), `crates/vr-fs/tests/place.rs`, `crates/vr-fs/tests/fence.rs` (new).
- vr-search: `crates/vr-search/src/project.rs` (`open_regular` + root check), `crates/vr-search/src/replace.rs` (path and resolved target), `crates/vr-search/tests/fence.rs` (new).

## Commands (real output, trimmed)
- `cargo test -p vr-fs` → lib 70 passed / 1 ignored (incl. place:: + conformance on LocalFs); `--test fence` 7 passed; `--test place` 5 passed; `racing_writer` 2 passed.
- `cargo test -p vr-search --test fence` → 6 passed; `cargo test -p vr-search --lib project::` → 12 passed / 1 ignored.
- `cargo test -p vr-core --test fence` → 13 passed; `--lib document::` 68 passed / 1 ignored; `--lib safe_replace` 15 passed; `--lib watch` 21 passed.
- `cargo clippy -p vr-core -p vr-fs -p vr-search --all-targets --features vr-fs/test-util -- -D warnings` → Finished, no warnings.
- `cargo fmt -p vr-core -p vr-fs -p vr-search --check` → clean.

## Reuse
| Need | Reused | Note |
|---|---|---|
| doc open/save/check | vr-core `Document` byte API (R3) | LocalFs delegates only |
| listing / ops / watch | `Tree`, `ops`, `vr_core::Watcher` | LocalFs delegates only |
| fence | `vr_core::fence` (R3) | `check`, `armed`, trap mode in tests |
| racing writer | `vr_core::testutil` | unchanged |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R8 (fence on every local fs touch in vr-fs / vr-search) | pass | ops, tree, file_index, project, replace, safe_replace, watch_dirs + 3 fence test files |
| AC-R6 (change elsewhere shows ≤2 s) | pass | conformance `watch_*` cases, `PATIENCE` 2 s |
| AC-R7 (checked save / conflict) | pass | conformance `save_checked_*`, `overwrite_seen_*`, `save_as_seen_*` |
| AC-R17 (no local disk while remote) | pass | fence tests incl. trap mode + symlink-out cases |
| D46 / D47 | pass | vr-core/tests/fence.rs new tests |
| BASE-10 (related tests only) | pass | crate-scoped runs above |
| BASE-14/15 (no polling, stop own only) | pass | foreground runs only |
| BASE-16 (reuse) | pass | table above, capabilities updated |
| BASE-17/18 (no installs, no agents) | pass | — |
| BASE-19 (notes + progress) | pass | this file |
| COST-9 (nothing left running) | pass | no server/watcher/background task started |
| UI rules (REAL/EASE/SWEEP) | n-a | no screen change |
