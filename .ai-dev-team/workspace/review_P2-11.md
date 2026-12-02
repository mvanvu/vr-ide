# Review P2-11 (team/p2-11, ff726ff) — CHANGES_REQUESTED (0 blocker, 1 major, 3 minor)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

F1 major (UI/behavior) — crates/vr-ide/src/ai/board_tab.rs:handle_key/shown, ai/mod.rs:1925-1935 and ai_view.rs render.
The board covers the whole session grid and the picker, but nothing else closes it. Keymap commands run before `board_tab::handle_key` (ai/mod.rs ~1915), so a chord for ai.new / next-tab / close-tab (or "AI: New Session" from the palette) acts behind the board: the new session or picker is invisible and every key but Esc is swallowed. Scenario: board open, user presses the new-session chord, picker opens under the board, user types a name and nothing shows. Esc does reliably return and a tab-bar click closes it, so no session is lost, but the state is confusing, and a session needing input (permission prompt) is hidden while the board is up. Fix: call `board_tab::close(app)` in the paths that change the active tab/picker (or in `run_command` for `ai.*` commands other than team.board), or draw the board only when no picker is active and close on tab change. Add a test: open board, run `ai.new`, assert board is None.

F2 minor — ui/orch_board.rs `render`: `board.rows.clone()` every frame (and `read()` clones the whole Board each poll). Use a borrow of the rows (copy `page`/`scroll` after the loop) to avoid per-frame allocation on large boards.

F3 minor (cost) — board_tab.rs `poll`: the plan wording is "revision check"; the code reads, hashes, parses and clones the board every 1 s while shown (md-only boards have revision 0, so the author's reason is sound). Bounded by 8 MB MAX_FILE and only while shown; acceptable. Suggest comparing file mtime/size (fstat) before re-reading. No action required to merge.

F4 minor (UI) — status column capped at 12 (STATUS_MAX): "fix (round 1)" renders as "fix (round …" in the 80x24 snapshot, losing the round info that the rounds column then repeats. Fine functionally; consider mapping to the status word only.

## Checks that passed
- Hostile text: every cell (id, task, owner, status, raw_line), the ask text, the error text go through `sanitize` before measure/draw; labels/title are i18n. Hostile-cell test present. APPROVED on this point.
- Never writes / no lock: ReadOnly open uses `open_workspace(create=false)`, `reload` -> `load_read_only` (reimport is in memory only); `lock()` is owner-only. Legacy fallback: `team_name_for` falls back only on ENOENT of `.vr-team` (symlink/file refused as before), owner always `.vr-team`; test asserts no `.vr-team` created. Correct.
- Local-only: place_table row `team.board` LocalOnly + remote refusal test; command runs only after the place check.
- Poll: only while panel visible and board shown, at most 1/s, no read per frame; draws only on change.
- Deviation "replaces the grid" vs plan "tab kind": acceptable for the first slice once F1 is fixed; Esc, any key-less tab-bar click return it; P2-13 (agent tab) will need the real tab kind — record in decisions.
- event_loop.rs: one `poll` call in `background_pass`, no ordering dependence; P2-0 merge conflict risk is a one-line context resolve. OK.
- Layout/themes: theme tokens used (ok/error/warning/dim/ai_accent/attention); snapshots 120x40 and 80x24 light/dark present; owner column drops when narrow. No hard-coded colours.

## Files read
ai/board_tab.rs read; ui/orch_board.rs read; commands/team.rs read; ai/mod.rs (board hunks + key/mouse dispatch) read; ui/ai_view.rs read; event_loop.rs read; orch/store.rs, orch/mod.rs (hunks + load_read_only) read; place_table.rs read; ui/tests/orch_board_tests.rs (names + snapshot 80x24) read; snapshots 3 others skipped (same renderer); i18n, mod.rs, registry.rs, place_tests.rs skipped (registration/strings). app_workspace.rs, slash.rs, workspace.rs, folder_picker.rs, remote/*, remote_connect_*: in the three-dot diff but not P2-11 work (master merge); skipped.

## Rule check P2-11
| Rule | Result | Evidence |
|---|---|---|
| BASE | pass | dev notes: fmt/clippy clean |
| COST | pass | poll 1/s only while shown; F2/F3 minor |
| REAL | pass | pty run in notes |
| COMPACT | pass | 80x24 snapshots; F4 minor |
| AC-O8 | pass | table, state counts, read-only |
| AC-O11 | pass | ask line + set_ask hook |
| SEC-O6 | pass | sanitize everywhere |
| SEC-O13 | pass | LocalOnly row + test; no writes |
| USER-2 | pass | |
Tests: the reviewer's own run of `orch_board team place` was started but had not finished when this was written; the dev's 266-pass evidence stands.

## Round 1 — APPROVED (a1ac51b)
- F1 fixed: `board_tab::sync` (render, keys, mouse, poll) drops the view when the active tab, tab count, picker or active serial differs from the anchor; `shown()` is false for a stale view, so it never covers a new session or the picker and never takes their keys. `ai.new/next/prev/close` also close it. Tests cover each path.
- F2 fixed: no per-frame row clone (`page` is a Cell, scroll clamped locally).
- F3 fixed: `files_stamp()` (size + mtime ns of md and json via statat NOFOLLOW) gates the reload; forced on open/show; a size change is seen at the next due poll (test). A missing file changes the stamp, so a deleted board is noticed.
- F4 fixed: status column shows the localized state word, fitted, cap 16; unknown status text is shown sanitized.
- Nothing new found; sanitize still applies to every board-derived cell.
- Tests (own run, CARGO_TARGET_DIR=<wt>/target-rev, deleted): `orch_board team`: 104 passed, 0 failed.
