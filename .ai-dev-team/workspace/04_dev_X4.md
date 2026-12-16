# X4 — bundled icon-font subset and glyph drawing (worktree .worktrees/x4, branch team/x4, base 41e7ab9)

## Files
- assets/fonts/VrIdeIcons.ttf (new, 8480 bytes)
- assets/fonts/VrIdeIcons-LICENSE.txt (new, MIT text from the Nerd Fonts release)
- crates/vr-window/src/icons.rs (new: embedded font, FAMILY, codepoint consts, `ALL` table, `is_icon`)
- crates/vr-window/src/lib.rs (`pub mod icons;`)
- crates/vr-window/src/font.rs (font loaded into the db in `system_database`; `FontSet::icon`; icon face excluded from the monospace fallback list; tests in `icon_tests`)
- packaging/deb/copyright, README.md (licence listing)
Not touched: app.rs, backend.rs, crates/vr-ide.

## Source and licence
NerdFontsSymbolsOnly.zip from the official ryanoasis/nerd-fonts GitHub release (latest), `SymbolsNerdFontMono-Regular.ttf` (3.0 MB) subset with fonttools pyftsubset (venv in qa-artifacts/X4/venv): 24 codepoints, no layout features, no hinting, GSUB/GPOS/GDEF/kern/DSIG dropped, name table kept (fontdb needs the family name "Symbols Nerd Font Mono"). Licence: MIT (Nerd Fonts, Ryan L McIntyre; the Seti/Devicons glyphs are MIT too), text in assets/fonts/VrIdeIcons-LICENSE.txt, listed in packaging/deb/copyright and README "License". Font ships inside the binary via include_bytes!: no install step, nothing written to the system (USER-4). Size growth: 8480 bytes.

## Codepoint table (name → codepoint → file kinds)
| name | codepoint | kinds |
|---|---|---|
| RUST | U+E68B | .rs |
| C | U+E649 | .c .h |
| CPP | U+E646 | .cpp .cc .hpp |
| GO | U+E627 | .go |
| JAVA | U+E66D | .java |
| PYTHON | U+E606 | .py |
| JAVASCRIPT | U+E60C | .js .mjs |
| TYPESCRIPT | U+E628 | .ts .tsx |
| HTML | U+E60E | .html |
| CSS | U+E614 | .css .scss |
| SHELL | U+E691 | .sh .bash |
| MARKDOWN | U+E609 | .md |
| JSON | U+E80B | .json |
| CONFIG (gear) | U+E615 | .toml, other config |
| YAML | U+E6A8 | .yml .yaml |
| DOCKER | U+E650 | Dockerfile |
| GIT | U+E702 | .gitignore, .gitattributes |
| LOCK | U+E672 | *.lock |
| IMAGE | U+E60D | .png .jpg .svg |
| AUDIO | U+E638 | .mp3 .wav |
| VIDEO | U+E69F | .mp4 .mkv |
| ARCHIVE | U+E6AA | .zip .tar .gz |
| TEXT | U+E64E | .txt, docs |
| FILE | U+E612 | any other file |

## Behaviour
`FontSet::rasterize` draws an icon cluster (exactly one of `icons::ALL`) from the bundled face: shaped at a size whose advance equals the cell width (the Mono face advances one em), centred vertically, then `fit_width`/`fit_height` as a guard, so the ink stays in one cell at every scale. The face holds only the 24 PUA codepoints, so it cannot shadow any letter; it is also filtered out of the monospace fallback list so the fallback order and cell metrics are unchanged. If the primary family is a Nerd Font nothing changes for other glyphs.

## Tests (cargo test -p vr-window: 97 passed, 0 failed; cargo check -p vr-window --all-targets clean)
- font::icon_tests::every_icon_draws_ink_inside_one_cell — each of the 24 codepoints at scale 1.0/1.5/2.0, db with no installed copy of the family: non-empty, non-blank, x within 0..cell width, y within 0..cell height.
- font::icon_tests::the_icon_face_does_not_change_how_text_is_drawn — a, M, g, ấ, →, 你 render identically and metrics are equal with and without the icon face.
- font::icon_tests::the_window_loads_the_bundled_icon_face — `system_database()` holds a binary face of the family.

## Red proof
Copy of font.rs saved to qa-artifacts/X4/font.rs.orig; mutation: removed the `db.load_font_data(...)` line and the bundled load in the test helper: `the_window_loads_the_bundled_icon_face` and `every_icon_draws_ink_inside_one_cell` FAILED. Restored with cp, `cmp` identical, suite green again.

