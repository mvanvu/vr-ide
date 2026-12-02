# Review S1: place types (code + security)

Verdict: **CHANGES_REQUESTED** (1 major, 5 minor)

Scope: worktree `.claude/worktrees/s1` (team/s1 at 0f139fc, uncommitted), `git diff` plus the untracked `crates/vr-core/src/place.rs`.

## Findings

**[major / security medium] crates/vr-fs/src/place.rs:443-446 (`PlaceFs::save_doc`, `PlaceSave::As` / `AsSeen`): SEC-S1, the backing check is skipped for Save As**
`Checked` and `OverwriteSeen` go through `doc_path`, which checks that the document's `Backing` fits the place. `As` and `AsSeen` only check the target `At`, so a document from another place still gets through.
Data path: `PlaceFs::Remote(id, RemoteFs).save_doc(local_doc /*LocalDisk*/, As(&At(id, "/srv/x")))` → `RemoteFs::commit` writes the bytes to the server and sets `doc.path = "/srv/x"` (vr-remote/src/fs.rs:997). `Backing` stays `LocalDisk`.
Exploit/impact: the document now has a server path and local backing, which is the B2 case. The next `PlaceFs::Local.save_doc(doc, Checked(At(LOCAL, "/srv/x")))` passes `doc_path` (LocalDisk, same path), and so does the old `doc.save()`. Either one writes the buffer to the local file `/srv/x`. `check_doc` and `reload_doc` would also stat or read that local file. The remote place now refuses this document (its backing is not External), so it can never be saved back to the server. Today nothing calls this, so master is not affected. Save As is wired in S10a/S11.
In the other direction (`Local` with an External doc and `As`), the doc reaches `LocalFs` and is stopped only by the second guard (`NotLocal`), not by the place check.
Fix: in `save_doc`, check that the backing fits the place for every variant before any path is used (split the backing test out of `doc_path`). Add `remote.save_doc(&mut local_doc, PlaceSave::As(..))` / `AsSeen` and `local.save_doc(&mut server_doc, PlaceSave::As(local_at))` to `placefs_refuses_a_document_of_another_place`, each expecting `Unsupported` and `spy.calls() == 0`.

**[minor] crates/vr-core/src/place.rs:20: doctest 2 has the wrong error code**
`at.as_ref()` on `At` fails with **E0599** ("no method named `as_ref`"), not E0277. I confirmed this with rustc 1.100.1 on a copy of the struct. Stable rustdoc does not check compile_fail error codes: a harness annotated E0599 whose real error is E0308 still passed (qa-artifacts/S1/reviewer-doctest). So none of the six codes is enforced. All six do fail for the intended reason; the developer's mutation (a) proves it, since each one compiled once its barrier was removed. The other five codes are correct (E0308, E0277, E0603, E0277, E0308).
Fix: change it to `compile_fail,E0599`. Add a comment that the codes are documentation on stable and that the mutation run is the proof.

**[minor] crates/vr-fs/src/place.rs:299 (`PlaceFs::Remote(PlaceId, Arc<dyn WorkspaceFs>)`): a local file system can pose as a server**
Deviation 1 is accepted, since the crate graph forces it. But now `PlaceFs::Remote(PlaceId(1), Arc::new(LocalFs::new()))` compiles, and every server `At` of place 1 then reaches the local disk.
Fix: in `path()`, refuse a `Remote` entry whose `fs().kind() != PlaceKind::Remote`, the same way a Remote entry that claims LOCAL is refused. Add one `refuses_all` case for it.

**[minor] crates/vr-fs/src/place.rs:372 (`set_mismatch_trap`): process-wide and callable from release code**
The default is off and no production code calls it, which is fine. Within vr-fs the test mutex keeps tests from interfering. But once a guard test in another binary arms the trap (S13a), any concurrent test in that binary that *expects* a refusal panics.
Fix: gate it behind `#[cfg(any(test, feature = "test-util"))]`, as vr-core already does. State in its doc that it may be armed only in a test binary where no test expects a refusal (remote_guard).

**[minor] crates/vr-fs/tests/place.rs (`refuses_all`, `if let Ok(mut w) = fs.watcher(tx)`): watch refusals can be skipped silently**
If `LocalFs::watcher` fails (for example when the inotify limit is reached in CI), the PlaceWatch refusal checks do not run and the test still passes.
Fix: use `.unwrap()` (or `expect`) on the watcher.

**[minor] crates/vr-ide/src/workspace.rs:52-55, 528-533: a server workspace still stats the local disk**
`empty_in(PlaceId(n))` makes a server `Workspace` possible. `Root::missing()` (`self.path.is_dir()`) and `Workspace::check` (`real()` → `canonicalize`) then run on the local disk for server paths. No caller does this yet.
Fix: when `!place.is_local()`, return without I/O (or `debug_assert!`). Otherwise note it on the S10a/S12 rows.

## Judged deviations
1. `Arc<dyn WorkspaceFs>`: accepted (crate cycle). The hardening is in the minor finding above.
2. `*_local` names: accepted, renamed in S13b.
3. `LocalFs` still takes `&Path`: not a hole in `PlaceFs`. `PlaceFs::Local` uses `own()` → `At::on(LOCAL)`, so only LOCAL `At`s get through, and the `&Path` never leaves `PlaceFs`. Direct `LocalFs` use stays guarded by the fence until S12/S13b. `At::on` is a public escape hatch, but the plan §4 audit already covers it (`.on(` allowed only in vr-fs).
4. `check_doc -> Result`: accepted.
5. Process-wide trap: production is off by default and there is no interference inside vr-fs. Cross-binary use is covered by the minor finding above.
6. No `_dirs` on `PlaceWatch`: accepted (no caller). When added, one foreign dir must refuse the whole batch, as `delete` does.
7. `cat >>` append (COST-8): appending new code is not retyping old text. Process note only.

