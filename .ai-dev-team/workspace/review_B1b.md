# Review B1b - fixes for review_B1 minors
Verdict: APPROVED (0 blocker/major, 2 minor notes). Tests: `cargo test -p vr-ide --lib -- ai_view scroll_bar ai_selection_drag` 33 passed.

Files read: ai/mod.rs, ui/ai_view.rs, ui/tests/ai_view_tests.rs (read).

Minor 1 (latch): fixed. bar_rect latches once history > 0 off alt screen; fit and draw share it, so the PTY width no longer flips on a scrollback clear. Test covers it.
Minor 2 (clamp): fixed. cell_area narrows grid_area by the bar column for captured and selecting drags; test checks last grid column.
Minor 3 (stray events): fixed. Only Down(Left)/wheel clear the selection in the bar column; bar_drag ends on any non-Drag(Left) event.

Notes (non-blocking)
1. minor - ai/mod.rs:163 - the latch lives on AiSession and restart_in reuses the session, so after a restart the bar stays (full thumb) until the session is closed. Harmless (column stays reserved); reset in restart_in if a bar on an empty fresh run looks wrong.
2. minor - ui/ai_view.rs:252 - alt-screen enter/exit still changes the width by one column (pre-existing, not a loop since a program cannot toggle it from a resize alone).

## Rule check B1b
| Rule | Result |
|---|---|
| BASE | pass |
| COST | pass |
