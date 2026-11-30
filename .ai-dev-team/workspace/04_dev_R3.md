# R3 vr-core: Document byte API, Backing::External, fence module + checks in document and watch
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-aef0b65f7465c7fdd (branch worktree-agent-aef0b65f7465c7fdd, task base = worktree HEAD b90dac5). Nothing staged or committed.
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch (deferred: TaskStop, Monitor, ...), Artifact, Agent (not used, BASE-18), SubagentHandback.
- The Write tool refuses paths outside the worktree, so this file is drafted in the session scratchpad and copied here with `cp`.

## Progress
- read: task row, plan "vr-core additions" + "Blocking local paths", SEC-R8/D40, document.rs, watch.rs, capabilities.md.
- skeleton: `Backing`, `DocError::NotLocal`, stub byte API (wrong results), `fence.rs` with the decision; no wiring.
- red: 8 new document unit tests FAILED (67 run: 59 passed, 8 failed); `tests/fence.rs` 7 of 8 FAILED.
- code: byte API bodies, `local()` guard on every disk method, fence checks in document and watch.
- green: document:: 67 passed; tests/fence.rs 8 passed (after moving the lock into the fixture: setup ran while another test had the fence armed — test bug, not code).
- red-proof mutations (BASE-51), see below.
- whole crate, clippy, rustfmt on changed files, guard.

## Files changed
- `crates/vr-core/src/fence.rs` (new) — module + 4 unit tests of the pure decision (never arm).
- `crates/vr-core/src/document.rs` — `Backing`, `DocError::NotLocal`, `from_bytes`, `to_bytes`, `mark_saved_at`, `set_disk_state`, `backing`, `local()` guard; fence checks; 9 unit tests.
- `crates/vr-core/src/watch.rs` — fence check in `watch`, `watch_dir`, `watch_dirs`.
- `crates/vr-core/src/lib.rs` — `pub mod fence`, re-export `Backing`.
- `crates/vr-core/tests/fence.rs` (new) — decoy integration binary, 8 tests.
- No Cargo.toml change (tempfile was already a dev-dep).

## API added (all additive)
```rust
pub enum Backing { LocalDisk, External }
DocError::NotLocal                      // "the document is not a local file"
impl Document {
    pub fn from_bytes(path: &Path, bytes: Vec<u8>, max_highlight: u64) -> Result<Document, DocError>; // External
    pub fn to_bytes(&self) -> Vec<u8>;            // BOM + text, as save writes them
    pub fn mark_saved_at(&mut self, revision: u64); // break undo group, saved_revision = revision, InSync
    pub fn set_disk_state(&mut self, s: DiskState);
    pub fn backing(&self) -> Backing;
}
pub mod fence { pub const VIOLATION: &str; arm(Vec<PathBuf>); disarm(); armed() -> bool; set_trap(bool); check(&Path) -> io::Result<()> }
```
- `from_bytes` decodes through the same `decode` as `open` (BOM, UTF-16 / non-UTF-8 read-only, binary refused); `disk = None`; `path` kept for display only.
- External: `save`, `save_overwrite`, `save_overwrite_seen`, `save_as`, `save_as_seen`, `reload`, `disk_version` return `Err(NotLocal)` as their first step (before the read-only check, before any stat). `check_disk` returns `DiskState`, not a `Result`, so it returns the state the remote side set (`set_disk_state`) and reads nothing.

## Fence semantics
- Unarmed: `check` is one `Acquire` atomic load → `Ok`.
- Armed: `Ok` only for an absolute path with no `..` component lying component-wise beneath an allowed dir (`/a/bc` is not beneath `/a/b`). Relative (incl. empty, `./x`) and any `..` path refused, also when `..` would land back inside an allowed dir. Lexical only, never touches the disk.
- Refusal: `Err(io::ErrorKind::Unsupported, "remote path used on the local disk")`, a `tracing::warn!` with the path in Debug form (control chars escaped); trap mode panics with the same message.
- `arm` drops relative / `..` allowed entries (narrows, never widens); the set is stored before `ARMED` is set; `disarm` clears `ARMED` first (a racing check fails closed).
- Checks: `load` (open, reload), `write_to` (given path and the symlink-resolved target), `save_as` / `save_as_seen` (before `is_own_path`, which canonicalizes), `DiskStamp::of` (save check, check_disk), `DiskVersion::of_path` (disk_version), `create_temp`, `Watcher::watch`, `watch_dir`, `watch_dirs` (refused dirs come back in the failed list).
- A local document's `check_disk` under a fence refusal keeps its previous state (same as any I/O error).
- Arming policy: armed only in `tests/fence.rs` (own process; one `LOCK` held by the fixture for the whole test, `Armed` guard disarms and clears trap on drop). Unit tests never arm (`fence::tests::unarmed_check_passes_everything` asserts it).

