# Review UX3-U10

## Findings
[major] crates/vr-ide/src/config_reload.rs:116 — a leftover `theme = "..."` line blocks every live settings reload
Scenario: user with `theme = "dracula"` in settings.toml edits `tab_width` and saves -> `Settings::load` gives `UnknownSetting` -> `problems` non-empty -> "settings.toml not applied, old values kept" until the user deletes the theme line. Startup is fine (other values apply). The brief requires the old key to warn without stopping other settings.
Fix: in `reload_settings`, treat `ConfigWarning::UnknownSetting` as a warning shown alongside the applied result (apply the file's valid values, notice the unknown key), keeping Malformed/InvalidValue as blocking. No retired-name list needed. Add a test with `tab_width = 8\ntheme = "dracula"\n`.

[minor] crates/vr-config/tests/config.rs / crates/vr-ide/src/config_reload_tests.rs — no test covers an old `theme = "x"` key (startup: warning + other keys apply; reload). The `bogus = 1` case covers startup only generically.
Fix: add the test above (generic wording, no theme list).

[minor] docs/commands.md:10 — doubled word: line 9 ends "; the", line 10 starts "the numbers of /recent".
Fix: drop one "the".

[minor] crates/vr-ide/src/window_frontend.rs:473 / crates/vr-window/src/app.rs:42,595 — `WindowOptions.dark` and `window_theme(bool)` (with a light branch and test `the_title_bar_theme_follows_the_app_theme`) survive with a constant `dark: true`; only a dark window exists now.
Fix: optional; drop the option and always request the dark title bar (USER-22 spirit), or leave.

## Notes (no finding)
- Graphite values: `git diff 61e3eb7 a309908` of graphite.rs changes only the doc comment, `sunday: Some(0xc7928e)` -> `0xc7928e`, `explorer: None` removed. Colour literals, GRAPHITE_ANSI values and U9 tests (`graphite_palette_stays_desaturated`, `graphite_syntax_kinds_are_told_apart`) kept.
- Colour depth: `Theme::with_depth(depth)` + `ColorDepth` untouched; depth tests (`without_true_colour_only_indexed_colours_are_used`, contrast in both depths) kept.
- USER-22 grep (synthwave, dracula, "dark", "light", Theme::named, THEMES, /theme, set_theme, window_dark, syntax_on_highlight, theme_name, bad_theme, unknown_theme, theme_session, theme_not_one_of) outside .ai-dev-team and .snap: zero hits (only unrelated `Context::from_name`, `Capture::from_name`; remaining "theme" words are generic prose). `window_theme`/`dark` is the only residue (minor above).
- GOLDEN-1: 12 snapshots deleted, all justified: 3 `render_slash_error_*` (test now types `/eol pink`; same names recreated at gate) and 9 `welcome_w1_styles_{synthwave,dark,light}_vi_*` (per-theme variants; new `welcome_w1_styles_vi_*` appear at gate). Notes list 10 text/colour snapshot mismatches (welcome/calendar, `render_slash_mode`) to accept at the gate; the colour diffs come from `block_edge` now using `p.today.bg` instead of the Sunday colour (an intended fix, not a U9 value change). Gate must compare each against the old image before accepting.
- Welcome palette for graphite equals the base behaviour (today fill = button_selected.bg, sunday = 0xc7928e, warn/dim replace orange/hour_span, same values for non-ANSI colours).
- Scope: slash.rs, i18n, place_table, window files, docs all theme-related; no unrelated change. Comments current.

## Rule check U10
| Rule | Status | Evidence |
|---|---|---|
| USER-22 | pass | grep zero hits; i18n keys, docs, README, settings key, tests removed; `dark: true`/`window_theme` residue filed minor |
| BASE-4 | pass | only theme removal and merge resolution |
| BASE-6 | pass | comments reworded (graphite.rs, ansi.rs, palette.rs, welcome.rs) |
| USER-13 | pass | no model decision paths added |
| USER-21 | pass | no other project/host names |
| GOLDEN-1 | pass | 12 deletions listed and justified; 10 changed pending gate comparison |
| behaviour kept (graphite = U9) | pass | graphite.rs diff colour-neutral |
| old theme key tolerated | partial | startup ok; live reload blocked (major) |

## Files read
graphite.rs, palette.rs, ansi.rs, welcome.rs, welcome_calendar.rs (diff), settings.rs (load), config_reload.rs, slash.rs, window_frontend.rs, vr-window app.rs, i18n en/vi, docs/commands.md, docs/languages.md, theme.rs (greps), 04_dev_U10.md.

## Re-check fix round 1
- MAJOR leftover theme key blocks reload: closed. config_reload.rs:118-138 partitions warnings; only UnknownSetting goes to `warn` and the reload continues; every other ConfigWarning (Malformed, InvalidValue, Io, ...) stays in `problems` and still returns before any change (config_reload.rs:126-131). Test config_reload_tests.rs bad-file case keeps toml syntax and out-of-range value refusals.
- Missing test for old key: closed. vr-config/tests/config.rs:875 (one UnknownSetting "theme", other values apply) and config_reload_tests.rs:365 (rest applies, no error, warning notice names theme).
- Docs double "the": closed (docs/commands.md:8-9). Line 9 is now long but reads fine (nit, not filed).
- Dead WindowOptions.dark / window_theme: closed. Removed from app.rs, window_frontend.rs and the test; title bar fixed to Dark. Grep of window_theme, options.dark, theme key, dracula in code/docs outside .ai-dev-team: zero hits.
- Warning once: the warning is emitted per settings-file event (save or external write) while the key remains, not in a loop; the reload does not rewrite the file. An unrelated edit that leaves the key re-warns, which is acceptable.
- Side effect (note, not filed): a typo'd `[remote]` key (remote.instal) is now also a warning with the reload applying the rest, consistent with startup behaviour.
- GOLDEN-1: no snapshot changes in this diff.

## Rule check
| Rule | Status | Evidence |
|---|---|---|
| GOLDEN-1 | pass | no snapshot files in 41e7ab9 |
| USER-22 | pass | grep zero hits; dark option and window_theme removed |
| BASE correctness | pass | real errors still refuse reload; unknown keys warn |

APPROVED U10