Note: this machine has Symbols Nerd Font Mono installed under ~/.local/share/fonts, so the tests exclude every installed copy of the family to prove the bundled face alone is enough.

## Self-review
- Font is only reachable for the 24 PUA codepoints; letters unchanged (test).
- Cell metrics unaffected (fallback list excludes the face; existing test fallback_families_never_change_the_cell_size passes).
- Icons are drawn at about 0.6 em (cell width), so they look smaller than a Nerd-Font-in-two-cells icon; a deliberate trade for no overlap. A later task may scale up if the cell is wide.
- rustfmt run only on icons.rs and font.rs (BASE-38).
- Mapping from file kind to these codepoints is left to vr-ide (not done here).

Rule compliance for the whole task: see the table under Fix round 2 (one table per notes file).

## Fix round 1
QC M1 (icons small, left-aligned). Change in crates/vr-window/src/font.rs `FontSet::icon`: the glyph is shaped at `ICON_HEIGHT` (1.0) x cell height instead of one cell width, narrowed to the cell width when wider (existing `fit_width`), then centred horizontally and vertically in the cell. 0.85 was tried first and failed the new height assertion (typescript 15 of 26 px), so 1.0.
Test: `font::icon_tests::every_icon_draws_ink_inside_one_cell` now also asserts ink is centred within 1 px and ink height >= 0.6 of the cell height at scales 1.0/1.5/2.0 (bounds assertions kept). Red: with ICON_HEIGHT 0.3 it FAILED ("rust: ink height 7 of 18"); green at 1.0: `cargo test -p vr-window` 97 passed, 0 failed.
Look: qa-artifacts/X4/icons-11pt.png and icons-14pt.png (raster of all 24 icons from a temporary test, since removed; font.rs restored from qa-artifacts/X4/font.new with cmp). Icons now fill the cell and are centred; the price is a horizontal squash (glyphs are about square, cells about 0.5 as wide as tall), so they read as tall narrow shapes; rust, go, json, yaml, archive remain distinguishable by shape in the PNG.
Rule compliance unchanged (BASE-51: font.rs copies in qa-artifacts/X4, restored, cmp identical; BASE-38: rustfmt on font.rs only; COST-5: nothing running).

## Fix round 2
QC H1 (round-1 icons squashed ~1:2.5 and clipped at the cell edge). Uniform scale only.

### Failure cases (before coding)
- Non-uniform scaling: any narrow/squash step after shaping (round 1: shape at cell height, then `fit_width`).
- Clipping: ink rows at y = 0 or y = cell height - 1, or an image box past the cell, cut by the clip.
- Overlap into the next cell: ink or image box past the box width.
- Rasterising rounds the ink one pixel past the exact scale (seen: rust at 9 px em is 10 columns).
- Thin glyphs (yaml "!", shell "$") are height-limited; wide ones (typescript, docker) width-limited.

### Change (crates/vr-window/src/font.rs only)
- `FontSet::icon`: shapes the glyph at cell height, measures its ink box (pixels with coverage), sets px = px × min(box width / ink width, ICON_HEIGHT × cell height / ink height), and shapes again at that size, so the outline is scaled by the rasteriser itself, never resampled. If rounding puts the ink a pixel past the box, px shrinks by 1 until it fits (at most 8 tries). Then the ink box is centred both ways and every image cropped to the box (`crop`: only empty borders of the rasterised image are cut, the ink already fits).
- `ICON_HEIGHT` 1.0 -> 0.9: the vertical margin keeps ink off the top and bottom rows.
- New helpers: `FontSet::icon_at` (shape from the bundled face at a size), `ink_box`, `crop`. `fit_width`/`fit_height` are no longer used for icons (still used for fallback letters).
- `box_width` is one or two cells, so `glyph_in(cluster, style, 2)` already draws an icon at two-cell width with the same uniform scale and centring.

### Tests (font::icon_tests)
- `every_icon_keeps_the_aspect_of_its_outline` (new, a): ink aspect within 15% of the outline's aspect (outline shaped at 400 px), at scales 1.0/1.5/2.0. Aspect is measured as sqrt(var x / var y) of the coverage, less the 1/12 px² a one-pixel box adds to each variance: a bounding box of a 6-9 px glyph moves by a whole pixel with the subpixel phase (typescript measured 9x7 vs 10x6 at the same size), which alone is >15%. Largest deviation now 9.2% (docker at 1.5), median <3%.
- `no_icon_inks_the_top_or_bottom_row_of_its_cell` (new, b): no pixel with coverage in row 0 or the last row.
- `every_icon_draws_ink_inside_one_cell` (kept, c): image boxes inside the cell; ink centred within 1 px horizontally and now vertically too.
- `every_icon_fills_the_cell_side_that_limits_a_uniform_scale` (replaces the ">= 0.6 cell height" check, c): with the aspect kept, a wide glyph can only reach the cell width and a tall one only 0.9 of the cell height; the test asserts it reaches one of them within 2 px (rounding + antialiased edge). A square glyph in a 9x18 cell is 9 px tall, so 0.6 × 18 cannot hold.