## Red → green
| Test | Red (how) | Green |
|---|---|---|
| document::tests::from_bytes_decodes_like_open | stub returned Err | ok |
| document::tests::from_bytes_refuses_binary | stub | ok |
| document::tests::from_bytes_never_touches_a_local_file_of_the_same_path | stub | ok |
| document::tests::to_bytes_round_trips_from_bytes | stub | ok |
| document::tests::to_bytes_equals_what_a_local_save_writes | stub returned empty | ok |
| document::tests::mark_saved_at_keeps_typing_after_the_sent_revision_modified | stub no-op | ok |
| document::tests::external_document_refuses_every_local_disk_method | stub | ok |
| document::tests::external_read_only_document_still_says_not_local | stub | ok |
| document::tests::untitled_document_is_local | (passes on skeleton; regression) | ok |
| tests/fence.rs: document_entry_points_refuse_decoy_paths, relative_and_parent_paths_are_refused, watcher_entry_points_refuse_decoy_paths, write_through_a_symlink_in_an_allowed_dir_is_refused, trap_mode_panics_on_a_violation, disarm_restores_local_access, bad_allowed_entries_narrow_the_set | no wiring: 7 FAILED | 8 passed |
| tests/fence.rs: allowed_dirs_keep_working_while_armed | (passes unwired: allowed side) | ok |
| fence::tests::{outside_every_allowed_dir_is_refused, relative_and_parent_paths_are_refused} | mutation `permitted` → `true`: both FAILED, and 7 of 8 tests/fence.rs FAILED | ok |

Red output (trimmed):
```
test document::tests::from_bytes_decodes_like_open ... FAILED
... (8 FAILED)
test result: FAILED. 59 passed; 8 failed; 1 ignored; 0 measured; 103 filtered out
test result: FAILED. 1 passed; 7 failed; 0 ignored  (tests/fence.rs)
```

### Mutations (BASE-51)
- `fence.rs`: `cp fence.rs qa-artifacts/R3/fence.rs.green` → `permitted` body replaced by `true` → 2 unit + 7 integration FAILED → `cp` back; `cmp fence.rs qa-artifacts/R3/fence.rs.green` → identical ("restored").
- `document.rs`: `cp document.rs qa-artifacts/R3/document.rs.green` → removed the resolved-target `fence::check(&target)` in `write_to` → tests/fence.rs still 8 passed: the write through the symlink is also refused by `create_temp(dir)` beneath the decoy (second layer). The target check is kept as the explicit first refusal (it also stops the writability probe `OpenOptions::open(target)`). `cp` back; `cmp` identical ("restored").

## Commands run + result (trimmed)
- `cargo test -p vr-core document::` → `test result: ok. 67 passed; 0 failed; 1 ignored; 0 measured; 103 filtered out`
- `cargo test -p vr-core --test fence` → `test result: ok. 8 passed; 0 failed; 0 ignored`
- `cargo test -p vr-core` (whole crate once) → lib `ok. 169 passed; 0 failed; 2 ignored`; fence `ok. 8 passed`; doc-tests `ok. 0 passed`
- `cargo clippy -p vr-core --all-targets -- -D warnings` → `Finished dev profile` (no warnings)
- `rustfmt --edition 2024` on the 5 changed files only (BASE-38).
- `rule-checks.sh related-tests R3` → `crates/vr-core/tests/fence.rs` (run), `crates/vr-syntax/tests/highlight.rs` + `samples/sample.dtd` (name collisions: "markdown_fences", "document type" — not related, vr-syntax does not use vr-core).
- Guard (as written, via `$TEAM_BIN/run-heavy.sh bash -c "..."`): `cargo fmt --all --check` → no output (pass); `cargo clippy --workspace --all-targets -- -D warnings` → `Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 35s`, `exit=0` (log: qa-artifacts/R3/guard.log)

