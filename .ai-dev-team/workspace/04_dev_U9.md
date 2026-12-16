# U9 — Graphite calmer still (D-UX3-9)

## What changed
- `crates/vr-ide/src/theme/graphite.rs`: accent, syntax, status and surface-tint colours desaturated.
- `crates/vr-ide/src/theme/ansi.rs`: `GRAPHITE_ANSI` desaturated.
- `crates/vr-ide/src/theme.rs`: new test `graphite_palette_stays_desaturated` (helper `hue_sat`).

## Tests added
`theme::tests::graphite_palette_stays_desaturated`: syntax and accent (focus, info) HSL saturation <= 25%; every other painted colour, explorer colours and the 16 ANSI colours <= 35%; no hue in 260-340 degrees (unless saturation < 8%).
Red proof: the old palette (e.g. keyword 0x7aa7d6 at 53%, red 0xe87777 at 71%) fails these limits by reasoning. Run: `cargo check -p vr-ide --all-targets` ok; `cargo test -p vr-ide --lib theme` 54 pass (contrast floors and 256-colour distinctness tests unchanged and green).

## Before -> after (hex, HSL saturation after)
| Role | Before | After | Sat |
|---|---|---|---|
| Keyword/Operator/Tag | 7aa7d6 | 9fb0c4 | 24 |
| String | a5c07a | b9c9a6 | 24 |
| Function/Attribute | d2b27a | bdaf93 | 20 |
| Type | 6fc0b0 | 78a59c | 20 |
| Number/Constant | d08770 | b18f81 | 24 |
| VariableBuiltin | 8fb8c8 | b1cdcc | 22 |
| Property | 9fb4c8 | 878fb5 | 24 |
| Escape | d8a05a | d4cab9 | 24 |
| cyan / info | 7aa7d6 | 95a8bb | 22 |
| accent active/border/focus/read | 5fb3a1 | 76a79d | 22 |
| term | 6f9fd0 | 8fa7c6 | 32 |
| green | 7fb36b | 89ae7a | 24 |
| orange / edit | d9a441 | bda984 | 30 |
| red / sunday | e87777 | c7928e | 34 |
| yellow | f0e0a0 | d8d1b6 | 30 |
| found surface | 40381a | 3c3620 | 30 |
| ANSI red / bright | e87777 / f59a9a | c7928e / d5b1ae | 34 / 32 |
| ANSI green / bright | 8fbf7a / a8d894 | 89ae7a / a9c89d | 24 / 28 |
| ANSI yellow / bright | d7b45f / e8cc82 | bbab81 / d1c5a9 | 30 / 30 |
| ANSI blue / bright | 6f9fd0 / 93bde8 | 899eb3 / b2c2d2 | 22 / 26 |
| ANSI magenta (clay) / bright | b98a6d / d0a58f | ae8e7a / c6ae9f | 24 / 25 |
| ANSI cyan / bright | 6fc0b0 / 92dccd | 85ada5 / b3d0cb | 20 / 24 |
Unchanged (already <= 7% or <= 30%): greys, bg/bar/raised/line/input/picked, comment, dim, note, fg, diff_added, diff_removed, ANSI black/white.
Keyword/string/term were adjusted in lightness so the 256-colour variants stay distinct.

## Snapshots expected to change
None found: no `.snap` file under crates/vr-ide mentions graphite; snapshots are text. If any colour-bearing snapshot renders default-theme RGB it would change; the batch gate will show it.

## Self-review
Only graphite files and the theme test module touched; other themes untouched. Pre-existing rustfmt import-order diff in ansi.rs left alone.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-6 | pass | comments describe behaviour only |
| BASE-38 | pass | no formatter run on the changed files |
| BASE-51 | pass | no mutation experiments |
| COST-5 | pass | nothing left running |
| COST-8 | pass | Edit tool and perl -pi used |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys." | pass | no keys touched |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | limits enforced by code test |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | none named |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | no names removed |
n-a: REAL, EASE (colour tokens only, contrast floors kept by green theme tests) · other BASE and COST rules (no commit, dependency, browser, suite or snapshot work)


## Fix round 1
- Syntax kinds are now told apart by lightness and hue (CIE76 distance >= 10 between each pair of keyword, property, builtin, function, string, number, punctuation, type, escape). Final syntax values (supersede the table above where different): keyword 9fb0c4, property 878fb5, builtin b1cdcc, function/attribute bdaf93, string b9c9a6, number/constant b18f81, type 78a59c, escape d4cab9, punctuation 969da3 (was a0a6ab), comment 8a9096 unchanged. Saturation of each stays <= 25%.
- Property was moved off the near-white/slate band to a cool blue-grey (hue 225) because the existing test requires it to differ from plain text in the 256-colour table; keyword stays at a lightness whose 256-colour pick differs from comment.
- New test `theme::tests::graphite_syntax_kinds_are_told_apart` (Lab distance >= 10). Red before: on 071e297 values keyword/property dE 4.7 and function/escape dE 3.7 fail it (by reasoning from the qc distances); green after.
- `graphite_palette_stays_desaturated` now also covers diff_added_bg, diff_removed_bg, sunday and find_match bg.
- graphite.rs module doc wrapped and the "No glow, no purple" wording restored.
- `cargo test -p vr-ide --lib theme`: 55 passed.

DONE U9
