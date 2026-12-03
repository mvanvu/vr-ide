# Review P1 (commit 97ce5a5)

## Files read
crates/vr-window/src/input/ime.rs read; crates/vr-window/src/input/ime/tests.rs read; crates/vr-ide/src/ime_paste_tests.rs read; crates/vr-ide/src/lib.rs read.

## Findings
[minor] crates/vr-ide/src/ime_paste_tests.rs:1 - app-side tests do not reproduce the bug on master
Scenario: the tests feed the already-translated key events (`use`, ctrl+shift+v, Enter) to App, so they pass on master too. Only the vr-window tests (`úe`->`use`, hide timings) fail on master.
Fix: say so in the header comment (it is an end-to-end guard of the app half), or drop the claim of reproducing.

[minor] crates/vr-window/src/input/ime.rs:144 - `cleared` has no age limit
Scenario: IME hides "ab" (cleared="ab"), no key, later a separate-`done` commit "x" -> replaced="ab"; a preedit "ab" inside 20 ms of that commit is dropped. Needs a re-sent/identical preedit within 20 ms with no key, so unreachable for a person. The test `a_preedit_the_ime_dropped_earlier...` passes because the commit_done's own empty preedit overwrites `cleared` with None, not because the stale value is excluded.
Fix: optional: store the clear time and ignore `cleared` older than the window, or drop the line from the test's claim.

## Focus answers
- 20 ms window + "commit OR replaced" cannot drop a real new composition: `key()` clears `committed` and `cleared`; a new word needs a key press (past the 20 ms window for a person, and a key the IME does not handle reaches key()). A preedit equal to the replaced text inside 20 ms with no key is not producible by typing (pre-existing rule for `text == preedit` is unchanged in kind).
- Trace "úe" shown -> done: Preedit("") (cleared="úe"), Commit("use") (replaced="úe", cleared taken), Preedit("úe") resend -> dropped. Hide before/after key variants covered; the key then follows with a fresh composing state.
- Other IMEs / X11: no clear before commit -> `shown` fallback; a commit that equals what was shown behaves as before. Other IMEs only differ if they re-send the replaced preedit within 20 ms (same stale case, correct to drop). Disabled resets all state.
- USER-4: no system/app setting touched. USER-13: decision made in code (deterministic window), model not involved.

## Rule check P1
| Rule | Result | Evidence |
|---|---|---|
| AC-P1 | pass | tests `a_paste_chord_that_ends_a_telex_word_goes_out_once_after_the_word` (2 words x 3 hide timings) assert word then one chord; app tests assert terminal/AI get it once. Not run (read-only). |
| AC-P2 | pass | `a_space_that_ends...` shows next composition works; `the_replaced_preedit_shown_again_later_is_a_new_composition` covers window and key. |
| USER-4 | pass | diff only in vr-window/vr-ide input code |
| USER-13 | pass | code-decided window, no model reliance |
| BASE | pass | no duplicated utility, tests added, comments explain why |
| COST | n-o | no per-event allocations beyond a String clone on commit/clear |
| USER-20 | pass | review by reading; no cargo run |

APPROVED P1 (blocker 0, major 0, minor 2)