## Deviations from the plan
- `check_disk` cannot return `DocError::NotLocal` (its signature returns `DiskState`, and the API must stay additive): on External it returns the state set by `set_disk_state` and touches nothing. Tested.
- `to_bytes` on a read-only (non-UTF-8 / UTF-16) document returns the display decoding as UTF-8; such a document is never saved (`save*` refuse it locally), so callers must check `read_only` before sending bytes. Documented on the method.
- Added `fence::VIOLATION` (the message constant) so callers and tests match it without retyping.

## Out-of-scope issues noticed
- none.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| byte decoding for `from_bytes` | document.rs `decode` | reused `decode` (same branches as `open`) |
| bytes as save writes them | `write_atomic` (BOM + rope chunks) | same order mirrored in `to_bytes`; `write_atomic` untouched for byte-for-byte local parity, parity proven by `to_bytes_equals_what_a_local_save_writes` |
| fence / path guard | capabilities.md, `grep -rn "fence" crates/*/src` | new — nothing existed; added to capabilities by the leader on merge (vr-core `fence` module) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R7 | pass | layer for remote open/edit/save: `from_bytes`/`to_bytes`/`mark_saved_at`; tests `from_bytes_decodes_like_open`, `to_bytes_round_trips_from_bytes`, `to_bytes_equals_what_a_local_save_writes`, `mark_saved_at_keeps_typing_after_the_sent_revision_modified` (end-to-end save over the session is R17/R22+) |
| AC-R17 | pass | vr-core part: External refuses every disk method (`external_document_refuses_every_local_disk_method`, decoy file and dir unchanged) and fenced entry points refuse decoy paths (`tests/fence.rs` snapshot equality); the full command sweep is R34/R35 |
| SEC-R8 | pass | as amended by D40: `Backing::External` + fence (trap mode, relative/`..` refusal, armed only in `tests/fence.rs`); tests listed above; mutation of `permitted` turns 9 tests red |
| BASE-1 | pass | `git status`: only crates/vr-core/src/{document,fence,watch,lib}.rs and crates/vr-core/tests/fence.rs |
| BASE-2 | pass | plan "vr-core additions" signatures implemented as written; `check_disk` deviation listed (signature kept) |
| BASE-3 | pass | Red → green table; red output above |
| BASE-4 | pass | Commands run section |
| BASE-5 | pass | guard via run-heavy.sh; crate test/clippy are small related runs run directly; nothing left running |
| BASE-6 | pass | English, why-comments only (e.g. fence.rs `refuse`, document.rs `write_to`) |
| BASE-9 | pass | fence validates paths lexically at every entry, fails closed (bad allowed entries dropped, disarm race refuses); log uses Debug escaping; no secrets |
| BASE-10 | pass | ran document::, --test fence, whole vr-core once (brief asked), clippy, guard |
| BASE-11 | pass | no stash/checkout/restore; mutations undone with cp + cmp |
| BASE-14 | pass | guard ran as one background task; turn ended until notified; no polling |
| BASE-15 | pass | started only the guard background task, which ended by itself |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section, copied after the steps |
| BASE-24 | pass | no git add/commit/reset; `git status` shows unstaged/untracked only |
| BASE-25 | pass | guard exactly as written (two `&&` parts) through run-heavy.sh; output below |
| BASE-38 | pass | rustfmt on the 5 changed files only |
| BASE-51 | pass | Mutations section: 2 files, `cmp` identical |
| COST-1 | pass | guard via run-heavy.sh; related runs named the test binary/filter |
| COST-3 | pass | no sleep/poll; background guard with notification |
| COST-8 | pass | Edit tool for edits, one Write per new file, one `perl -pi -e` for a single-line test fix; no python heredocs |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related-tests output above |
| COST-13 | pass | throwaway copies/logs in `$TEAM_WS/qa-artifacts/R3/` |
| COST-16 | pass | guard output in `qa-artifacts/R3/guard.log`, only its tail read |

n-a: BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-12 (nothing written outside the repo except team files) · BASE-13 (no untracked file deleted, no shared environment) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new config/env names) · BASE-23 (one entry path per API; both document and watcher paths tested) · BASE-26 (not a rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-32 (D11, D32–D41 kept; D40 implemented) · BASE-33 (no external system) · BASE-34 (no blocked step) · BASE-35 (no USER rule touches vr-core paths) · BASE-36 (vr-core in scope) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no sign-in) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no fake data adapter flow) · BASE-45 (AC-R7/AC-R17 are in 01_spec-remote.md) · BASE-46 (no runtime walk; tests on final code) · BASE-47 (no computed value changed) · BASE-48 (no machine state claimed) · BASE-49 (no program probed with --help) · BASE-50 (developer, not verifier) · COST-2, COST-4, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21 (no UI, browser, e2e, goldens, CI, full suite or qc role in this task)

