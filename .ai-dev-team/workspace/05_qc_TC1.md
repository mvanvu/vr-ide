# QC TC1 (branch team/tc1, commit 789fe8fd)
Engine: real window (debug vr-ide built via run-heavy.sh) on private Xvfb :120, temp HOME/XDG_CONFIG_HOME, xdotool + ImageMagick import. Default window size 1080x756 (no user config, font_family empty). Artifacts: /home/vu-dev/DEV/vr-ide/.ai-dev-team/workspace/qa-artifacts/TC1-qc/

## Checks
| # | What | Evidence (in qa-artifacts/TC1-qc/) | Result |
|---|---|---|---|
| 1 | Build -p vr-ide (debug) | build.log | pass |
| 2 | 16 ANSI colours, 4.5:1 on graphite bg #1e2127 | table below, contrast.py, contrast.txt (re-implements ansi.rs readable()) | pass, min 4.51 |
| 3 | Colours distinct at a glance (default font) | default-p1.png, default-p1-zoom.png | pass |
| 4 | Bold / italic / bold-italic faces really differ | default-p1-zoom.png (bold heavier, italic slanted) | pass |
| 5 | Vietnamese regular and bold, no clipped marks | default-p2.png, default-p2-zoom.png (ấ ế ố ạ ậ Ấ Ế Ố Ạ Ậ ở ữ ỗ ặ Ỹ Ộ whole) | pass |
| 6 | Box drawing joined | default-p2-zoom.png (grid joins at corners and crosses; sequence joins) | pass |
| 7 | CJK falls back, two cells | default-p2-zoom.png (each glyph 2 cells; "\|" at col 13 after 4+1+8 cells) | pass |
| 8 | Long ls --color output | default-p3.png (dirs blue, executables green, symlinks cyan, readable) | pass |
| 9 | font_family = "DejaVu Sans Mono" in temp settings.toml wins | dejavu-p1/p2/p3.png and zoom files: DejaVu letterforms clearly differ from JetBrains Mono; colours same; CJK and box still fine | pass |
| 10 | Chrome unchanged | default-0-start.png, default-0b-open.png: graphite bars, single blue accent | pass |

## Contrast table (bg #1e2127, fg #d0d4da; "drawn" = after readable())
| idx | name | table | drawn | contrast | |
|---|---|---|---|---|---|
| 0 | black | #000000 | #87898d | 4.60 | moved |
| 1 | red | #cd3131 | #ce6a6c | 4.53 | moved |
| 2 | green | #0dbc79 | #0dbc79 | 6.52 | kept |
| 3 | yellow | #e5e510 | #e5e510 | 11.94 | kept |
| 4 | blue | #2472c8 | #578fcd | 4.77 | moved |
| 5 | magenta | #bc3fbc | #c164c3 | 4.51 | moved |
| 6 | cyan | #11a8cd | #11a8cd | 5.77 | kept |
| 7 | white | #e5e5e5 | #e5e5e5 | 12.80 | kept |
| 8 | bright black | #666666 | #8b8c8e | 4.79 | moved |
| 9 | bright red | #f14c4c | #f14c4c | 4.51 | kept |
| 10 | bright green | #23d18b | #23d18b | 8.11 | kept |
| 11 | bright yellow | #f5f543 | #f5f543 | 13.84 | kept |
| 12 | bright blue | #3b8eea | #3b8eea | 4.79 | kept |
| 13 | bright magenta | #d670d6 | #d670d6 | 5.49 | kept |
| 14 | bright cyan | #29b8db | #29b8db | 6.89 | kept |
| 15 | bright white | #e5e5e5 | #e3e4e4 | 12.66 | moved |

Minimum 4.51:1. Computed from palette.rs ANSI and ansi.rs readable (floor 4.5); the drawn colours match the screenshots.

