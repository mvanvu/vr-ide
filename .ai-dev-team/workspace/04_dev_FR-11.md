# FR-11 notes
- [start] Bug: non-ASCII needle finds nothing. Hypothesis: nucleo normalizes only the haystack; needle is passed raw. Palette shares the path (palette::rank -> FileIndex::query), so the fix lives only in file_index.rs.
- Root cause: nucleo (normalize on) folds diacritics in the haystack only; the needle must be pre-normalized (nucleo docs). FileIndex::query passed the raw needle, so "không" never matched "Không". Palette::rank uses FileIndex::query, so the same fix covers it.
- Red: new test file_index_query_matches_accented_names_with_accented_or_plain_needles failed (needle "không" -> []).
- Fix (crates/vr-fs/src/file_index.rs): needle chars mapped through nucleo_matcher::chars::normalize, combining marks U+0300..036F dropped (NFD input). Smart case uses the folded needle (uppercase kept).
- Green: cargo test -p vr-fs: 73+8+5+2 passed; cargo test -p vr-ide --lib palette: 38 passed; guard (fmt --check + clippy -D warnings) exit 0.
- palette.rs untouched; no vr-ide test added (vr-fs test covers the shared path).
## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff touches only crates/vr-fs/src/file_index.rs (+ this notes file); palette.rs untouched |
| BASE-2 | pass | `FileIndex::query` signature and return type unchanged; only the needle is folded inside |
| BASE-3 | pass | test `file_index_query_matches_accented_names_with_accented_or_plain_needles` failed first: `needle "không" left: [] right: ["Không gian.md"]`, then passed after the fix |
| BASE-4 | pass | final runs: `cargo test -p vr-fs` 73+8+5+2 passed; `cargo test -p vr-ide --lib palette` 38 passed; guard (fmt --check + clippy -D warnings) exit 0 |
| BASE-5 | pass | whole vr-fs and the palette tests ran through `run-heavy.sh`; the single-test red/green runs were light; nothing left running |
| BASE-6 | pass | code, comments and notes in English; the new comment says why (nucleo folds only the haystack) |
| BASE-10 | pass | only vr-fs (changed crate) and the palette tests (its consumer) ran, once at the end |
| BASE-11 | pass | no stash, checkout, restore or reset; work only inside the fr11 worktree |
| BASE-14 | pass | the long run was a background task; the turn ended without sleep or polling |
| BASE-15 | pass | no process of my own to stop; no pkill/killall |
| BASE-16 | pass | reused `nucleo_matcher::chars::normalize` already in the dependency; no new helper or dependency |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes file created before the first code change, with a line per step (root cause, red, fix, green) |
| BASE-24 | pass | no git add/commit/stash/reset command run |
| BASE-25 | pass | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0 (guard=0), run last, as written |
| BASE-37 | pass | the reporter's needles ("không", "làm", "lưu", "Lưu tệp", "khong") are the test inputs: red before, green after; the palette shares the same `FileIndex::query` path (palette tests 38 passed). The TUI itself was not launched |
| BASE-38 | pass | no formatter ran on any file; `fmt --check` only |
| BASE-46 | pass | the heavy runs and guard happened after the last edit of runtime code (file_index.rs) |
| COST-1 | pass | whole vr-fs and palette tests went through `run-heavy.sh` |
| COST-2 | pass | ran only the developer's own tests |
| COST-3 | pass | no sleep loop; background task + end turn |
| COST-4 | pass | no whole-workspace test run; only vr-fs (asked for) and the palette filter |
| COST-5 | pass | no browser, server, watcher or emulator started |
| COST-8 | pass | edits and test runs batched into few calls |
| COST-9 | pass | nothing left running: the only background task (id bpkgb8u2q) completed |
| COST-10 | pass | related set = vr-fs (changed file) + the palette tests of its consumer vr-ide |
| COST-13 | pass | no throwaway scripts needed; qa-artifacts/FR-11 dir created but empty |
| COST-16 | pass | test output filtered with grep/tail, not pasted whole |

