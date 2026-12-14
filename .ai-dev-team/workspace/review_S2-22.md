# Review S2-22 (design QA + test review)

Diff b5b4e416..05a27040: terminal_full_tests.rs (+260, 5 tests) and 40 goldens. No product code. Compared goldens per state (full, strip, long name, starting, first line, lost reconnecting/offline; 80x24, 160x48; en, vi) against UI spec S6 and §F.

## Findings

[minor] crates/vr-ide/src/terminal_full_tests.rs:~447 (snapshot_ssh_long_name) - the "cuts user@host first" rule is documented in the doc comment but never exercised
Scenario: at 80x24 the whole row ` SSH  customer-portal-production  deploy@host.example` fits, so only "name kept" is shown. A regression in shorten_left (cutting the name first) would pass. The doc comment claims more than the test checks.
Hides a product mismatch: no (no evidence of one), but the rule is untested.
Fix: add one draw at a narrow width (for example 50x24) asserting the row starts with ` SSH  customer-portal-production` and that `deploy@host.example` is cut with `…`. Or reword the comment to "keeps the whole name" and leave the cut rule to a unit test.

[minor] terminal_full_tests.rs (snapshot_ssh_editor_strip) / strip goldens - S6-b explorer `SSH` section with `● web-prod` is absent from the strip goldens
Scenario: the wireframe shows the SSH section under the project tree. The test app never sets the explorer's SSH view (`ex.ssh`), although explorer.rs:121-130 and :229 render the section when it is set. So this is a fixture gap and not a product mismatch. As written, the S6-b golden does not show the layout the spec draws.
Fix: set up the explorer SSH view in this test (as explorer_tests.rs:1881-1960 does), or state that S2-20 owns the section and leave the strip golden as is. The dev's "belongs to S2-20, verify at merge" is acceptable only if S2-20's goldens show it with an SSH tab open. The leader should confirm.

[minor] terminal_full_tests.rs (snapshot_ssh_starting_and_first_line) - weak assertion for "no marker on the second tab"
Scenario: `strip.contains(want) && strip.contains("(2) x")` is true even if both tabs carry `[starting]`. Only the golden (`web-prod [đang khởi động] x  >_ web-prod (2) x`) proves the second tab has none. It also never clears `starting` on the same tab (the real transition on first output).
Fix: assert `!strip.contains("(2) [")`, or after set_starting add the first-line call on the same tab and snapshot it.

[minor] status bar `2/2 · 160×48` at 80x24 (dev finding 1) - the test fixture grid is a fixed 160x48 while the screen is 80x24. It is a fixture artefact. It does not hide a product mismatch (the status bar is the existing focused-terminal one, "unchanged" per S6-b). It does put a misleading size in 8 goldens. Fix: build the grid at the drawn size (take cols/rows from the size) or leave it as is.

[note] dev finding 4 (dim style not visible): text goldens cannot show style. Not a hidden mismatch from this test; a style check would need a buffer-style assertion on the `>_` cell and the starting line (`theme.dim`). Optional.

## Checks
- Full screen S6-a: row 23 ` SSH  web-prod  deploy@host.example ... f11 exit` / `f11 thoát` matches; vi not cut at 80x24.
- Long name S6-c: `>_ customer-portal… x  >_ customer-portal… (2) x` keeps `…` and ` (2)`.
- Starting: dim line `Starting the shell on web-prod…` and the tab marker match S6-a (line is at col 0, spec shows the same for shell rows).
- Lost: banner row 22 and status `reconnecting (2/3)` then `offline` match S6-a; strip `[connection lost]`.
- D-SSH2-54 / D-SSH2-39 d: the tab tests use an already-connected connection (`up()`) and assert no start-failed text; the `[starting]` marker is a tab marker in the connected-then-helper-install case that S6-a still lists. No forbidden "tab shows start-failed" text is asserted. Pass.
- Goldens contain only host.example, deploy, app-01, project-a, web-prod; no real hosts or temp paths seen in the ones read. (qc greps all.)

## Rule check S2-22
| Rule | Result | Evidence |
|---|---|---|
| AC-8 | pass | full, strip, long-name goldens match S6-a/b/c; the explorer part of S6-b is a fixture gap (minor) |
| AC-10 | pass | lost banner and reconnecting/offline goldens |
| SEC-S2-24 | pass | status row from saved fields only; no link or path content |
| SEC-S2-27 | pass | example values only in the goldens read |
| GOLDEN | pass | 40 new goldens; the 4 strip goldens regenerated once after the explorer edit, per notes |
| REAL | pass | real draw path; only remote output is a fake grid |
| USER-13 | pass | no other-project names |
| USER-21 | pass | no user hosts, accounts or projects named |
| BASE-3 | pass | no dead code seen |
| BASE-16 | pass | reuses test_app, draw, row_text, f11, TermTab::fake |

No blocker or major.

APPROVED

## Re-check 1 (d4e4b6e2, diff 05a27040..d4e4b6e2)
Checked on the diff, plus a sample of the regenerated goldens (ssh_strip_en_80x24, ssh_first_line_strip_vi_80x24, ssh_strip_vi_160x48). No new finding.
- Minor 1 (grid size): fixed. The grid is built at the editor area's size (`Snap::new` reads `layout.editor`). The strip test asserts the bar contains the real `cols×rows`. Goldens read `2/2 · 60×22` (80x24) and `120×46` (160x48), which are the editor sizes.
- Minor 2 (explorer SSH section): fixed. `register_snap` sets the explorer SSH view, and the strip test asserts `SSH` and `● web-prod`. The goldens show `SSH  +` and `▸ ● web-prod` (160x48 adds `deploy@host.example`), as S6-b draws it. The `│` column stays aligned.
- Minor 3 (cut order): fixed. The new `ssh_status_row_cuts_user_host_before_the_name` runs at 50x24 in en and vi. It asserts the name is kept whole, `deploy@host.example` is gone, `…` is present and the exit hint is kept. The dev also gave a red proof. The doc comment on the long-name test no longer claims the cut rule.
- Minor 4 (starting marker): fixed in part. The test asserts tab 1 `starting()` and tab 2 not, the marker appears exactly once (`matches(want).count() == 1`), and the strip has `>_ web-prod [starting] x  >_ web-prod (2) x`. The golden agrees. The same-tab [starting] to first-line transition is deferred to the S2-26 leftovers because it needs a product test hook. That is acceptable. The leader must add it to the S2-26 list.
- Coverage grew: the tests now run every size and language for all states. The long-name and status-row text are asserted at 160x48 as well. No goldens contain `/home` or `/tmp`.
- Note: `ssh_strip_*` at 80x24 has the active tab scrolled so that `main.rs` is off the strip in the starting golden. That is the existing overflow rule and is fine.

## Rule check S2-22 re-check 1
| Rule | Result | Evidence |
|---|---|---|
| AC-8 | pass | strip goldens now show the explorer SSH section and real grid size; full and long-name goldens at both sizes |
| AC-10 | pass | lost tests now cover both sizes and use `h-1` / `h-2` rows |
| SEC-S2-24 | pass | status row from saved fields only |
| SEC-S2-27 | pass | example values only; no `/home` or `/tmp` in the goldens |
| GOLDEN | pass | regenerated once after the code was final (per the notes); the sampled goldens match the asserted text |
| REAL | pass | real draw path; the explorer view is set the way explorer_tests does |
| USER-13 / USER-21 | pass | no other-project names |
| BASE-3 / BASE-16 | pass | one `Snap` helper replaces the old helpers; no duplicate left |

APPROVED
