# DC7 round 3 (escalation): latency harness, keys vs the sanity assert

Task: DC7 | crates/vr-ide/tests/cleanup_latency.rs | worktree .claude/worktrees/dc7r3 (branch team/dc7r3 from 7fcfb4d) | mode fix, side be.

- Files changed: crates/vr-ide/tests/cleanup_latency.rs (only this file; no product code).
- Tests added: none (the one `#[ignore]` test keeps its name; its sanity check is replaced by a stronger one, see below).
- Not run: the latency test itself (USER-20: no cargo test per task; the gate runs it).

## Progress
- read: brief, 04_dev_GFX-B.md, 05_qc_report.md `## GATE2b (7fcfb4d)`, gate2b/latency.log (panic at tests/cleanup_latency.rs:377, idle run).
- read: event_loop::step, App::route_key, sync_mode / enter_edit_mode / editable_doc, commands/edit.rs handle_builtin_key, ui/mod.rs render_with, ui/layout.rs compute, ui/editor_view.rs render.
- cause found: the keys land; the assert looked at a frame scrolled sideways.
- code: sanity check rewritten (document + frame), self-describing message, checked after every run.
- rustfmt on the changed file: clean. One queued `cargo check --workspace --all-targets`: Finished, exit 0, no warnings.

## Root cause
The assert, not the key routing. At 7fcfb4d, crates/vr-ide/tests/cleanup_latency.rs:376-380:

    let idle = stats(typist.run());
    assert!(typist.screen().contains("xxxxxxxx"), ...);

`Typist::run` (same file, 316-327 at 7fcfb4d) presses 50 warm-up `x` and then 500 timed letters `a..z`, all into line 1 with no line break; with the first `x` of `Typist::new` the cursor is at column 551 when the assert reads the screen. The editor has no soft wrap: crates/vr-ide/src/ui/editor_view.rs:285-299 ("Horizontal scrolling has no other driver than the cursor, so it always follows it") sets `view.left = head_col + 1 - text_w` once the cursor passes the right edge. On the 120x40 TestBackend the layout is explorer 30 columns (crates/vr-ide/src/ui/layout.rs:44-49, `width / 4`), editor 90 columns at x 30 (layout.rs:52-80), gutter 5 for a 5000-line file (editor_view.rs:236-239), so `text_w` = 85 and `view.left` = 467. Line 1 then shows columns 467..551: 84 of the timed letters and the `l` of "line 00000" under the cursor. The 51 `x` sit in columns 0..50, off the left edge; every other row is blank from column 467 on (the lines are 56 chars). The cycle `a..z` holds single `x` only, so "xxxxxxxx" is nowhere in the frame although every key is in the document.

