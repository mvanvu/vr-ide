# Review F1 — terminal.full_screen on f11

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

Verdict: APPROVED

## Findings
[minor] crates/vr-ide/src/terminal_full_tests.rs:186 — leaving f11 full screen through the palette is not tested
Scenario: --tui host keeps F11, user opens f1 while the tab is full and runs "Toggle Full Screen" to leave. has_focus uses palette.prev_focus, so sync_full should not end the mode and the toggle should leave. The test only enters/leaves by run_command with no palette open, so this path is unproven (uncertain, code reads correct).
Fix: add a test: f11 → app.palette opened → run the palette item → assert !full_screen and the layout restored.

[minor] crates/vr-ide/src/ui/ssh_view.rs:58 — exited tab shows the exit state twice in full screen
Scenario: exited htop tab in full screen: grid row " [process exited 3] — Enter to restart, ctrl+w to close" and status row "TERM htop [exited 3]". Redundant but nothing clips (80x24 and 120x40 checked).
Fix: optional; drop the status-row suffix or leave it.

## Judgement of the developer's choices
- SSH row `f11 exit` replacing "ctrl+` editor": accepted. f11 is the single exit for every full screen (D118-1), SEC-S12 target text is still from the validated target and badge, and ctrl+` still hides the panel (documented in README). Cost: the row no longer names ctrl+`; the user can read it in docs. The SSH-login f11 leaves to the shown panel, not to the editor — consistent with FR-25 having no prior layout.
- Full screen outliving the program exit (f11 mode only): accepted. The user sees the exit line, Enter restarts, f11/ctrl+w leave; an SSH-login full screen still ends with its session (full_ssh). No state is stuck: sync_full/hide/leave_full all end it.

## Design QA (renders in qa-artifacts/F1, dark and light, 120x40 and 80x24; panel and full and exited-vi)
Status row is one row, badge TERM + title + right-aligned `f11 exit` (vi `f11 thoát`), nothing overflows, long title cut before the hint (code: shorten_left, hint outranks title), vi diacritics and wide chars aligned. No blocker/major.

## Files read
README.md, docs/keymap.md (diff, read); crates/vr-config/defaults/keymap.toml (read); crates/vr-config/tests/config.rs, crates/vr-ide/src/app_tests.rs, ssh_tests.rs (read via grep/snapshot only — skipped line-by-line: test code, tests named in notes exist); crates/vr-ide/src/app.rs (comment only, read); commands/terminal.rs (read); i18n/en.toml, vi.toml (read); lib.rs, place_table.rs (read); ui/mod.rs, ui/ssh_view.rs (read); terminal_full_tests.rs (read test list and key tests); snapshots (ssh_full_screen_60x8 read, others skipped — generated, render .txt compared).

## Rule check F1
| Rule | Result | Note |
|---|---|---|
| AC-F1 | pass | toggle_full / leave_full restore panel visibility and focus (full_from); tests ac_f1_* |
| AC-F2 | pass | one key f11 in global and [terminal], place_table row, docs/keymap.md, KEYSET updated |
| AC-F3 | pass | tab switch and non-last close keep full (end_ssh_full only ends SSH-login mode); last close hides; pty resized each frame |
| AC-F4 | pass | no tab: single deduped notice; SSH auto full screen kept |
| USER-5 | pass | one key per command; f11 not a desktop key; --tui via f1 palette (item listed with keys f11) |
| USER-2 | pass | terminal renders present for both sizes and themes |
| BASE-25 | pass | guard commands quoted as written in notes, logs guard-fmt.log / guard-clippy.log exist, exit 0 |
| BASE-51 | pass | red-proof copy terminal_full_tests.rs.before-dumper exists in qa-artifacts/F1; dumper removed (no f1_dump in diff) |
| BASE-24 | pass | nothing staged or committed (git status: unstaged M and ??) |
| USER-13 | pass | code decides restore, keep/end, sizing; no model involved |

## Re-check quick pass 1
Verdict: APPROVED

- terminal_full_tests.rs:214 `the_palette_leaves_terminal_full_screen`: drives the real path (f11, f1, typed filter, asserts the selected item is `terminal.full_screen`, Enter), asserts not full and the earlier panel rect is back. Earlier minor 1 fixed.
- ui/ssh_view.rs: plain tab now `t.title().to_string()`; the exit suffix and the `TermStatus` import are gone, nothing else changed in the function (hint, count and shorten_left logic untouched). Earlier minor 2 fixed; the exit state still shows once, in the grid row.
- Missing exited-tab test: minor, not blocking. The removed suffix is covered by the grid row, but the developer's decision "f11 full screen outlives the program's exit" (sync_full does not end it for a non-SSH tab) now has no test, so a later change to `full_applies` could end it silently. Suggested (optional): one test that exits the active tab's program while full and asserts `full_screen` stays true.
- No new findings.