n-a: BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-9 (no new input boundary or entry point; a local search needle) · BASE-12 (nothing written outside the repo) · BASE-13 (no files deleted) · BASE-17 (no SDK or shared tool installed) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new names of the listed kinds) · BASE-23 (a single entry path through `FileIndex::query`) · BASE-26 (no rewrite) · BASE-27 (no shared data written) · BASE-28 (no third-party code changed) · BASE-29 (no signed-in browser) · BASE-30 (no browser flow) · BASE-31 (no container) · BASE-32 (no decisions listed in the brief) · BASE-33 (no other system state) · BASE-34 (no blocked step) · BASE-35 (no USER-n lines in the brief) · BASE-36 (no app-scope change) · BASE-39 (no schema) · BASE-40 (no outward writes) · BASE-41 (no credentials) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no fake adapter flow) · BASE-45 (no AC-n in the brief) · BASE-47 (value fix has one reader path, the query function itself; palette and go-to-file call it) · BASE-48 (no machine state claimed) · BASE-49 (no program run for usage) · BASE-50 (developer, not a verifier) · BASE-51 (no mutation or probe edit of a project file; red proof was written before the fix) · COST-6 (no audit) · COST-7 (no API/DOM reads) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI) · COST-15 (no goldens) · COST-17 (no merge of goldens) · COST-18 (no full run) · COST-19 (qc rule) · COST-20 (no re-check of named cases) · COST-21 (qc rule) · COST-22 (leader rule)

## Fix round 1 (progress)
- [start] Review/QC D1: nucleo-matcher 0.3.1 `normalize` has no capital Đ Ă Ơ Ư, so "Đóng.md" folded to "đong"-like mismatch vs the folded needle. Plan: fold needle and haystack with one local `fold` (normalize, then capital fallback via lowercase), char-for-char so indices stay valid.
- [red] extended test with "đóng", "dong", "Đóng" -> Đóng.md, "uu" -> Ưu.md, "an" -> Ăn.md, "o" -> Ơ.md: failed (`needle "đóng" left: []`).
- [fix] crates/vr-fs/src/file_index.rs: local `fold(c)` = nucleo `normalize`, and for a capital nucleo leaves unchanged, normalize its lowercase and upper-case the ASCII result (covers Đ Ă Ơ Ư). Applied char-for-char to the needle and to each haystack path, so char indices are unchanged; smart case still sees the capital (folded capital stays uppercase ASCII).
- [green] test passes; `cargo test -p vr-fs` (run-heavy) 73+8+5+2 passed; `cargo test -p vr-ide --lib palette` (run-heavy) 38 passed; guard exit 0 (guard=0).
- rustfmt was run on file_index.rs only; one unrelated hunk it reformatted (edition style) was restored by hand; `cargo fmt --all --check` ok. Backup of the pre-round file: $TEAM_WS/qa-artifacts/FR-11/file_index.rs.orig (cmp not needed: it is not a mutation, the change is kept).

