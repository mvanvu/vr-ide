# Review R12 — Server search, file list and watch (code + security)

Scope: commit 50d8d36 in /home/rainy/DEV/vr-ide/.claude/worktrees/r12. Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-server/src/search.rs — read
- crates/vr-server/src/watch.rs — read
- crates/vr-server/tests/search.rs — read (key tests: cancel, regex limit, test list)
- crates/vr-server/tests/watch.rs — read (test list, helpers)
- Followed callees: crates/vr-search/src/project.rs (`search_roots`, `run_search`, `visit`, `prefilter`), crates/vr-core/src/watch.rs (`watch`, `watch_dirs`, `resolve`, rescan translate), crates/vr-proto/src/limits.rs (MatchWire bounds), grep-regex 0.1.15 `config.rs` defaults.

## Findings

[medium] crates/vr-server/src/search.rs:283 (call of `vr_search::search_roots`) → crates/vr-search/src/project.rs:420 — CWE-400 regex memory limit is not the one claimed (SEC-R23)
Data path: `Request::Search.query.pattern` (≤ 256 B, regex) → `search_roots` → `prefilter()` → `RegexMatcherBuilder::new()...build()` with grep-regex defaults.
Exploit: Deviation 4 says the engine keeps the `regex` crate's 10 MiB limit. That holds only for the exact matcher (find.rs). Every regex query also builds the grep-regex prefilter, whose defaults are ripgrep's: `size_limit` 100 MiB (NFA) and `hybrid_cache_capacity` = `dfa_size_limit` 1000 MiB (grep-regex-0.1.15/src/config.rs:58-59, 245, 255). The lazy-DFA cache is per searcher thread, so a pattern with a large DFA state space (counted repetitions of Unicode classes, e.g. `\w{0,40}x\w{40}`) run over ordinary source text can grow each walker thread's cache toward 1000 MiB before it is cleared. With N cores and up to 64 concurrent streams, that is several GiB on the remote host. Peak depends on pattern, input and core count (not measured: uncertain on the exact figure, certain on the configured ceilings).
Impact: the remote helper can exhaust memory on a shared server from one regex search. That breaks the "regex size limit" in SEC-R23 as a memory bound.
Fix: in `prefilter()` set `.size_limit(10 << 20).dfa_size_limit(2 << 20)`, which matches the regex crate defaults the exact matcher uses. Add a test in vr-search that asserts the builder settings, or that an over-limit pattern gives `None` and the search still succeeds through the exact matcher. This line is in vr-search, outside R12's files: the leader either adds `crates/vr-search/src/project.rs` to R12's scope or opens a follow-up task. In both cases, correct Deviation 4 in the notes.

[minor] crates/vr-server/src/search.rs:322-328 — engine-side cap counts dropped matches, so `truncated` stays false
Scenario: a root whose file links point to large files outside the root produces more than 100,000 engine matches. All of them are dropped by `place`, but the engine still stops at its `MAX_MATCHES`. The helper then answers `truncated: false` with fewer results than exist. The engine's "more than 100000 matches" line in `errors` is the only hint.
Fix: when a `SearchMsg::Error` arrives that comes from the engine limit, or more simply when `Done.matches` is greater than or equal to vr-search's limit, set `run.truncated = true`. The `follow_file_links` option in vr-search that the notes propose would remove the cause.

## Deviations judged
- root_dir stub (NotFound until R10): accepted. It is the single seam, and the wire tests pin the behaviour.
- Own no-link walk + `watch_dirs`: correct, and needed. notify's recursive mode follows directory links. `What::covers` also filters by the walked set, so an event under a link path is dropped even if a race makes vr-core place a recursive watch (`Watcher::watch` on a Missing name that becomes a folder).
- File-link matches read but dropped: acceptable, not a finding. vr-search reads only targets that `is_file()` (no FIFO or device hang), at most 32 MiB each, within the 30 s deadline. The canonical post-filter keeps content and paths from leaving. Engine errors carry only root paths and counts. The remaining cost is wasted I/O plus the minor finding above.
- Regex: linear time, so no ReDoS. Memory: see the medium finding.
- WatchSet answers the first error and keeps one Watch per connection: consistent with BASE-2. The queue overflow gives one Rescan per root, and a kernel overflow gives Rescans that `covers` maps.

