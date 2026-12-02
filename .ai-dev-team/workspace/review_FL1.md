# Review FL1

Verdict: APPROVE (0 blocking, 0 major, 3 minor/notes)

Test run: `cargo test -p vr-ide` via run-heavy.sh, CARGO_TARGET_DIR=<wt>/target-rev (deleted): 2046 passed, 0 failed, 13 ignored (pre-existing; diff adds no `#[ignore]`). Other test binaries all ok.

## Checks
- Assertions weakened: none. Existing asserts kept; `remote_file` moved the `dialog.is_some()` assert after a settle and kept it; added positive asserts in remote_lifecycle. The "lock is held" assertion in team_cleanup test unchanged.
- Ignored tests: none added.
- Waits: all condition-based with deadlines (WAIT, 10 s, 20 s, settle 20); polls of 10-20 ms. No new fixed sleeps lengthened. The `wait_for(.., boxed)` replacements are stricter than `contains('❯')`, not weaker.
- Production code: none. orch/runtime.rs hunks all sit inside `mod tests` (starts ~line 772). Other files are *_tests.rs plus the snapshot.
- Snapshot: diff is exactly the new row "Team: Show Agent  team.agent" inserted after Select All; "AI: Start Team  ai.start_team" scrolls out as the last visible row at 80x24. That is a normal consequence of a longer list in a fixed-height palette (it scrolls, the item is still reachable); not a layout issue. Fine to accept; it is a master/P2-13 snapshot update, correctly separated from FL1 logic.

## Findings
1. (minor) The retry helpers (`cleanup_until_removed`, `acquired`, the tick loops in runtime tests) retry up to 10-20 s on the inherited-fd-until-exec theory. The theory is plausible (fork without exec holding flock fds) and 5+3 clean runs support it, but the `tick` loop in `the_periodic_reload_never_waits_for_a_writer` advances the virtual clock each retry (`pass += 1`), so it still asserts the "next pass" semantic only loosely; acceptable for a test of non-blocking behavior since the elapsed<1s assertion is kept.
2. (minor) `shift_pageup` fix: cause unproven, as the notes admit. Waiting for `scrollback_len > 0` is a sound precondition (PageUp scrolls through history that must exist; the screen text "300\n$" can appear before the emulator's scrollback accounting is visible from `grid_now()` if the snapshot lags) and it asserts nothing weaker, deadline-bounded. Plausible and harmless; if it ever recurs, capture `scrollback_len` and `scroll` in the failure message. Judged acceptable.
3. (note) `start_cat` now also waits for `foreground_name()=="cat"`; shares the earlier deadline, which is already bounded by WAIT. Fine.