### Red proof
Copy of font.rs before the round in qa-artifacts/X4/font.rs.r2-base; final in qa-artifacts/X4/font.r2-final.
- New tests on the a181df14 code (first run, before the fix): `every_icon_keeps_the_aspect_of_its_outline` FAILED ("rust: ink 9x18 has aspect 0.50, outline 0.99"), `no_icon_inks_the_top_or_bottom_row_of_its_cell` FAILED ("rust: ink rows 0..18 touch the clip of a 18 px cell").
- Final tests with the round-1 `icon` body and ICON_HEIGHT 1.0 swapped back in: same two FAILED ("rust: ink aspect 0.55, outline 1.03"; "rust: ink rows 0..18 ..."). Restored with cp, `cmp` identical.

### Look
qa-artifacts/X4/icons-r2-11pt.png (cell 9x18) and icons-r2-14pt.png (cell 11x22): all 24 icons, each next to an "a" for size, 6x magnified with the cell grid (temporary render test, removed; font.rs restored from font.r2-final, `cmp` identical). Shapes keep their proportions (rust, python, git, json round; $ and ! upright, not stretched), ink centred, nothing touches the top/bottom row or crosses into the next cell. As QC predicted, the size is about the round-0 size: a square icon is one cell wide (9x9 px at 11pt, 11x11 at 14pt); typescript/docker are 9 px wide and 5-7 px tall. Larger icons need two cells (below).

### For X3 (tree icons)
- `FontSet::glyph_in(cluster, style, 2)` draws an icon into a two-cell box with the same uniform scale and centring (box_width = 2 cells): a square icon then reaches 0.9 × cell height (16 px at 11pt). The caller must give the icon two columns in the row (icon cell + its continuation cell) so the next text does not overwrite it. No window API change is needed for that.

### Evidence (final code)
- `run-heavy.sh cargo check --workspace --all-targets`: `Finished dev profile` with no warning or error.
- `run-heavy.sh cargo test -p vr-window`: `test result: ok. 100 passed; 0 failed` (doc tests 0). Full log lines in qa-artifacts/X4/r2-check.log.
- rustfmt run on crates/vr-window/src/font.rs only.