## Rule check R12
| Rule | Status | Evidence |
|---|---|---|
| ABUSE-2 | pass | wire allow-list types; hits/bytes/files capped; watcher error text fixed (watch.rs `WATCHER_MSG`) |
| ABUSE-3 | pass | one Watch stream (`streaming` swap), 4096 watches, R5 stream cap |
| ABUSE-4 | fail | deadline 30 s and per-file 32 MiB hold; the regex memory bound does not hold (grep-regex prefilter 100 MiB / 1000 MiB per thread), see the medium finding |
| ABUSE-5..9 | n-o | no public endpoint, business flow, AI, edge or mobile surface |
| AC-R6 | pass (server part) | tests/watch.rs dir/file/tree tests; end-to-end waits for R10 |
| AC-R11 | pass (server part) | streamed batches, cancel test (<1 s), file list test |
| SEC-R12 (search/watch) | pass | `place` canonical filter; `walk_tree` uses `DirEntry::file_type`; `beneath` lstat walk; `covers` set filter; red rows 1, 3, 5 |
| SEC-R23 | fail | caps 10k / 8 MiB / 30 s, follow_links(false) and gitignore verified; "regex size limit" covers only the exact matcher, see the medium finding |
| SEC-R29 (search/watch) | pass | `EventQueue` cap 4096 → Rescan per root, 1e6 test; MAX_WATCHED; file list ≤ 200k; batches ≤ 192 KiB |
| BASE-1 | pass | `git show --stat`: only the 4 task files |
| BASE-2 | pass | wire shapes unchanged; open points listed (Deviation 5) |
| BASE-3 | pass | red.log: 5 mutations FAILED, 5 "identical" restores |
| BASE-9 | pass | `beneath` rejects empty, `.`, `..`, NUL and > PATH_MAX components; scope must be one of the roots |
| BASE-16 | pass | reuses vr-search, vr-fs FileIndex and vr-core Watcher; `beneath` / `root_dir` are flagged seams for R10 |
| BASE-25 | pass | guard.log `exit=0`, whole workspace |
| BASE-32 | pass | D41 caps in consts plus a test; D47: only lstat-resolved dirs reach `watch_dirs` |

CHANGES_REQUESTED

## Re-review R12 — fix round 1 (uncommitted diff on 50d8d36)

### Files read
- crates/vr-search/src/project.rs — read (diff; `prefilter` caller at :237; find.rs `Matcher::new` for the exact-matcher bound)
- crates/vr-server/src/search.rs — read
- crates/vr-server/tests/search.rs — read

### Earlier findings
- [medium] regex memory bound (SEC-R23): fixed. `prefilter()` now sets `size_limit(10 << 20)` and `dfa_size_limit(2 << 20)`. When a pattern goes over these caps, grep-regex refuses to build and `.ok()` returns `None`, so the search runs without a prefilter. That path is bounded too: the exact matcher (find.rs:26) uses `RegexBuilder` with the regex crate defaults (10 MiB compiled size, 2 MiB lazy-DFA cache) and refuses anything larger with "invalid regex". Matching stays linear-time. Test `prefilter_refuses_a_regex_over_its_size_caps` is red/green (red-fix1.log, 2 restores identical).
- [minor] `truncated` on the engine cap: fixed. `Done.matches >= ENGINE_MAX_MATCHES` calls `run.stop`. The mirrored constant is pinned by `engine_match_cap_is_the_one_vr_server_mirrors`, and the drop case is covered by `search_is_truncated_when_the_engine_cap_hits_on_dropped_matches`. One edge remains, not filed: exactly 100,000 matches and no more gives `truncated: true` without a real cut, which is harmless.

### Local vr-ide search
Results are unchanged. The prefilter only narrows the candidate lines, and every line is re-checked by the exact matcher. `prefilter` has one caller (project.rs:237). The only effect is speed: a pattern over 10 MiB, already rare, now runs without the fast prefilter. Replace and find do not use it.

### New issues
None. Guard: guard-fix1.log `exit=0`.

### Rule check R12 (rows changed this round)
| Rule | Status | Evidence |
|---|---|---|
| SEC-R23 | pass | both matchers capped (project.rs `PREFILTER_*`, find.rs regex defaults); engine-cap truncation test |
| ABUSE-4 | pass | regex memory bounded per thread; deadline 30 s; 32 MiB per file |
| BASE-1 | pass | diff = R12 files + vr-search/src/project.rs (D69) |
| BASE-3 | pass | red-fix1.log: 2 mutations FAILED, restored identical |
| BASE-25 | pass | guard-fix1.log exit=0 |

APPROVED
