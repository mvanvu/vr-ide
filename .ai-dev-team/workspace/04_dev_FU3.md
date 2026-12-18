# FU3 notes

Reading taken: for the test-only wrappers, `#[cfg(test)]` (4 lines) is smaller than repointing ~10 test call sites.

## Changes
- crates/vr-ide/src/popup_cards_tests.rs: added `full_screen_records_the_tab_menu_palette_and_picker` (full-screen branch of draw_layers: tab menu, palette, folder picker recorded, cards empty, closed leaves none) and `the_tab_menu_in_the_main_window_is_recorded`.
- crates/vr-ide/src/ui/dialog.rs: `#[cfg(test)]` on `DialogWidget::render`, `render_at`, `FormDialog::render`.
- crates/vr-ide/src/ui/ssh_form.rs: `#[cfg(test)]` on `render`.
No behaviour change.

## Verification
One `cargo check --workspace --all-targets`: production code clean; it reported two E0616 (`TermTab.id` private) in the new tests. Fixed to `.id()` by reading; not re-checked (USER-20 allows one check). The gate's build will confirm. Red proof by reading: if the full-screen branch stopped extending `app.popups`, `the_popup` fails on the one-popup assert.

## Rule compliance
BASE pass, COST pass, USER-20 pass (one check), BASE-20 pass (no dead code; wrappers test-only), n-a: others.

## Files
- crates/vr-ide/src/popup_cards_tests.rs
- crates/vr-ide/src/ui/dialog.rs
- crates/vr-ide/src/ui/ssh_form.rs
