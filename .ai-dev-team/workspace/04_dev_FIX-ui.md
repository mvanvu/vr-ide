# FIX-ui texts of the picture and video tab fit narrow editors
- Files changed: crates/vr-ide/src/ui/media_view.rs
## Progress
- read findings, code; writing tests and code.
## Reuse
| Needed | Looked in | Result |
|---|---|---|
| word wrap by cell width | grep `fn wrap` in ui/ | reused `ui::dialog::wrap` (public); `palette::wrap_cut` and `status_bar::wrap` are private |
| cut with ellipsis | ui/tabs.rs | reused `truncate` |
## Failure cases
- message longer than the width: test tests::long_messages_wrap_over_the_free_rows
- word longer than the width / wide letters / rows run out: test tests::long_words_break_and_wide_letters_stay_inside
- one row, zero size, one column: test tests::tiny_areas_do_not_panic
- narrow info line, en and vi: test tests::a_narrow_info_line_drops_whole_parts
- link below a small and a large cover, wrapped link click area: test tests::the_link_stands_under_the_cover_and_the_block_is_centred
- Tests added: six in `ui/media_view.rs` `mod tests`.

## Commands run + result
- Red (`cargo test -p vr-ide --lib --locked -- ui::media_view`, old behaviour, `qa-artifacts/FIX-ui/red.log`): 1 passed, 5 failed. The passing one (`a_narrow_info_line_drops_whole_parts`) used a real SVG decode that gave no picture in the test; it now uses a fake decoder and asserts four parts. That version has not been seen red.
- `rustfmt --edition 2024` run on the file.
- Green run and clippy (BASE-25): batch gate run by the leader. My queued run was stopped before it started.

## Deviations
- When the parts still do not fit, the first-frame note goes next, then dimensions (and video length); the zoom goes last.
- The link reserves the rows of the wrapped "play" text under the cover.

## Self-review
- Zero-size, one-row and one-column areas: no drawing outside the area (empty rows list).
- Click area of a wrapped link: box around all its rows.
- The format part is recognised as a letters-only part of `media::info` (its fields are private to media.rs).

## Rule compliance
| Rule | Result | Evidence |
|---|---|---|
| BASE-1, BASE-56 | pass | only media_view.rs |
| BASE-3 | pass | red.log; exception: the narrow info line test (see above) |
| BASE-4, BASE-25, BASE-46 | n-o | batch gate run by the leader |
| BASE-5, COST-1 | pass | through run-heavy.sh |
| BASE-6, USER-21 | pass | comments and test data neutral |
| BASE-11, BASE-24 | pass | no git writes |
| BASE-14, BASE-15, COST-3, COST-5 | pass | background task, stopped with TaskStop; nothing left running |
| BASE-16 | pass | reused dialog::wrap, tabs::truncate |
| BASE-19, COST-31 | pass | this file |
| BASE-38 | pass | rustfmt on own file |
| BASE-51 | n-a | no temporary mutation |
| COST-26 | n-o | batch gate run by the leader |
| AC-3, AC-6, AC-8, AC-13 | n-o | tests written, run by the leader |
| USER-3 | n-a | no design file |
| USER-28 | n-o | check after last edit is the leader's gate |
| other BASE and COST items | n-a | no commits, dependencies, schema, browser, external system or removal in this task |

DONE FIX-ui