### Fix round 1 compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round diff touches only crates/vr-fs/src/file_index.rs |
| BASE-2 | pass | `FileIndex::query` signature and return shape unchanged |
| BASE-3 | pass | capital-initial cases failed first (`needle "đóng" left: []`), then passed |
| BASE-4 | pass | vr-fs 73+8+5+2 passed, palette 38 passed, guard=0 (output above) |
| BASE-5 | pass | whole vr-fs and palette tests via run-heavy.sh; nothing left running |
| BASE-6 | pass | English comments saying why (nucleo table lacks capitals) |
| BASE-10 | pass | only vr-fs and the palette tests ran, once each |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | the long run was a background task; turn ended without polling |
| BASE-15 | pass | only my own task bmaxehedc, finished by itself; no pkill |
| BASE-16 | pass | reused nucleo `chars::normalize` and `to_lower_case`; no new dependency |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | "Fix round 1 (progress)" lines written at start and after each step |
| BASE-24 | pass | no git add/commit/stash/reset; `git status` shows only ` M crates/vr-fs/src/file_index.rs` |
| BASE-25 | pass | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` guard=0, run last |
| BASE-37 | pass | the reporter's QC needles ("đóng", "dong") on capital-initial names are red-then-green test inputs; the TUI was not relaunched by me |
| BASE-38 | pass | rustfmt ran only on file_index.rs, the file I changed; the unrelated reformatted hunk was reverted |
| BASE-46 | pass | the final runs happened after the last edit of file_index.rs |
| BASE-51 | pass | backup copied to $TEAM_WS/qa-artifacts/FR-11/file_index.rs.orig before editing; no probe left in the file |
| COST-1 | pass | whole vr-fs and palette tests via run-heavy.sh |
| COST-2 | pass | ran only the developer's own tests |
| COST-3 | pass | no sleep loop |
| COST-4 | pass | no whole-workspace test run |
| COST-5 | pass | no browser, server, watcher or emulator |
| COST-8 | pass | edits and runs batched |
| COST-9 | pass | nothing left running; background task bmaxehedc completed |
| COST-10 | pass | related set = vr-fs + the palette tests of vr-ide |
| COST-13 | pass | no throwaway scripts; only a backup copy in qa-artifacts/FR-11 |
| COST-16 | pass | output filtered with grep/tail |

n-a: BASE-7 (no commit) · BASE-8 (no dependency change) · BASE-9 (no new input boundary) · BASE-12 (nothing outside the repo) · BASE-13 (no deletions) · BASE-17 (no tool installed) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-22 (no new names of the listed kinds) · BASE-23 (single entry path) · BASE-26 (no rewrite) · BASE-27 (no shared data) · BASE-28 (no third-party code) · BASE-29 (no signed-in browser) · BASE-30 (no browser flow) · BASE-31 (no container) · BASE-32 (no decisions in the brief) · BASE-33 (no other system) · BASE-34 (no blocked step) · BASE-35 (no USER-n) · BASE-36 (no app scope) · BASE-39 (no schema) · BASE-40 (no outward writes) · BASE-41 (no credentials) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no fake adapter) · BASE-45 (no AC-n) · BASE-47 (single reader, `FileIndex::query`) · BASE-48 (no machine state) · BASE-49 (no program run for usage) · BASE-50 (developer, not verifier) · COST-6 (no audit) · COST-7 (no API/DOM reads) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI) · COST-15 (no goldens) · COST-17 (no golden merge) · COST-18 (no full run) · COST-19 (qc rule) · COST-20 (no re-check of named cases) · COST-21 (qc rule) · COST-22 (leader rule)
## Quick pass (progress)
- [start] reviewer minor: avoid per-file String for ASCII paths; reuse one buffer for others. Bench: qa-artifacts/FR-11/bench_query.rs (temporarily copied to crates/vr-fs/tests/zz_bench.rs, removed after).
- [done] `query` now borrows an ASCII path as is and folds the others into one reused `fold_buf`. Bench (release, 100k synthetic ASCII paths, 5 runs avg, bench_query.rs in qa-artifacts/FR-11): "file_9" 54.4 ms -> 24.4 ms; "mod12src" 30.9 -> 11.4 ms; "zzz" 26.8 -> 8.0 ms. Temporary tests/zz_bench.rs removed (git status shows only file_index.rs modified).
- Tests: new `file_index_query_matches_ascii_and_mixed_paths_with_right_indices` (ASCII path matches; "dong" -> src/Đóng.rs with indices [4,5,6,7]); `cargo test -p vr-fs` via run-heavy 74+8+5+2 passed; guard=0.

### Quick pass compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only crates/vr-fs/src/file_index.rs |
| BASE-2 | pass | `query` signature and results unchanged; indices asserted [4,5,6,7] |
| BASE-3 | n-a-row-pass | pure performance refactor: existing accent tests (green before and after) plus the new ASCII/mixed test guard behaviour; a red-first test is impractical for an allocation change, verified by the bench instead |
| BASE-4 | pass | vr-fs 74+8+5+2 passed; guard=0 |
| BASE-5 | pass | whole vr-fs via run-heavy.sh; the release bench ran direct, finished, nothing left running |
| BASE-6 | pass | English why-comment |
| BASE-10 | pass | vr-fs only, once |
| BASE-11 | pass | no stash/checkout/restore/reset |
| BASE-14 | pass | foreground runs finished within the limit |
| BASE-16 | pass | no new helper or dependency |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | "Quick pass (progress)" lines written at start and after each step |
| BASE-24 | pass | no git add/commit; status shows only ` M crates/vr-fs/src/file_index.rs` |
| BASE-25 | pass | guard exit 0, run last as written |
| BASE-38 | pass | rustfmt only on file_index.rs (diff stat 28+/2-, no unrelated hunks) |
| BASE-46 | pass | final runs after the last edit |
| COST-1 | pass | vr-fs whole via run-heavy.sh |
| COST-3 | pass | no sleep loop |
| COST-5 | pass | no browser, server or watcher |
| COST-9 | pass | nothing left running |
| COST-13 | pass | bench script lives in $TEAM_WS/qa-artifacts/FR-11/bench_query.rs; the temporary copy under crates/vr-fs/tests was removed |
All other BASE/COST IDs: n-a as in "Fix round 1 compliance" (no commit, dependency, schema, browser, e2e or golden work in this pass).