## Rule check S1
| Rule | Result | Evidence |
|---|---|---|
| SEC-S1 | fail | Foreign `At` → Unsupported before I/O for every method, including `delete` (whole batch) and both args of rename/copy/move_to (`own()` place.rs:338; spy saw 0 paths). `&At` is not a `&Path` and `LocalPath` comes only from `At::local` (doctests, private field). Returned paths are re-wrapped (`children`, `move_to`, `delete`). **But** `save_doc` As/AsSeen accepts a document of another place (major finding). |
| AC-S2 | pass | `placefs_refuses_foreign_at` + 6 compile_fail doctests exist. Each fails for the intended reason (mutation (a), copies in qa-artifacts/S1). Code annotation E0277 on doctest 2 is wrong but unchecked on stable (minor). |
| behaviour-neutral | pass | `git status`: no change to `fence.rs`, `tests/remote_guard.rs`, `place_tests.rs`, `place_audit_tests.rs`. No caller changed. `RootId`/`Workspace` changes keep LOCAL ordering and equality. No Debug snapshot of `RootId(` exists. `Workspace::empty()` → LOCAL. |
| BASE-16 | pass | Sanitizers in vr-git/vr-ide/vr-remote cannot be reached from vr-core (dependency direction). `PlaceFs` delegates to the existing `WorkspaceFs`, and the typed Document fns delegate to the existing ones. |
| BASE-51 | pass | Three mutations with pre-mutation copies in qa-artifacts/S1. Each turned the matching tests red (notes, progress lines). |
| USER-13 | pass | Every refusal is decided by types or by `PlaceFs` code. Nothing is left to the model. |
| BASE-2 | pass | plan §1 types; deviations 1-6 explained and judged above |
| BASE-9 | fail | same as SEC-S1 (Save As backing) |

## Files read
| File | Status |
|---|---|
| crates/vr-core/src/place.rs (new) | read |
| crates/vr-core/src/document.rs | read |
| crates/vr-core/src/lib.rs | read |
| crates/vr-fs/src/lib.rs | read |
| crates/vr-fs/src/place.rs | read |
| crates/vr-fs/tests/place.rs | read |
| crates/vr-ide/src/workspace.rs | read |
| crates/vr-ide/src/workspace_tests.rs | read |

Followed outside the diff: vr-remote/src/fs.rs `save_doc`/`commit`/`save_expecting` (Save As path rewrite), document.rs `Backing`/`save_as`/`check_disk`, workspace.rs `check_folder`/`check`/`real`.

## Re-check round 1

Verdict: **APPROVED**

Read this round: crates/vr-fs/src/place.rs, crates/vr-fs/src/lib.rs, crates/vr-fs/tests/place.rs, crates/vr-core/src/place.rs, crates/vr-ide/src/workspace.rs, crates/vr-ide/src/workspace_tests.rs, notes `## Fix round 1`, qa-artifacts/S1/round1.log (tail).

| Finding | Status | Evidence |
|---|---|---|
| major: Save As skips the backing check | fixed | `PlaceFs::fits` runs first in all four `PlaceSave` variants and, through `doc_path`, in reload/check. A refusal also trips the trap. `placefs_refuses_a_document_of_another_place` covers both directions for As/AsSeen: Unsupported, no `new.txt`, doc path unchanged, `spy.calls() == 0`. Red before the fix (`got Err(NotLocal)`) and red under mutation m1. |
| minor: doctest 2 code | fixed | `compile_fail,E0599`. The module doc says the codes are not enforced on stable and that the mutation is the proof. |
| minor: LocalFs posing as a server | fixed | `PlaceFs::Remote(ServerFs)`. `ServerFs` has private fields and is made only by `ServerFs::new`/`PlaceFs::remote`, which refuse `PlaceId::LOCAL` and `kind() != Remote`. Test `placefs_remote_refuses_the_local_id_and_a_local_file_system`, red under m2. |
| minor: trap ungated | fixed | `#[cfg(any(test, feature = "test-util"))]` (feature exists in vr-fs/Cargo.toml:19; vr-ide dev-deps enable it). The doc names where it may be armed. The trap test moved to the vr-fs unit binary, where no other test uses `PlaceFs`. The mutex is gone from the integration test, which no longer arms the trap. |
| minor: watcher skipped silently | fixed | `fs.watcher(tx).expect("watcher")` (tests/place.rs:458). |
| minor: server workspace stats the local disk | fixed | `Root::missing()` returns `false` with no I/O when `local()` is `None`. `Workspace::check` uses `real()` only when `place.is_local()`. The test asserts a missing folder for local and not for server, and is red under m3. |

Nothing new opened. Behaviour-neutral still holds: no existing caller changed, fence / remote_guard / place_tests untouched, and remote_guard is green (11) per the notes.

Note for the leader, not a finding: an untitled buffer is `LocalDisk`, so Save As of an untitled buffer to a server is now refused. S4/S10a need an External untitled document for "new file on the server". Put this on those rows.

## Rule check S1 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S1 | pass | foreign path and foreign document → Unsupported before I/O in every method and every Save variant; `ServerFs` cannot wrap a local fs; types and doctests unchanged |
| AC-S2 | pass | tests exist; codes corrected and documented; mutation proof |
| behaviour-neutral | pass | as above |
| BASE-9 | pass | as SEC-S1 |
| BASE-16 | pass | `fits` reuses `Document::backing` |
| BASE-51 | pass | m1-m3 red, restored identical (notes, round1.log) |
| USER-13 | pass | refusals decided by code |