### Self-review
- No non-uniform step remains in the icon path: `fit_width`/`fit_height` are not called for icons; the only geometry ops after shaping are an integer translate and a crop of empty border pixels.
- If 8 shrink steps did not fit (not seen for any of the 24 at 1.0/1.5/2.0), `crop` would cut ink; the tests at three scales guard it.
- Shaper metrics are restored on every path (`icon_at` restores on `None`; `icon` restores after the last shape).
- Icons are small in one cell by nature of uniform scale (cell about 0.5 em wide); the two-cell path is X3's.
- Snapshots changed: none. Files changed: crates/vr-window/src/font.rs only.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: crates/vr-window/src/font.rs only (`FontSet::icon`, its helpers, icon_tests) |
| BASE-3 | pass | new tests failed on a181df14 code (Red proof above) and pass now |
| BASE-4 | pass | trimmed check/test output under Evidence, qa-artifacts/X4/r2-check.log |
| BASE-5 | pass | every cargo command ran through run-heavy.sh (Evidence) |
| BASE-6 | pass | comments describe behaviour only (font.rs `icon`, `crop`, `ink_box`, test `aspect` doc) |
| BASE-14 | pass | check+test ran as one background task, read once after its notification |
| BASE-19 | pass | `## Fix round 2` written in this file during the round |
| BASE-24 | pass | no git add/stash/checkout used; `git status` shows only the modified font.rs |
| BASE-25 | pass | cargo check --workspace --all-targets clean, vr-window tests 100 passed |
| BASE-32 | pass | D-UX4-1 (icons option C, bundled face) kept: icons still come from the bundled face only |
| BASE-38 | pass | rustfmt only on crates/vr-window/src/font.rs |
| BASE-51 | pass | copies font.rs.r2-base, font.r2-wip, font.r2-final in qa-artifacts/X4; debug lines, red-proof swap and render test undone with cp, `cmp` identical to font.r2-final |
| BASE-54 | pass | CARGO_TARGET_DIR and renders in $TEAM_WS/qa-artifacts/X4 |
| BASE-56 | pass | no option or setting added; helpers `icon_at`, `ink_box`, `crop` serve only the icon path |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-5 | pass | nothing left running (background task b6nntju7r completed, exit 0) |
| COST-8 | pass | Edit tool and perl -0pi for edits; batched reads |
| COST-13 | pass | render test and temporary measurement test lived only in the copied file, outputs in qa-artifacts/X4 |
| COST-16 | pass | test output filtered with grep; full summary in r2-check.log |
| COST-26 | pass | ran icon_tests filters, then cargo test -p vr-window only |
| COST-31 | pass | `### Failure cases` written before coding; `### Self-review` above |
| COST-37 | pass | shared target dir qa-artifacts/X4/target reused across runs |
| REAL-1 | pass | all 24 icons rendered at 11pt and 14pt and inspected: qa-artifacts/X4/icons-r2-11pt.png, icons-r2-14pt.png |
| REAL-3 | pass | icons fit one cell with 0.9 height margin, nvim-like density, no row growth (every_icon_draws_ink_inside_one_cell) |
| REAL-5 | pass | one icon set (bundled Nerd Fonts subset), shapes kept (every_icon_keeps_the_aspect_of_its_outline) |
| REAL-13 | pass | ink never on the cell's top/bottom row or past its width (no_icon_inks_the_top_or_bottom_row_of_its_cell, every_icon_draws_ink_inside_one_cell) |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | icon size computed in code from the glyph's ink box and the cell, no tuning constant per icon |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | diff and notes name only vr-ide code and the Nerd Fonts source |
| USER-23 "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning." | pass | icon stays in one cell, no extra space (icons-r2-11pt.png) |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings; vr-ide adapts instead." | pass | font embedded with include_bytes!, loaded with load_font_data; nothing installed (the_window_loads_the_bundled_icon_face) |

n-a: BASE-2 (no API contract) · BASE-7 (no commit; leader commits) · BASE-8 (no dependency) · BASE-9, BASE-21, BASE-29, BASE-40, BASE-41 (no input boundary, secret, browser or outward write) · BASE-10 (merged into COST-26) · BASE-11, BASE-12, BASE-13 (own worktree only, no stash/reset, nothing deleted) · BASE-15 (stopped no process) · BASE-16 (no new feature; helpers reuse `vertical_ink`) · BASE-17 (no toolchain install) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-30, BASE-31, BASE-33, BASE-36, BASE-39, BASE-42, BASE-43, BASE-44, BASE-45, BASE-47, BASE-53, BASE-55 (no new names, entry paths, rewrite, shared data, third-party code, containers, target system, app scope, schema, test settings, access rules, fakes, spec criteria, computed values, stored values or e2e screens) · BASE-34, BASE-35, BASE-37, BASE-46, BASE-48, BASE-49, BASE-50, BASE-52 (no blocked step, repeated user complaint, running-app defect, runtime evidence claim, machine state, program usage, verifier or leader role) · COST-2, COST-3, COST-6, COST-7, COST-10, COST-11, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-28, COST-39 (no browser, polling, audit, e2e, CI, snapshot, merge, full suite, qc or load work; related set is vr-window only) · COST-4, COST-9 (merged) · COST-12, COST-22, COST-27, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-38, COST-40 (leader, reviewer or qc rules) · REAL-2, REAL-4, REAL-6, REAL-7, REAL-8, REAL-9, REAL-10, REAL-11, REAL-12 (no screen, palette, copy, motion, scrollbar, optional content or design source in this glyph task) · USER-5, USER-22, USER-25 (no hotkey, removal or user docs)

DONE X4

## Port onto team/ux4

Cherry-picked d8d28d89, a181df14, 9c411ee6 onto team/ux4 (master 95e8819 + X1a). Conflicts: README.md (kept master's licence text plus X4's one icon-font licence paragraph) and crates/vr-window/src/font.rs (master removed the boxdraw module, so the final font.rs is X4's final icon code without it; tree identical to commit a49a5839). D? (X4): resolved font.rs straight to the final icon code because the intermediate commit is superseded.

Verification (CARGO_TARGET_DIR=qa-artifacts/X4-port/target):
- cargo check --workspace --all-targets: exit 0.
- cargo test -p vr-window: see qa-artifacts/X4-port-test.log (result lines reported to the leader).
No further code changes were needed beyond the conflict resolution.
