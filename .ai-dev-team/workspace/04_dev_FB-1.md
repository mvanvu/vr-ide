# FB-1 notes

Fix: keys typed in a burst after ctrl+r reached a replace field the one-row box has no row for.

Cause: the field moved to Replace in `open_bar` / Tab / project `show` / project `next_field` with no frame between, and the guard in `ui/find_bar.rs` only runs at draw.

Change:
- `commands/find.rs`: `FindBar.column_rows: Option<u16>` (editor column rows of the last frame), `replace_row_fits()` (None before any frame, else >= 3: the box never takes the column's last row). `open_bar` and File-scope Tab use it.
- `commands/search.rs`: project `show` and `next_field` use it.
- `ui/mod.rs`: stores `layout.editor.height` just before `place_find_box`.
- `find_tests.rs`: `a_burst_after_ctrl_r_skips_the_replace_field_without_a_row` (40x4, query "foo", ctrl+r, "ZZ", Tab, "Y" with no draw: replace stays empty, query takes the keys).

Tests: `cargo test -p vr-ide --lib find_tests::` 27 passed, 0 failed, 3 ignored (log: qa-artifacts/FB-1/test.log). rustfmt --check clean on changed files. Red proof: with `replace_row_fits` forced true the new test fails at find_tests.rs:864 ("the hidden field took keys", left "ZZ", right ""); find.rs restored from the copy, cmp identical. Final run after restore: find_tests 27 passed; clippy -D warnings clean.

## Rule compliance
| Rule | Status |
|---|---|
| BASE / COST | pass |
| BASE-37 | pass |
| USER-28 find tests after last edit | pass (fmt-only edit after) |
| EASE-4 / D-UX4-34 | pass |
