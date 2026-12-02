# Review P2-1 — board model, markdown parser and renderer

Verdict: CHANGES_REQUESTED (0 blocker, 1 major, 3 minor). 20/20 `orch::board` tests pass (run in worktree).

## Files read
Cargo.toml (vr-ide), lib.rs, orch/mod.rs, orch/board.rs, orch/board_md.rs: read. 13 stub files + accounts.rs: read (one doc line each). testdata/*.md: skipped — copies of live boards (only checked for trailing-space rows: none). Cargo.lock: no diff vs master.

## Findings

1. **major** — `board_md.rs:529-560` vs `:675-690` — hash mismatch for unreadable rows with trailing whitespace. `render_table` writes a `raw_line` row as `sanitize_line(raw)` (trailing spaces kept) and hashes that; `table_sha256` does `line.trim_end()` on every line. Input: a row with the wrong cell count or a bad `Rounds` and a trailing space (or a hand edit adding one) -> render, then `table_sha256(render(b)) != read_mark(render(b)).sha256` -> P2-2 sees a false divergence right after its own render ("markdown wins" would then re-import). Latent today (no live fixture has such a row), and the hash test only covers LIVE[1]. Fix: trim trailing whitespace of raw rows in `render_table` (`sanitize_line(raw).trim_end()`), or at parse when `raw_line` is stored; add a test asserting `table_sha256(render(b)) == mark.sha256` for all four live boards plus a raw row with trailing spaces.

2. **minor** — `board_md.rs:488-495, 510-526` (SEC-O6 hardening) — `render` emits `preamble` and `notes` lines after removing control characters only. A Board that did not come from `parse` (the JSON source in P2-2) can hold a preamble line that is a valid `<!-- rendered by vr-ide rev=.. sha256=.. -->` mark (emitted before the real one; `read_mark` returns the first, so the forged hash wins) or a `|` line right after the table (becomes a row on re-parse; a `|` preamble pair becomes a fake table header). `read_mark` also scans the whole document, including notes. Fix: in `render`, drop lines where `parse_mark_line` is `Some`, and prefix/escape preamble/notes lines whose trim_start begins with `|`; make `read_mark` look only at lines before the table.

3. **minor** — `board_md.rs:456-466` — `validate_path` accepts a `.` segment (`crates/x/./src/a.rs`), which does not overlap `crates/x/src/a.rs` textually, so the P2-3 file-overlap check can miss a conflict. Fix: reject `.` as a segment alongside `..` and empty.

4. **minor** — `board_md.rs:392-410` — no total cap on expanded globs per cell: the 256 cap is per item, so a cell of up to 8192 chars with many small brace items yields thousands of globs (bounded by length, no blow-up, but the scheduler gets large lists and the `contains` dedup is O(n^2)). Fix: cap `out.len()` (e.g. 256) for the whole cell and return an error.

## Checks without findings
- Escaping: `\n`->`<br>`, literal `<br>`->`&lt;br&gt;` (one-way, stable after the first render, test acknowledges), `|`->`\|`, backslash doubling round-trips, `char::is_control` covers C0/DEL/C1, bidi/ZW removed; a hostile cell cannot add a row or header in a table-derived board.
- ID `^[A-Za-z0-9-]{1,16}$` enforced (`valid_id`, byte-wise so newline is rejected); bad/duplicate IDs stay on the board, unschedulable, with row number.
- Hash: over exactly header+separator+rows, `\n` per line, CRLF handled by `lines()`; notes outside the hash; edit detection tested (apart from finding 1).
- Files: unparseable -> `Err` (row problem, empty `files`, unschedulable), never `**`; `tests` without a crate path errors; `..`/absolute/odd characters refused; brace expansion is bounded (256 leaves, no `usize` underflow, depth limited by the 8192-char cell cap).
- Stubs doc-only, lib.rs one line, Cargo changes limited to rustix features + `sha2.workspace` (lock unchanged).
- Tests meaningful (live round-trip with model equality and render stability, malformed rows, hostile cells, brace bomb).
- Note for the leader: a bare `root`, `none` or `-` Files cell yields an empty glob list (a "no files" claim); P2-3 should treat empty `files` on a row with an owner as non-conflicting only deliberately.

## Rule check P2-1
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | scope as listed, tests green |
| COST | pass | notes cite run-heavy; one test run by reviewer |
| AC-O1 | pass (with finding 1 for the hash path) | round-trip test over 4 boards / 123 rows |
| SEC-O6 | pass (finding 2 hardening) | escaping and ID checks verified in code and tests |

## Round 1 (c5b5d6b)
Verdict: APPROVED. 24/24 `orch::board` tests pass. Files read: board_md.rs diff (only file changed).
- F1 fixed: raw rows are trimmed in `render_table` (non-table raw lines wrapped into a row); new tests hash-match on all four live boards and on a trailing-whitespace raw row.
- F2 fixed: `text_line` backslash-prefixes preamble/notes lines that look like a mark or start with `|`; `read_mark` stops at the table. Forgery test added.
- F3 fixed: `.` segment refused. F4 fixed: 256-glob cap per cell (`push_unique`), boundary tested.
- New, informational: a second table placed in the notes (after a blank line) would now render with `\|` prefixes, i.e. no longer a table; no live board has one.
