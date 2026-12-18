# Review GT1 (b7caee41, changes_tests.rs, one test)

Verdict: APPROVED. No findings.

- Claim holds: place_jobs.rs:304-322 `busy = dialog || palette || folder_picker`; a ready answer is applied only `if !busy`; module doc lines 5-7 say the same. A new-folder answer cannot land under the open palette, so the old wait on `pending == 0` could never pass.
- New sequence matches the product: heal, wait for `answered` (non-applying poll), tick, `pending == 1` + list shown + focus Palette (held), Esc (`close` restores prev_focus = Changes), then drain applies, `created` -> `take_side_column` hides the list, focus Changes -> Explorer.
- Oracle not weakened: if `take_side_column` stops moving focus off the hidden list, focus stays Changes after Esc and `assert_eq!(focus, Explorer)` fails (created() leaves focus alone because the keys moved). `stray_keys_keep_and_revert_nothing` still asserts kept_count 0, rows unchanged, no Revert dialog. Two assertions were added, none removed except the old held-state check, which now runs earlier. Second half unchanged; WAIT unchanged (the wait loop reuses `git_tests::WAIT`, no new timeout).
- Side note: correct. `palette::accept` calls `close(app)` before running a command, so a palette command (show_and_focus via toggle_focus / focus / reveal) finds `app.palette == None`; the prev_focus retarget is unreachable from there too. Only guard left, harmless; no change requested.

## Files read
- crates/vr-ide/src/place_jobs.rs (1-12, 295-330, 362-370)
- crates/vr-ide/src/commands/explorer.rs (1795-1850, 3095-3112, 4195-4210)
- crates/vr-ide/src/commands/palette.rs (112-150, 217-242)
- crates/vr-ide/src/changes_tests.rs (diff, 1035-1049)

## Rule check GT1
| Rule | Status | Evidence |
|---|---|---|
| USER-20 | pass | review by reading, no cargo run |
| Test oracle not weakened | pass | see above |
| drain holds answers while palette open | pass | place_jobs.rs:309 |
| Second half unchanged, no timeout raised | pass | diff touches first half only |

APPROVED GT1