## Round 1
Findings from the leader (QC_PASS; review CHANGES_REQUESTED):
1. [major] `to_bytes` re-encoded read-only text — **fixed**: `to_bytes(&self) -> Result<Vec<u8>, DocError>`, `Err(NotUtf8ReadOnly)` when `read_only` (Latin-1, UTF-16), same refusal as a local save. Contract change from the plan's `-> Vec<u8>` (reviewer's suggestion); no callers exist yet (R17/R22+ will use the Result). Test `document::tests::to_bytes_refuses_a_read_only_document` (External caf\xE9, UTF-16LE, UTF-16BE, and a local Latin-1 doc).
2. [minor] symlink-target check uncovered — **fixed**: `write_through_a_symlink_in_an_allowed_dir_is_refused` makes the decoy target 0444 (skips as root), so without the target check the save stops at the writability probe with PermissionDenied instead of a fence refusal.
3. [minor] reads/watch follow symlinks — **fixed** for watches: `Watcher::watch` and `watch_dir` also check the resolved (canonical) path. `fence.rs` module doc states the lexical limit for reads (open/reload, DiskStamp::of, Save As own-path test follow a symlink placed in vr-ide's own dirs). Because resolved paths are now checked, `arm` also allows each allowed dir's canonical form (a HOME reached through a symlink would otherwise refuse vr-ide's own config watch) — test `an_allowed_dir_given_through_a_symlink_can_still_be_watched`. New test `watching_a_symlink_in_an_allowed_dir_that_leads_out_is_refused`.

Files changed this round: crates/vr-core/src/{document.rs,fence.rs,watch.rs}, crates/vr-core/tests/fence.rs.

### Red → green (round 1)
| Test | Red | Green |
|---|---|---|
| to_bytes_refuses_a_read_only_document | signature change: compile error E0599/E0308 before the code; then mutation (read-only check removed): FAILED | ok |
| write_through_a_symlink_in_an_allowed_dir_is_refused | mutation (target check removed): `FAILED ... expected a fence refusal, got Err(PermissionDenied("/tmp/.tmpsXkyui/state/link.txt"))` | ok |
| watching_a_symlink_in_an_allowed_dir_that_leads_out_is_refused | before the code: `FAILED ... expected a fence refusal, got Ok(())` | ok |
| an_allowed_dir_given_through_a_symlink_can_still_be_watched | mutation (canonical forms not added in `arm`): FAILED | ok |

### Mutations (BASE-51, round 1)
- document.rs: `cp document.rs qa-artifacts/R3/document.rs.r1` → target check removed → FAILED as above → `cp` back; `cmp` identical ("restored").
- fence.rs + document.rs: `cp` to `qa-artifacts/R3/fence.rs.r1` / `document.rs.r1b` → `allowed.extend(canonical)` dropped, read-only check in `to_bytes` dropped → the two tests FAILED → `cp` back; `cmp` both identical ("restored").

### Commands (round 1, trimmed)
- `rustfmt --edition 2024` on the 4 changed files.
- `cargo test -p vr-core` → lib `ok. 170 passed; 0 failed; 2 ignored`; fence `ok. 10 passed; 0 failed`; doc-tests `ok. 0 passed`
- `cargo clippy -p vr-core --all-targets -- -D warnings` → `Finished dev profile` (clean)
- Guard (as written, via `$TEAM_BIN/run-heavy.sh bash -c "..."`): `cargo fmt --all --check` → no output (pass); `cargo clippy --workspace --all-targets -- -D warnings` → `Finished `dev` profile [unoptimized + debuginfo] target(s) in 12.74s`, `exit=0` (log: qa-artifacts/R3/guard-r1.log)

### Rule compliance changes (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-R7 | pass | adds `to_bytes_refuses_a_read_only_document`: a remote save cannot rewrite a Latin-1/UTF-16 server file |
| SEC-R8 | pass | adds resolved-path checks in watch/watch_dir + 3 tests above; read limit documented in fence.rs |
| BASE-2 | pass | `to_bytes` signature change is the leader's finding 1 (reviewer suggestion), recorded here as the contract deviation |
| BASE-3 | pass | Red → green (round 1) table |
| BASE-25 | pass | guard below |
| BASE-51 | pass | Mutations (round 1), cmp identical |
Other rows unchanged.
