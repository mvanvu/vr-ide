# Review V1 — stacked Vietnamese marks (code + design QA)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.
Skills loaded: ai-dev-team:code-review-checklist (ui-ux-design design QA judged from the before/after screenshots; terminal UI, no UI spec section beyond AC-21).

Scope: `git -C .claude/worktrees/v1 show HEAD` (5d4afa9).

## Files read
- crates/vr-window/src/font.rs — read (whole diff + `apply`, `glyph`, `shape`, `resolve_family`)
- crates/vr-window/src/backend/tests.rs — read
- Followed: backend.rs `paint` / `cell_width` (the clip and ForcedWidth); crates/vr-ide/src/window_frontend_tests.rs (cell-size assertions are relative, unaffected)

## What holds
- Root cause is right: the GUI before/after zooms show "bâm … â â â" → "bấm … ấ ầ ẩ ẫ" in both the editor and the terminal, and the cell clip in `paint` explains why the acute vanished. This agrees with F1 ("clipped") and adds the right detail: the acute lands in the next cell.
- The fallback choice depends only on (cluster, style, config). The cache is cleared in `apply`, so the cache key does not need the fallback, and nothing runs per frame. `apply` costs 1.9 ms → 73 ms per font change in a debug build (my probe), and only on a font change.
- The red test is real: on master the first assertion to fail is the `assert_ne`, because the clipped ấ cell equals the â cell. The sweep tests glyph images against the cell and is not tautological. 19→20 and 38→40 come from the probe ink.
- D84: the cell width is still `round(advance)`.

## Findings

[major] crates/vr-window/src/font.rs:487-523 (`reach_cell_edges`) — box junctions no longer line up with lines, and half blocks leave gaps
Scenario: I ran a probe (`qa-artifacts/V1/review-probe.rs`, in a copy of the tree) that compares the rows of the arm in the right-most column of each junction with the rows of the line glyph, on master and on V1.
- Master: 0 mismatches for junctions.
- V1, 14 pt at 1.0 / 1.2: `─[13]` vs `├[12,13]` / `┼[12,13]`, `═[11,12,14,15]` vs `╠[10,11,14,15]`, `━[12..14]` vs `┣[11..14]`. The same at 28 and 40 pt, and at line height 1.5 for every size including corners (`16pt x1.5 ─[15,16] vs ┌[16,17]`).
- Cause: the stretch resamples the whole glyph by nearest row, so interior rows (the arms) move or double, while `─`/`═` are not stretched.
- Upper half block `▀` also stopped reaching the cell top. Master: rows -1/-2 at 9/11/12/14 pt. V1: it starts at row 2 at 9, 16, 20 and 40 pt and row 1 at 11 pt (the default). Its top is a pixel off `█`'s, so `top - baseline <= box_top` is false and it is never stretched.
- What the user sees: tree views, `╠═` tables, lazygit/htop borders and half-block graphics (btop, image previews) show steps and horizontal stripes at the default and common sizes. AC-21's cell growth caused this; the screenshot's box line is a single row, so it could not show it.
Fix:
- Do not resample. Keep every source row at its absolute position, and fill the new rows above with copies of the first row and below with copies of the last row (box/block glyphs are vertically uniform at their edges).
- Treat an edge as "reaching the box" within 2 px, or test each glyph against its own font-box edge, so `▀ ▄ ▌ ▐ ▔ ▁` and the powerline glyphs qualify.
- Add a test that the arm rows of `├┼╠┣┌└` equal the rows of `─═━` at every SIZES × {0.8, 1.0, 1.2, 1.5}, and that `▀` starts at row 0 and `▄` ends at the cell height.