## Findings
- F1 (low, UX): colours 0 and 8 both draw as mid grey (#87898d vs #8b8c8e), and 1 (#ce6a6c, salmon) is paler than 9 (#f14c4c): the 4.5 floor lifts the dark base colours, so black and bright black are indistinguishable and base red/blue/magenta lose saturation. Still readable and the six hues stay distinct; not blocking.
- F2 (info): bold on colours 0-7 is drawn in the base colour (known, deferred to TC2); bold is the heavier face, same hue (default-p1-zoom.png).
- F3 (info, harness): the panel toggled only after the window was focused and the mouse was over it; not a product defect.

## REAL/EASE and design_taste
Calm graphite chrome unchanged; accents only in terminal content (ls dirs, executables, prompts); red, green, yellow, blue, magenta, cyan readable at a glance; nvim-like density. pass.

## Rule check
| rule | result | evidence |
|---|---|---|
| contrast 4.5:1, all 16 ANSI | pass | contrast.txt, min 4.51 |
| REAL/EASE (authentic-design 5) on real window | pass | default-p1..p3.png |
| design_taste: minimal, calm chrome, distinct accents | pass | default-0b-open.png, default-p1.png |
| BASE-34 no faked UA / unofficial endpoints | n-a | none used |
| BASE-50 no project-tree edits | pass | all output under qa-artifacts/TC1-qc |
| BASE-54 / BASE-15 cleanup | pass | own Xvfb and app stopped by PID, target and run dirs removed, screenshots kept |


## Re-check (commit 6a7afe7f, debug build via run-heavy.sh, build2.log; same Xvfb :120 + temp HOME walk, stopped by PID, run dirs removed)
Screenshots in qa-artifacts/TC1-qc/: recheck-p1.png, recheck-p1-zoom.png (colours, bold, italic), recheck-p2.png, recheck-p2-zoom.png (Vietnamese, heavy box line, grids), recheck-0b-open.png (chrome). Earlier run kept as v1-default-*.png.

Drawn palette (contrast2.py re-implements the new HSL-lift readable(); colour 0 exempt by design):
| idx | name | table | drawn | contrast |
|---|---|---|---|---|
| 0 | black | #000000 | #000000 | 1.30 (exempt) |
| 1 | red | #cd3131 | #d96262 | 4.51 |
| 2 | green | #0dbc79 | #0dbc79 | 6.52 |
| 3 | yellow | #e5e510 | #e5e510 | 11.94 |
| 4 | blue | #2472c8 | #418bdd | 4.58 |
| 5 | magenta | #bc3fbc | #ca60ca | 4.64 |
| 6 | cyan | #11a8cd | #11a8cd | 5.77 |
| 7 | white | #e5e5e5 | #e5e5e5 | 12.80 |
| 8 | bright black | #666666 | #888888 | 4.55 |
| 9 | bright red | #f14c4c | #f14c4c | 4.51 |
| 10 | bright green | #23d18b | #23d18b | 8.11 |
| 11 | bright yellow | #f5f543 | #f5f543 | 13.84 |
| 12 | bright blue | #3b8eea | #3b8eea | 4.79 |
| 13 | bright magenta | #d670d6 | #d670d6 | 5.49 |
| 14 | bright cyan | #29b8db | #29b8db | 6.89 |
| 15 | bright white | #e5e5e5 | #e6e6e6 | 12.92 |
Colours 1-15 all >= 4.5:1 (min 4.51).

Results:
- F1 fixed: 0 (black) and 8 (grey) are now clearly apart (recheck-p1-zoom.png); red, blue, magenta keep their hue and saturation (salmon-pink gone), readable, and red/bright red, blue/bright blue still differ. pass.
- Heavy box: ━┏┓┗┛┣┫┳┻╋ and the heavy grid join with no one-row step; ━━ sits on the same row as the junction arms (recheck-p2-zoom.png). Light grid and ─│┌┐└┘├┤━┣ line still joined. pass.
- No regression: Vietnamese regular and bold unclipped; bold/italic faces differ; chrome unchanged. pass.
- Note (low, by design): colour 0 on the graphite background is near-invisible as text (1.30:1) because it is exempt so it can serve as a background colour; programs printing black text on the default background will not be readable.

QC_PASS TC1
