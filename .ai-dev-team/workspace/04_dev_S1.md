# S1 Place types: PlaceId, At, LocalPath, PlaceFs, typed Document I/O, Workspace.place

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s1 (branch team/s1 at 0f139fc)

## Progress
- started; reading plan, rules, code
- read plan §1/§6, vr-fs place.rs, document.rs, workspace.rs; wrote vr-core/src/place.rs (At, LocalPath, PlaceId, doctests) and Document typed variants (open_local, save_as_local, save_as_seen_local, DiskVersion::of_local)
- added vr-fs PlaceFs/PlaceSave/PlaceNode/PlaceWatch + tests (place_fs module in vr-fs/tests/place.rs)
- Workspace.place / RootId{place,n} / Root::at,local + workspace_tests test; building
- started cargo test -p vr-core -p vr-fs (background)
- vr-core + vr-fs tests green (174+17 core, 76+8+9+2 fs, 7 doctests incl. 6 compile_fail)
- red proofs (BASE-51, copies in qa-artifacts/S1/*.pre-mutation, restored with cp, cmp identical): (a) At gets AsRef/Deref/Into, LocalPath field pub + From<PathBuf>, open_local takes impl AsRef<Path> → all 6 compile_fail doctests FAILED; (b) own() ignores the place → placefs_refuses_foreign_at and placefs_mismatch_trap_panics FAILED; (c) backing check dropped → placefs_refuses_a_document_of_another_place FAILED
- running vr-ide related tests (background)
- vr-ide related + remote_guard green; clippy flagged `NodeKind.clone()` (Copy) in vr-fs/tests/place.rs → fixed; guard green
- capabilities.md updated; target-s1 cleaned (cargo clean 7.0 GiB, folder removed)

## Files changed (worktree team/s1)
- crates/vr-core/src/place.rs (new): `PlaceId`, `At`, `LocalPath`, sanitized `At::display`, 6 compile_fail doctests + 1 positive doctest, 4 unit tests
- crates/vr-core/src/lib.rs: `pub mod place`, re-export `At, LocalPath, PlaceId`
- crates/vr-core/src/document.rs: typed variants beside the old ones — `Document::open_local(&LocalPath,..)`, `save_as_local`, `save_as_seen_local`, `DiskVersion::of_local`; old `&Path` API and callers untouched
- crates/vr-fs/src/place.rs: `PlaceFs`, `PlaceSave`, `PlaceNode`, `PlaceWatch`, `set_mismatch_trap`
- crates/vr-fs/src/lib.rs: re-exports (incl. vr_core::place types)
- crates/vr-fs/tests/place.rs: module `place_fs` — `placefs_refuses_foreign_at`, `placefs_refuses_a_document_of_another_place`, `placefs_own_at_reaches_its_place_and_comes_back_as_at`, `placefs_mismatch_trap_panics`
- crates/vr-ide/src/workspace.rs: `Workspace.place` (+ `empty_in`, `place()`), `RootId { place, n }` (+ `place()`), `Root::at()`, `Root::local()`
- crates/vr-ide/src/workspace_tests.rs: `roots_carry_the_place_of_their_workspace`

## Commands run (final code, CARGO_TARGET_DIR=target-s1, heavy ones via run-heavy.sh)
- `cargo test -p vr-core -p vr-fs`: vr-core unit 174 passed / 2 ignored; vr-core tests/fence 17 passed; vr-fs unit 76 passed / 1 ignored; vr-fs tests/fence 8; vr-fs tests/place 9 passed (4 new place_fs::*); racing_writer 2; Doc-tests vr_core: `place.rs - place (line 53) ... ok`, 6x `compile fail ... ok`
- after the clippy fix: `cargo test -p vr-fs --test place` → `test result: ok. 9 passed; 0 failed`
- `cargo test -p vr-ide --lib workspace` → `ok. 99 passed; 0 failed` (incl. workspace_tests::roots_carry_the_place_of_their_workspace)
- `cargo test -p vr-ide --lib place` → `ok. 139 passed; 0 failed` (place_tests, place_audit_tests unchanged and green)
- `cargo test -p vr-ide --test remote_guard` → `ok. 11 passed; 0 failed; finished in 143.03s`
- guard, as written: `cargo fmt --all --check` → exit 0 (no output); `cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile ...` exit 0 (first run: 1 error `clone on type NodeKind which implements Copy` in vr-fs/tests/place.rs, fixed, rerun clean)
- red proofs: see progress lines above (3 mutations, all turned the matching tests red; restored by cp, cmp identical)

## Deviations from the plan (with reason)
1. `PlaceFs::Remote(PlaceId, Arc<dyn WorkspaceFs>)` instead of `Remote(PlaceId, RemoteFs)`: vr-remote depends on vr-fs, so vr-fs cannot name `RemoteFs` (cycle). `RemoteFs` implements `WorkspaceFs`, so S10a wraps it as `Arc::new(remote_fs)`; behaviour is the same. A `Remote` entry carrying `PlaceId::LOCAL` accepts no path at all.
2. Typed Document variants are named `open_local` / `save_as_local` / `save_as_seen_local` / `DiskVersion::of_local` because the `&Path` names stay until S13b (same names cannot be overloaded). The compile_fail doctest "Document::open does not accept &Path" targets `open_local` for now; S13b, when it deletes the `&Path` versions, can rename the typed ones to `open`/`save_as`/... and update that doctest.
3. `LocalFs` methods still take `&Path` (via `WorkspaceFs`): changing them would change every vr-ide caller (S1 must be behaviour-neutral). `PlaceFs::Local` reaches `LocalFs` only through `At::on(LOCAL)`. Left for S12/S13b.
4. `PlaceFs::check_doc` returns `Result<DiskState, DocError>` (a foreign path must be refusable); `reload_doc`/`check_doc`/`save_doc(Checked|OverwriteSeen)` take the document's `At` and refuse when it is not the doc's own path or the `Backing` does not fit the place (LocalDisk on Local, External on Remote).
5. `set_mismatch_trap` is process-wide (static AtomicBool), so guard tests running workers on other threads are covered; the vr-fs tests serialize on a mutex around it.
6. `PlaceWatch` has watch/unwatch/watch_dir/unwatch_dir/own_writes; the `_dirs` batch variants were not added (no caller yet).

## Out-of-scope issues noticed
- none

## i18n keys
- none

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| place-typed file system | capabilities.md, vr-fs/src/place.rs | reused `WorkspaceFs` trait + `LocalFs`; `PlaceFs` only checks the place and delegates |
| remote file system variant | vr-remote/src/fs.rs (`RemoteFs: WorkspaceFs`) | held as `Arc<dyn WorkspaceFs>` (crate cycle, deviation 1) |
| sanitizing a path for display | `grep -rn 'fn sanit'` (vr-git sanitize_line, vr-ide ui/safe_text.rs) | none usable from vr-core (dependency direction); 10-line escape of control + bidi chars in place.rs |
| Document local I/O | document.rs open/save_as/save_as_seen/of_path | typed variants delegate to the existing functions |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the row's files changed (git status above); `Workspace` is the only vr-ide change, no caller routes through the new types |
| BASE-2 | pass | plan §1 types as written; deviations 1-6 explained above (1 forced by the crate graph) |
| BASE-3 | pass | tests added with the code, red proven by mutation (progress lines; copies in qa-artifacts/S1/*.pre-mutation) |
| BASE-4 | pass | real output quoted under Commands run |
| BASE-5 | pass | builds/test runs through run-heavy.sh; single-crate red runs direct |
| BASE-9 | pass | SEC-S1 row below; foreign path refused before any I/O; display sanitized |
| BASE-10 | pass | only the brief's related sets + guard |
| BASE-11 | pass | no checkout/restore/stash; mutations undone by cp |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | no process killed; nothing left running |
| BASE-16 | pass | Reuse table; capabilities.md updated |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created before the first change, progress lines per step |
| BASE-22 | pass | test names follow neighbours (`placefs_*`, `roots_*`) |
| BASE-23 | pass | every PlaceFs method exercised with foreign paths for Local, Remote, Remote-claiming-LOCAL (`refuses_all`) |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` both exit 0 on the final code |
| BASE-35 | pass | code/comments English; no AI attribution |
| BASE-38 | pass | rustfmt run only on the changed files (git diff shows no other file) |
| BASE-46 | pass | guard + vr-fs place rerun after the last edit; other runs were on identical code except that one test line |
| BASE-51 | pass | 3 mutations from copies, restored with cp, `cmp` → restored-identical |
| BASE-54 | pass | build output only in target-s1 (one log briefly written to worktree root before being moved into target-s1 — noted); `cargo clean --target-dir target-s1` 7.0 GiB + folder removed |
| COST-1 | pass | heavy runs via run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-5 | pass | target-s1 cleaned |
| COST-8 | pass | edits with Edit / perl -pi; note: test code appended with `cat >> <<EOF` (no python heredoc) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: vr-core, vr-fs, vr-ide workspace/place, remote_guard (grep of changed names: workspace_tests, place_tests, place_audit_tests within `--lib workspace/place`) |
| COST-13 | pass | scratch copies only in qa-artifacts/S1 |
| COST-22 | pass | target-s1 removed |
| USER-13 | pass | refusals are code (type system + `PlaceFs` checks); nothing left to the model |
| AC-S2 | pass | `placefs_refuses_foreign_at` + 6 compile_fail doctests green; red under mutation |
| SEC-S1 | pass | server path reaches I/O only via `At::on(own id)` inside PlaceFs; foreign → Unsupported, spy saw 0 paths, local tree unchanged; `&At` not `&Path` (3 compile_fail), `LocalPath` only via `At::local` (2 compile_fail), `open_local` refuses `&Path` (1 compile_fail) |

n-a: BASE-6, BASE-8 (no dependency change) · BASE-7 (no commit) · BASE-12, BASE-13, BASE-29, BASE-31, BASE-33, BASE-36, BASE-40, BASE-41, BASE-43, BASE-49, BASE-50 (no other repo, shared env, browser, container, deploy, outward write, credentials, usage probe; developer role) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-32 (D118-4/D119/D122 only touched as the plan applies them; nothing new decided) · BASE-34 (no blocked step) · BASE-37 (not a runtime defect) · BASE-39 (no schema) · BASE-42 (no new runner) · BASE-44 (spy fake covers the refused path) · BASE-45 (criteria in spec) · BASE-47 (no fixed value changed) · BASE-48 (no state read back) · COST-2 (own role) · COST-6 (no audit) · COST-7 (no pages) · COST-11 (no e2e) · COST-12 (no requests) · COST-14 (no CI) · COST-15, COST-17 (no goldens/images) · COST-16 (outputs grepped) · COST-18, COST-19, COST-20, COST-21 (no full run / re-check / failure triage needed)

## Fix round 1
Findings from review_S1.md (1 major, 5 minor).

### Progress
- read review_S1.md; added the Save As cases (both directions) to `placefs_refuses_a_document_of_another_place` before the fix (red run next)
- red before the fix: `placefs_refuses_a_document_of_another_place ... FAILED` — `expected Unsupported, got Err(NotLocal)` (local direction: the server doc reached LocalFs)
- fixes 1-6 applied; vr-core + vr-fs green (vr-fs unit 77, tests/place 9, 6 compile_fail doctests ok)
- started qa-artifacts/S1/round1-run.sh in the background: mutations m1-m3, restore + cmp, related runs, guard
- round1-run.sh done (full log: qa-artifacts/S1/round1.log): m1-m3 red, restored identical, related runs and guard green. cargo stopped at the failing vr-fs unit binary, so tests/place did not run under m1/m2; reran those two mutations against `--test place` alone (red, restored identical)
- target-s1 removed (`cargo clean` refused because a log file was inside; `rm -rf target-s1` removed the folder)

### Per finding
1. [major] fixed. A new `PlaceFs::fits(doc)` checks that the backing fits the place: LocalDisk on Local, External on Remote. It runs before any path is used, in every `PlaceSave` variant (As/AsSeen now too) and in reload/check through `doc_path`. A refusal also trips the mismatch trap. Tests: `placefs_refuses_a_document_of_another_place` now also covers Local + server doc with As and AsSeen (Unsupported, no file created, doc path unchanged) and Remote + local doc with As and AsSeen (Unsupported, `spy.calls() == 0`, doc path unchanged). Consequence for later rows: an untitled document is LocalDisk, so Save As of an untitled buffer to a server is refused. S4/S10a needs an External untitled document (e.g. `Document::from_bytes(path, vec![])`) for "new file on the server".
2. [minor] fixed. Doctest 2 is now `compile_fail,E0599`. The module doc says the codes are documentation on stable and that the proof is the mutation (round 0, mutation (a)).
3. [minor] fixed by refusing at construction. `PlaceFs::Remote(ServerFs)` holds a `ServerFs` with private fields. It is made only by `ServerFs::new` / `PlaceFs::remote(id, fs) -> Option<_>`, which refuse the local id and a file system whose `kind()` is not `Remote`. Because of that, the runtime "remote claims LOCAL" branch is gone. Test: `placefs_remote_refuses_the_local_id_and_a_local_file_system`. Shape change from the plan: S10a builds `PlaceFs::remote(id, Arc::new(remote_fs))`.
4. [minor] fixed. `set_mismatch_trap` is `#[cfg(any(test, feature = "test-util"))]`; vr-ide's dev-deps already enable vr-fs `test-util`. Its doc says to arm it only in a test binary where no test expects a refusal (`tests/remote_guard.rs`). The trap test moved into the vr-fs unit tests (`place::tests::placefs_mismatch_trap_panics_on_a_foreign_path_and_document`, which now covers a foreign document too). It is the only PlaceFs refusal test in that binary. The integration test lost its mutex.
5. [minor] fixed. `refuses_all` uses `fs.watcher(tx).expect("watcher")`.
6. [minor] fixed. `Root::missing()` returns `false` without I/O for a server root and stats only through `Root::local()`. `Workspace::check` compares server roots as stored (no `canonicalize`). The `// place:` marker count in workspace.rs is unchanged at 8, so MARKED is untouched. Test: `roots_carry_the_place_of_their_workspace` checks that a nonexistent folder is missing for a local root and not for a server root.

### Files changed in round 1
- crates/vr-fs/src/place.rs (fits, ServerFs, PlaceFs::remote, trap gating, trap unit test, PlaceWatch without the remote flag)
- crates/vr-fs/src/lib.rs (export ServerFs)
- crates/vr-fs/tests/place.rs (Save As cases, construction test, watcher expect, trap test and mutex removed, `PlaceFs::remote(..).unwrap()`)
- crates/vr-core/src/place.rs (E0599, note on codes)
- crates/vr-ide/src/workspace.rs (missing, check)
- crates/vr-ide/src/workspace_tests.rs (missing assertions)

### Commands run (final code, CARGO_TARGET_DIR=target-s1, through run-heavy.sh)
- red before fix: `cargo test -p vr-fs --test place place_fs` → `placefs_refuses_a_document_of_another_place ... FAILED` / `expected Unsupported, got Err(NotLocal)`
- mutations (copies `qa-artifacts/S1/*.round1-pre-mutation`, `*.round1b-pre-mutation`; restored by cp; `cmp` → restored-identical both times):
  - m1, Save As without `fits`: `placefs_mismatch_trap_panics_on_a_foreign_path_and_document ... FAILED` and `placefs_refuses_a_document_of_another_place ... FAILED`
  - m2, ServerFs::new without the kind check: `placefs_remote_refuses_the_local_id_and_a_local_file_system ... FAILED`
  - m3, `missing()` stats every place: `workspace_tests::roots_carry_the_place_of_their_workspace ... FAILED` (workspace_tests.rs:521)
- `cargo test -p vr-core`: 174 passed, 2 ignored; fence 17; doctests 1 + 6 compile_fail ok
- `cargo test -p vr-fs`: unit 77 passed, 1 ignored; fence 8; tests/place 9 (4 place_fs::*); racing_writer 2
- `cargo test -p vr-ide --lib workspace`: 99 passed; `--lib place`: 139 passed; `--test remote_guard`: 11 passed (165.50s)
- guard as written: `cargo fmt --all --check` → exit=0; `cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile ... in 1m 11s`, exit=0

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the six findings; files are within the S1 row |
| BASE-2 | pass | contracts kept; shape change `Remote(ServerFs)` asked for by finding 3, explained above |
| BASE-3 | pass | Save As tests red before the fix (NotLocal line above); m1-m3 red |
| BASE-4 | pass | trimmed real output above; full log in qa-artifacts/S1/round1.log |
| BASE-5 | pass | runs through run-heavy.sh (round1-run.sh) |
| BASE-9 | pass | SEC-S1 below |
| BASE-10 | pass | related sets from the brief only |
| BASE-11 | pass | no checkout/restore/stash |
| BASE-14 | pass | long run as a background task, turn ended |
| BASE-15 | pass | nothing killed; nothing left running |
| BASE-16 | pass | `fits` reuses `Document::backing`; capabilities.md row updated below |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents |
| BASE-19 | pass | progress lines in this section, added during the round |
| BASE-22 | pass | test names follow `placefs_*` / `roots_*` |
| BASE-23 | pass | all four PlaceSave variants × both directions; reload/check |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-46 | pass | tests and guard ran on the final code (the m1/m2 rerun restored a byte-identical file) |
| BASE-51 | pass | every mutation from a copy, cp back, cmp restored-identical |
| BASE-54 | pass | build output only in target-s1, removed |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-5, COST-22 | pass | target-s1 removed |
| COST-8 | pass | Edit tool for every code and notes change; perl only inside the mutation script; no `cat >>` |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: vr-core, vr-fs, vr-ide workspace/place, remote_guard |
| COST-13 | pass | script and copies in qa-artifacts/S1 |
| USER-13 | pass | every refusal is made by code (types, `fits`, `ServerFs::new`) |
| AC-S2 | pass | `placefs_refuses_foreign_at` + 6 compile_fail doctests green |
| SEC-S1 | pass | foreign path or document → Unsupported before any I/O in every method and every Save variant; a LocalFs cannot be a Remote entry; spy calls 0 |

n-a: same as round 0 (BASE-6, 7, 8, 12, 13, 20, 21, 26-34, 36, 37, 39-45, 47-50; COST-2, 6, 7, 11, 12, 14-21), same reasons.