[minor] crates/vr-window/src/backend/tests.rs:78,432 — the expected cell height now depends on which fallback fonts are installed
Scenario: 20/40 holds only when Liberation Mono is installed. With only Noto Sans Mono it is about 26 (developer's own figure), and with no fallback `stack_strays` sets it. A CI image without Liberation fails these tests.
Fix: assert `>= 19` plus "holds the probe ink", or skip the exact value when Liberation is missing.

[minor, uncertain] crates/vr-window/src/font.rs:409-432 — on a machine whose only fitting fallback is Noto Sans Mono, every row grows by about 37% (12 pt: 19→26), even for users who never type Vietnamese
Scenario: no Liberation Mono installed → the `shortest` fallback is Noto → `probe_ink` grows the cell. This also happens with Noto Sans Mono as the configured family. Depends on installed fonts I have not seen.
Fix options for the user:
(a) accept it;
(b) shrink a fallback glyph vertically into the line box, as `fit_width` does horizontally (cost: slightly smaller stacked letters);
(c) leave fallback glyphs out of the probe and give them only the space above the box.

[minor] crates/vr-window/src/font.rs:532-536 — fallbacks after MONOSPACE_CANDIDATES come in `db.faces()` load order (directory order), so the choice can differ between machines with the same fonts
Fix: sort the non-candidate monospaced names before truncating to MAX_FALLBACKS.

[minor] crates/vr-window/src/font.rs:399 — `box_width` uses `cluster.width()`, but `paint` honours `CellDiffOption::ForcedWidth`
Scenario: a cell forced to width 2 whose symbol has width 1 gets its fallback glyph narrowed into one cell.
Fix: pass the cell width from `paint`, or accept it as a known limit.

[minor] crates/vr-window/src/backend/tests.rs:852 — BASE-6: the test's doc comment tells the bug's history ("The user's bug (V1) … showed as bâm")
Fix: state the behaviour: "a letter with stacked marks draws its top mark even when the font lacks the precomposed glyph".

## Rule check V1
| Rule | Result | Evidence |
|---|---|---|
| AC-21 | pass | stacked letters whole in the editor and terminal (after.png, after-term-zoom.png vs before*); `stacked_vietnamese_marks_differ_from_the_lower_mark_alone` fails on master at the `assert_ne`; sweep over 6–40 pt × 0.5–4.0 × scale 1–2 |
| D83 | pass | the user's flow driven on a real GUI build, before/after screenshots |
| D84 | pass | `width = round(advance)` unchanged, font.rs:368 |
| BASE-1 | pass | only font.rs and backend/tests.rs changed |
| BASE-2 | pass | public FontSet/CellMetrics/GlyphImage API unchanged |
| BASE-6 | fail | bug history in a test doc comment, tests.rs:852 (minor finding) |
| BASE-9 | pass | no input boundary; resample indexes bounded (`src < old_h`, `sx < from`) |
| BASE-16 | pass | reuses MONOSPACE_CANDIDATES and the test helpers; nothing in capabilities.md does this |
| BASE-23 | fail | box/block glyphs across rows (junctions, half blocks) were not covered, and they regressed (major finding above) |
| BASE-25 | pass | guard.log `guard rc=0` |
| BASE-37 | pass | before/after GUI replay with the reporter's text |
| BASE-38 | pass | rustfmt on the 2 files; worktree clean |

Probe evidence: `qa-artifacts/V1/review-probe-after.log` (117 mismatches), `review-probe-before.log` (master: 0 junction mismatches; only `▀` overhanging rows, which the clip hides). Copy of the tree removed; the worktree is untouched.

CHANGES_REQUESTED

## V1 re-check (fix round 1)

Scope: `git -C .claude/worktrees/v1 show HEAD` (a95e93d; the master merge 0f52370 was not reviewed).

### Files read
- crates/vr-window/src/font.rs — read (round diff)
- crates/vr-window/src/backend.rs — read (1 line: `glyph_in(symbol, style, width)`)
- crates/vr-window/src/backend/tests.rs — read

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| [major] `reach_cell_edges` breaks junctions and leaves half-block gaps | fixed | My probe, built in a throwaway copy: 0 junction mismatches (├┼╠┣└┌ vs ─═━) over 11 sizes × 0.5–2.0 (round 0: 87). `▀` starts at row 0 at every config. What the probe still prints is `▄` reaching the cell bottom or past it (clipped, correct), plus the 1-row ▀/▄ overlap at 14 pt that master already had. GUI round1/*-term-zoom.png: boxes join across 4 rows, █ column solid. New tests `box_junction_arms_line_up_with_the_lines` and `box_and_block_glyphs_touch_the_cell_edges` cover 7 line heights. |
| [minor] expected 20/40 depend on installed fonts | fixed | `>= 19` / `2*small-1 <= big` plus `assert_holds_tall_letters` |
| [minor, uncertain] Noto-only machine grows rows | fixed by D86 | `probe_ink` counts only glyphs the configured family draws itself (`shape` → `own`). `fallback_families_never_change_the_cell_size` compares the full font database with one that holds only the configured family, so the check works on any machine. 14 pt × 1.5 pitch 28 = round(18.67 × 1.5). |
| [minor] fallback order from load order | fixed | `order_fallbacks` sorts the names that are not candidates; unit test with injected order |
| [minor] ForcedWidth ignored | fixed | `glyph_in(.., cells)`, cache slot = style \| (cells-1)<<2, `Entry` 8 slots, ascii 128×8, all emptied in `apply`; backend test red by mutation |
| [minor] BASE-6 doc comment | fixed | tests.rs:872 states behaviour |

### New code judged
- `fit_height`:
  - It moves the ink into the cell when the ink fits, and squashes it by area averaging only when the ink is taller than the whole cell.
  - Each image (letter, marks) is mapped through the same y-scale, so marks keep their order. `resample` gets the right stride for colour images.
  - On this machine nothing is squashed: the drawn stacked letters are 14–20 px in 19–24 px cells.
  - The squash path is reached only on a machine where no fallback fits. It is unit-tested, and it is a sensible last resort.
- Per-cell-count cache: correct, and bounded by the same CACHE_LIMIT. Only the slots in use are filled.
- `reach_cell_edges` row copying: interior rows stay where they are. A faint edge row takes the solid row next to it. Diagonals are excluded. Shade glyphs ░▒▓ repeat their edge row when the cell is taller than the font box, which can give a faint stripe. That is cosmetic and below threshold, so not filed.

### Findings
[minor] crates/vr-window/src/font.rs:413-427 — the first fallback that fits is now chosen by the cell, so the stacked letters on this machine probably come from Noto Sans Mono, not Liberation Mono as the notes say. They look lighter than the letters DejaVu draws itself (ậ ằ ặ ệ ộ look heavier in round1/14pt-1.5-term-zoom.png).
Scenario: the drawn heights do not match Liberation's (11 pt ấ: Liberation 11 rows, drawn 15), which points to Noto, listed before Liberation. A word like "tiếng" mixes two stroke weights. Readable, and it is how VTE-style per-cluster fallback looks.
Fix options for the user:
(a) accept it;
(b) prefer the fitting fallback whose stem weight / x-height is closest to the configured family (cost: a measurement per fallback in `apply`);
(c) put Liberation Mono ahead of Noto Sans Mono in the fallback order only (cost: nearly none; Liberation ships on most Linux desktops).
The notes line "Liberation Mono here" should be corrected.

## Rule check V1
| Rule | Result | Evidence |
|---|---|---|
| AC-21 | pass | sweep, bold and backend stacked tests green per round1/test.log (78/78); round1 GUI zooms show every stacked letter whole in both configs |
| D83 | pass | real GUI build, 2 configs |
| D84 | pass | `width = round(advance)` unchanged |
| D86 | pass | `probe_ink` own-glyph filter; `fallback_families_never_change_the_cell_size`; `fit_height`; sorted fallback order |
| BASE-1 | pass | font.rs, backend.rs (1 line), backend/tests.rs |
| BASE-2 | pass | additive `FontSet::glyph_in`; `glyph` unchanged |
| BASE-6 | pass | doc comment fixed; new comments explain why |
| BASE-9 | pass | indexes bounded (`solid` ≤ 1 < rows when rows ≥ 2; resample `sx < from`; `from == 0` guarded) |
| BASE-16 | pass | `narrow` generalised to `resample` instead of a second resampler |
| BASE-23 | pass | junctions and edges over 11 sizes × 7 line heights; forced-width path; D86 on any font set |
| BASE-25 | pass | round1/guard.log `guard rc=0` |
| BASE-37 | pass | GUI replay with the box rows from the review |
| BASE-38 | pass | worktree clean; rustfmt on the changed files only |

Probe logs: `qa-artifacts/V1/review-probe-r1.log`, `review-probe-r1-squash.log`; the copy of the tree was removed and the worktree is untouched.

APPROVED

## Quick pass re-check
Diff read: `git show HEAD` (1b02634), `crates/vr-window/src/font.rs` only - read. Screenshot fallback-weight.png opened: stroke weight even across "tiếng", stacked marks whole, box junctions and full block intact.

Findings
- minor (BASE-6) font.rs:45: a stray paste corrupted the `PROBE` doc comment ("the Viet    for name in preferred.into_iter().chain(rest).chain(others)se letters ..."). It is a comment, so it compiles and behaves the same, but it is garbage in the source. Fix: restore "the Vietnamese letters with marks above ...". The `order_fallbacks` doc (line 772) also still says "the installed known candidates" without naming the Liberation-first rule; add one clause.

Judgement on `FALLBACK_FIRST`
- Absent Liberation: it is not in `candidates` (installed names only), so `preferred` is empty and the order equals the previous one. No regression.
- Primary is Liberation: removed by the existing family dedupe. Primary is another family (Consolas, Menlo, ...): Liberation goes first among fallbacks. Nothing is dropped and the cap and dedupe are unchanged, so only the order of fallbacks changes. Liberation is a regular-weight, widely installed face, so it is no worse than Noto first. A weight-aware choice would be nicer; that is a design preference, not a blocker.
- Deterministic: partition keeps the candidate order, and `others` stays sorted. The cell size path (`probe_ink` own-glyph filter) is untouched, so D86 holds. The test covers the intended order.

## Rule check V1 (quick pass)
| Rule | Result | Evidence |
|---|---|---|
| AC-21 | pass | screenshot: marks whole, weight even; no change to the rendering path |
| D86 | pass | only fallback order changed; cell size, box and block logic untouched; order deterministic |
| BASE-6 | minor | corrupted doc comment at font.rs:45 |

APPROVED (fix the comment at font.rs:45 with the next touch)