Why the earlier guess was incomplete: two faults stood behind one message. GATE2 (4e29df7) really had no key in the buffer (read mode, GFX-B's finding: app.rs:1092-1105 `editable_doc` returns None for a file tab that is not in edit mode). GFX-B fixed that, and it is right: the `edit_mode()` assert passed at GATE2b. But the assert's own probe was wrong from round 0 on: it could only be true if the first 8 keys were still on screen after 551 keys on one unwrapped line, which the editor never shows. The message could not tell the two cases apart (it printed neither the document nor the frame), so the second fault looked like the first one again.

## Why the keys land (by reading, 7fcfb4d)
1. `Typist::new`: `App::new` starts with `focus: Focus::Editor`, no dialog, palette, folder picker, cleanup view or AI state dir (app.rs:344-417). `open_path` -> `add_doc` (app.rs:913-948) pushes the document and its view, makes it active and calls `sync_mode`, which records `editor_seen = Some(0)` and sets read mode for a file tab (app.rs:1122-1147). `enter_edit_mode` (app.rs:1168-1178) calls `sync_mode` (now a no-op: `here == editor_seen`) and sets `v.edit = true`; the document is not read-only, or the harness's `edit_mode()` assert would fail (it passed at GATE2b).
2. `event_loop::step` (event_loop.rs:391-433) hands `Event::Key` to `App::handle_key` -> `handle_key_at` -> `route_key` (app.rs:1606-1729). For a plain letter with focus Editor, in order: not a release, no super/hyper; `remote::modal` false (no connect popup, remote/mod.rs:286-291); no dialog, folder picker or explorer menu; focus is not Palette; `ai::handle_key` returns false when the focus is not Ai and no panel covers the editor (ai/mod.rs:2492-2504); `terminal::handle_key` needs focus Terminal (commands/terminal.rs:1693-1696); `legacy_toggle` needs a NUL key (1817-1826); find bar and search need their focus; `commands::cleanup::handle_key` needs the cleanup view shown (commands/cleanup.rs:932-935, 492-494; the view is None); the "leaves edit mode" check matches only the chord bound to `editor.read_mode`, which is `escape` in the default keymap (vr-config/defaults/keymap.toml:116; `Keymap::load(None)` is that default); `read_mode_key` returns false in edit mode (app.rs:1220-1223); the dismiss key is not a letter.
3. So the key reaches `commands::edit::handle_builtin_key` (commands/edit.rs:251-267): `KeyCode::Char(c)` without ctrl -> `app.editable_doc()` -> not read-only, `sync_mode` no-op, `edit_mode()` true -> `doc.buffer.insert_text(c)`, which inserts at the cursor and moves it behind the text (vr-core/src/text.rs:193-213). The cursor starts at char 0, so the keys line up in front of line 1's text.
4. `handle_key_at` ends with `sync_mode` (no-op, same tab and focus), so edit mode holds for the next key. `route_key` sets `app.dirty`, so `step` draws a frame for every key (event_loop.rs:415-416): the timed span is key -> frame, as AC-C4 asks.
5. `background_pass` changes none of this in a test app: `cleanup::tick` returns at once without `app.ai.state_dir` (cleanup/mod.rs:503-509).
6. The existing crate test that drives `event_loop::step` (ai_tests.rs `a_new_mark_asks_the_frontend_for_attention`) passes no key events; no other test types into a file through `step`, so there was nothing to copy the probe from. Tests that type go through `handle_key` and read the buffer, as the new check does.

## Fix (crates/vr-ide/tests/cleanup_latency.rs)
- `Typist` records every key it presses in `typed` (lines 297, 326).
- `Typist::assert_keys_landed(run)` (376) replaces the `screen().contains("xxxxxxxx")` assert and is stronger on both sides:
  - document: line 1 of the active document must equal every key typed so far, in order, followed by the line's own text (`buffer_line(0)`), read from `app.active_doc().buffer.text()`; one lost, doubled or misplaced key fails it;
  - frame: some row of the last TestBackend frame must contain the newest `SHOWN_TAIL` = 16 typed keys. The cursor is kept on screen by the same follow rule, so with `text_w` = 85 the 84 newest keys are always in the row of line 1; this proves the editor drew the edit it was timed on.
- It runs after the first key (in `Typist::new`, line 321, fails within one frame), after the idle run (465) and after the unpaced (468) and throttled (470) runs, so each of the three measured runs is proven to have typed into the editor; before, only the idle run was probed.
- `screen()` is gone (unused now); `rows()` gives the frame per row; `buffer_line` is shared by `make_buffer` and the check; `clip` cuts long lines in the message.
- Nothing in the measurement changed: `event_loop::step` + TestBackend 120x40, the same keys and gaps, idle / unpaced / real `Throttle` runs, the gate p95 <= 1.10 x idle or <= 16 ms.

## Self-describing failure
A failed check panics with (first line keeps the old wording, prefixed by the run):

    <run>: the typed keys did not reach the buffer: the test does not exercise the editor
    all keys in line 1 of the document: <bool>; newest keys in the frame: <bool>
    keys typed: <n>
    line 1 wanted: <first 60 chars ... last 60 chars (n chars)>
    line 1 found:  <same cut, or <no document>>
    the frame must show: "<newest 16 keys>"
    focus <Focus>, edit_mode <bool>, dialog open <bool>, palette open <bool>, tabs <n>, active tab <i>
    cursor at char <Some(n)>, view (top, left) <Some((top, left))>
    notices: [<notice texts>]
    frame 120x40, first 12 rows:
      0|<row 0>
      ...

The two booleans say which half failed (keys not in the buffer vs. not drawn), the focus / edit mode / dialog / palette line says where a key would have gone, the notices show a read-mode hint or a read-only warning, and the rows show what covered the editor (welcome screen, a view, a popup).

## Commands run
- `rustfmt --edition 2024 crates/vr-ide/tests/cleanup_latency.rs`, then `--check`: clean (`FMT_OK`).
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (once, queued, shared target dir), log $TEAM_WS/qa-artifacts/DC7r3/check.log:

        Checking vr-ide v0.1.0 (.../worktrees/dc7r3/crates/vr-ide)
        Finished `dev` profile [unoptimized + debuginfo] target(s) in 37.28s
        exit=0

  No warning or error line in the log (16 lines).
- `git status --short` in the worktree: ` M crates/vr-ide/tests/cleanup_latency.rs` only.

## Tests for the gate
- `typing_latency_during_a_scan_and_a_busy_child_stays_within_the_gate` (`cargo test --release -p vr-ide --test cleanup_latency -- --ignored --nocapture`): proves AC-C4; now also proves, after the first key and after each of the three runs, that every typed key is in the document and the newest are in the frame.

## Deviations from the plan
None.

## Out-of-scope notes (not changed)
- Line 1 grows over the three runs (551, 1101, 1651 typed chars), so the loaded runs draw a slightly longer line than the idle run (`display_col` and the skip of `view.left` columns walk the line from its start, editor_view.rs:292, 407-412). The cost is small next to a frame and it only makes the gate stricter, not looser; if the gate ever fails by a hair, typing each run on a fresh line would remove this bias. It stays far below `LONG_LINE` (16384), so all runs use the same render path.
- The read-mode fault and the scrolled probe were found by two failed gate runs because the old message printed no state; the new message is the guard against a third.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a test typing into a file through `event_loop::step` | `grep -rn "event_loop::step\|event_loop::{" crates` | only ai_tests.rs (no key events) and this file; nothing to reuse |
| document text and cursor for the check | vr-core `Buffer::text`, `Selection::primary` | reused the public API, no new helper in product code |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git write command run; `git status --short` shows one unstaged modified file |
| BASE-24 | pass | nothing staged (` M`, not `M `) |
| BASE-37 | pass | the gate's exact failure (panic at tests/cleanup_latency.rs:377, idle run, GATE2b) traced to the probe at that line plus editor_view.rs:285-299; the check now reads the document the screen's editor edits and the frame `step` drew |
| COST-8 | pass | files written with Write/Edit only; no heredoc |
| USER-20 "each task may run ONE queued compile check (`cargo check --workspace --all-targets` through run-heavy, shared target dir, no tests, no link); no other cargo command per task; heavy_slots stays 1 (one compiler process at a time machine-wide for this project); the single build + test gate per batch is unchanged." | pass | one queued `cargo check --workspace --all-targets` through run-heavy.sh (check.log, exit 0); no cargo test, build or clippy |
| AC-C4 | pass | harness unchanged in what it measures (key -> frame through `event_loop::step` + TestBackend, idle / unpaced / real Throttle, gate p95 <= 1.10 x idle or <= 16 ms); the sanity assert stays and is stricter (exact document line + frame, after every run); the numbers themselves are the gate's to produce (not-run here by USER-20) |

Nothing left running (the one background task, the compile check, has exited).

DONE: crates/vr-ide/tests/cleanup_latency.rs
