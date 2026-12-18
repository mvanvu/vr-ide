# Review FR-1 (462c4b01)

No blocker or major findings.

[minor] crates/vr-ide/src/popup_cards_tests.rs — tab-bar menu and full-screen path are not covered by the test
Scenario: the full-screen branch of draw_layers records menu/palette/picker the same way as the main branch, but only the main branch is tested. Cards are empty there, so nothing is visible today.
Fix: optional, add a full_screen case asserting popups recorded.

[minor] ui/dialog.rs, ui/ssh_form.rs — render/render_at wrappers kept only for tests
Fix: optional, point tests at draw/draw_at and drop the wrappers.

Verified:
- Popups: the bordered overlays are explorer_menu (also the tab menu), palette, folder_picker, dialog (Confirm and Form variants), ssh_form and its Discard question. Each is recorded. find_bar, search_panel and terminal_view only use theme.popup styles for panel content, not overlays.
- popups cleared in draw_frame each frame; the full-screen branch records menu, palette, picker.
- set_popups repaints old+new rects only when the set changed; wide cells are handled via lead_cell; overlay_damaged is set for cursor cells; cost is bounded by the popup area on change only.
- decorate skips per pixel against cell-aligned popup pixel rects, so card border pixels in cells next to the popup stay. The window-side tests cover both orders (popups set first or after) and close.
- GOLDEN-1: no snapshot file in the diff. REAL: panels outside popups keep the card look (tests assert the corner pixel). USER-13: the decision is made in code (recorded rects), not by the model.

## Rule check
| Rule | Result |
|---|---|
| FR-1 finding closed for all popup kinds | pass |
| GOLDEN-1 | pass |
| REAL (D-UX4-26/27) | pass |
| USER-13 | pass |

## Files read
crates/vr-ide/src/ui/mod.rs, ui/dialog.rs, ui/folder_picker.rs, ui/layout.rs, window_frontend.rs, crates/vr-window/src/backend.rs, the commit diff.

APPROVED FR-1
