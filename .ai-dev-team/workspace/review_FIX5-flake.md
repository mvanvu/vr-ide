# Review FIX5-FLAKE (18542993, parent 6390cf1f)

## Findings
[minor] .ai-dev-team/workspace/qa-artifacts/FIX5-flake/{orig.rs,fixed.rs} - source copies left in qa-artifacts (BASE-46)
Scenario: the experiment is finished, but two copies of the test file stay behind and go stale.
Fix: delete `orig.rs` and `fixed.rs` (the logs stay).

No defect in the diff.

## Answers
- Race closed for all three users of the helper (`marked_app` calls at lines 154, 217/245, 401; `marked_term` has no other caller). The title is printed after the whole script, so the condition cannot hold on a half-printed screen.
- No assertion is weaker: the count and Pending checks are kept and a title condition is added.
- The title cannot arrive ahead of the marks. One reader thread parses in byte order; marks are applied (`Feed::mark`) and the title is set (`Listener`) under the emulator lock, and `snapshot_marked` reads grid, title and marks under that same lock.
- No hang: OSC 2 is interpreted by vr-term itself, `/bin/sh` only has to `printf` the bytes. A slow runner or a lost title ends at the 10 s deadline with a panic that prints title and marks.

## Files read
| File | Why |
|---|---|
| crates/vr-ide/src/terminal_marks_tests.rs (diff and file) | the change and its three users |
| crates/vr-term/src/terminal.rs (parts) | lock order of marks, title, snapshot |
| crates/vr-ide/src/commands/terminal.rs (parts) | `draw` refreshes the tab snapshot |
| crates/vr-ide/src/terminal_tests.rs (`draw`) | helper |
| workspace/04_dev_FIX5-flake.md, qa-artifacts/FIX5-flake/*.log (summaries), FIX5-rules.md | notes, evidence, rules |

## Rule check TFIX5-FLAKE
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff is one test file |
| BASE-6 | pass | comments read in the diff: short, English, no history |
| BASE-7 | pass | one commit, imperative message, author mvanvu, no attribution |
| BASE-12 | pass | the diff and the notes show nothing written outside the repository |
| BASE-16 | pass | notes `## Reuse`; reuses the grid title, one constant |
| BASE-20 | n-a | nothing removed |
| BASE-22 | pass | `PRINTED` sits beside and follows `PROMPT` |
| BASE-42 | pass | no runner setting changed; the 10 s `WAIT` is an existing hang timeout |
| BASE-46 | fail (minor) | source copies in qa-artifacts, see finding; no runtime code changed |
| BASE-56 | pass | one constant and one wait condition |

Tests were not rerun; results come from the logs (red.log fails, delayed-green.log and green.log 9 passed, loop.log 20/20).

APPROVED
