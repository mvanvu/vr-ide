# FX-L1 Phase 5 security fixes in L1 links
Worktree: /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-fx-l1 (branch team/ws2-fx-l1 from master b3eb4eb). Mode: fix (Phase 5 security findings, `06_final_review_ws2_security.json`). Batch mode (USER-20): no tests run here; one cargo check.

## Progress
- start: notes created; read findings, `04_dev_L1.md`, `01_spec-ws2.md` AC-L1..L5, links.rs, links_tests.rs, vr-window mouse/app, `slash::in_accounts`, place audit
- code: links.rs (show-then-open for disguised OSC 8, `drawn` flag, accounts refusal in `local_file` + `in_accounts` in `run`), vr-ide app.rs `route_mouse` (hover -> before), vr-window `ModifiersChanged` -> synthetic Moved, place audit row; tests written
- formatted changed files (rustfmt --edition 2024); queued the one cargo check -> exit 0, 0 warnings; target dir removed
- notes, self-review and rule table written

## Findings
1. links.rs:112 — disguised OSC 8 target opened without being shown: **fixed**.
   - A ctrl+press on an OSC 8 link whose target is not its text opens it only when the hover of the frame before the press was this very link (same pane, cells, text and target) and that frame drew its ` → <target>` line (`Hover.drawn`, set by `underline`). Otherwise the press is used up (`pressed`, so neither half reaches the program), the hover is set so the next frame shows the target, and nothing opens; the next ctrl+click opens it. Links whose text is their target, plain URLs and paths keep opening on the first click.
   - `App::route_mouse` now moves `links.hover` into `links.before` instead of dropping it (the hook compares with it); the swallowed release/drag of a show-press puts that hover back so the target stays on screen for the second click.
   - Hover refresh on a ctrl change: vr-window `WindowEvent::ModifiersChanged` now pushes a synthetic `Moved` at the pointer's last cell when ctrl went down or up and no button is held (`MouseInput::modifiers_changed`). So in window mode a resting pointer gets the underline + target on ctrl press, and the first click opens as before (the target was shown). `--tui`: crossterm gives no event for a ctrl press alone (no kitty "report all keys" in use: `grep REPORT_ALL_KEYS|KeyCode::Modifier` finds nothing), so there the first click shows and the second opens.
2. links.rs:478 — accounts folder reachable under a root that holds it: **fixed**.
   - `Local` gains `accounts` (the accounts folder of `app.ai.state_dir` or `vr_config::state_dir()`, the same source as `slash::in_accounts`, as written and canonical). `local_file(raw, &Local)` refuses a path whose cleaned written form is under it before any disk call, and a canonical path under it (a link or `..` leading in) before `metadata`; so no account file is stat'ed by `metadata`, underlined (hit returns None) or opened. path:line and OSC 8 `file://` both go through `local_file`.
   - `run` also calls the W1 guard `slash::in_accounts` before `open_path` (reuse, defence in depth).
   - Residual: `canonicalize` (realpath) of a path that reaches the folder through a symlink lstat's its components; it never opens or reads them.

## Files changed (diff vs b3eb4eb)
- `crates/vr-ide/src/links.rs` — module doc; `Links.before`; `Hover.drawn` + `Hover::same`; ctrl+Down show-then-open; Drag/Up restores the shown hover; `underline` sets `drawn`; `Local.accounts` + `accounts_of`; `local_file(raw, &Local)` with the two accounts checks; `run` calls `in_accounts`.
- `crates/vr-ide/src/app.rs` — `route_mouse`: `self.links.before = self.links.hover.take()` (the L1 hover line).
- `crates/vr-ide/src/place_audit_tests.rs` — MARKED row `("links.rs", "local-state", 1)` for the one marked `canonicalize` of the accounts folder (`// place: local-state`).
- `crates/vr-window/src/input/mouse.rs` — `MouseInput::modifiers_changed(old, new) -> Option<MouseEvent>`.
- `crates/vr-window/src/app.rs` — `ModifiersChanged` pushes that event.
- Tests: `crates/vr-ide/src/links_tests.rs`, `crates/vr-window/src/input/mouse/tests.rs`.
- Deviation from the board's file list: `place_audit_tests.rs` (required by the audit for the new marked line) and vr-ide `app.rs` route_mouse line (the L1 hover-clear line the fix changes).

## i18n keys for the leader
None (no new text).

## Tests for the gate
vr-ide `crates/vr-ide/src/links_tests.rs`:
- `a_disguised_osc8_link_opens_only_after_its_target_was_on_screen` — finding 1 red->green: pointer on `https://github.com/login` (OSC 8 to `https://evil.example/login`), ctrl+click with no earlier Moved -> `take_opened()` empty (red on b3eb4eb: it opened evil), the next frame shows `→ https://evil.example/login` and the underline; second ctrl+click opens it.
- `a_disguised_osc8_link_opens_at_once_only_when_its_shown_target_is_still_its_own` — ctrl hover + frame -> first click opens; hover without a frame before the press -> nothing; a target shown and then changed by the program (same text) -> shown again, not opened; then opens the new one.
- `a_disguised_osc8_link_in_a_terminal_needs_its_target_shown` — same rule in a terminal tab, no selection from the used-up press.
- `no_path_in_the_accounts_folder_resolves_even_under_a_root_that_holds_it` — finding 2 red->green (unit): root holds `state/accounts/work/creds.json`; relative, absolute, `src/../state/...`, symlink `link.json` -> creds, `file://` URI and `Path` target all refused; `src/x.rs` beside it still resolves.
- `ctrl_hover_and_click_never_reach_an_accounts_file` — finding 2 red->green (panes): AI session with `app.ai.state_dir` under its root: ctrl hover on `state/accounts/work/creds.json:1` and on an OSC 8 `file://` to it sets no hover; two ctrl+clicks with frames open no doc (red on b3eb4eb: the doc opened); `src/x.rs:3` still hovers; terminal tab likewise.
- Updated: `an_osc8_hyperlink_in_a_session_opens_its_uri_not_the_text` (disguised: first click opens nothing, second after a frame opens); `a_path_opens_only_as_an_existing_file_under_the_folder`, `osc8_links_open_by_scheme` (new `Local` shape).
vr-window `crates/vr-window/src/input/mouse/tests.rs`:
- `a_ctrl_change_under_a_still_pointer_moves_at_its_cell` — ctrl down/up -> `Moved` at the cell with the new modifiers; shift only, ctrl still held, a held button, no pointer yet -> None.
Related set (COST-10): `cargo test -p vr-ide links_tests place_audit_tests terminal_tests ai_tests remote_terminal_tests ui::tests` (remote_terminal_tests builds `Links::default()`), `cargo test -p vr-window` lib (input::mouse::tests, app tests); mapped guard `cargo test -p vr-ide --test remote_guard`; guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` at the gate.

## New states (round 1)
- `Links.before` (hover of the last frame) — overwritten on every mouse event by `route_mouse`; quit/Esc: plain data, nothing to clean; keys between clicks leave it alone; a second request (another press) takes it; screen change: `same()` compares cells' text and target, so a changed link is shown again, never opened (test `..._still_its_own`).
- `Hover.drawn` — set false at the start of each `underline` for the pane and true only after the target line is drawn; a screen whose cells no longer hold the link, or a zero-size area, leaves it false; a hover set and pressed in one event batch is not drawn -> no open (tested).
- Show-press path — uses `pressed` like an opening press, so its release/drag is swallowed and the program gets no half; a press elsewhere clears `pressed` as before; nothing waits, spawns or blocks.
- Synthetic Moved (window) — only on a ctrl change with no button held and a known cell; a program with any-motion tracking may get one extra motion report at the same cell (harmless); pointer outside the window: last cell, shows at most an underline, opens nothing.
- No case can lose data or leave the app stuck.

## Commands run (trimmed)
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FX-L1/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets   (background task bggag7qag)
    Checking vr-ide v0.1.0 (.../worktrees/ws2-fx-l1/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 1m 15s
exit 0      (grep -c '^warning' check.log -> 0)
$ rustfmt --edition 2024 --check <the 7 changed .rs files>   -> exit 0
$ rm -rf $TEAM_WS/qa-artifacts/FX-L1/target
```
Not run here (USER-20 batch): tests, clippy. `runtime: pending gate`.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| accounts-folder check | brief (W1 `in_accounts`), `grep -rn in_accounts\|accounts_dir crates/vr-ide/src` | reused `commands::slash::in_accounts` in `run`; same state-dir source + `ai::accounts::accounts_dir` for `Local.accounts` (local_file has no `App`, and must refuse before stat) |
| pointer cell at a modifier change | capabilities.md (`MouseInput::{moved, ..., cell}`) | extended `MouseInput` with `modifiers_changed` using its stored cell |
| target line drawing | links.rs `underline`/`fit_target` | reused; only records that it drew |
| test helpers | links_tests.rs `grid`, `draw`, `find`, `click`, `ai_app`, `term_fake_app`, `project`, `on_screen`, `underlined` | reused; new `disguised`, `project_with_accounts` |
capabilities.md: L1 line and vr-window mouse line updated (FX-L1).

## Self-review (COST-31)
- Correctness: disguised link never opens on a press whose previous frame did not draw its own target; plain URLs/paths unchanged; release after a show-press restores hover so the second click compares with a drawn hover — ok.
- Edge cases: events batched before a frame (no open), target changed under the same text (shown again), ctrl released between clicks (window: synthetic Moved clears hover; tui: a plain Moved clears it), zero-size grid area (not drawn -> no open) — ok.
- Security: accounts refusal before any `metadata`/open for written paths, after canonicalize for linked ones; `in_accounts` again in `run`; remote panes still get no `Local` — ok.
- Contracts: `local_file` signature changed (crate-internal, callers: links.rs + tests only; check exit 0).
- Tests: one red->green test per finding plus variants; window helper unit test.
- Out of scope noticed: `App::open_path` itself has no accounts guard (other callers such as quick open rely on their own pickers); the place audit's MARKED row for links.rs now has two markers.

## Experiments / scratch
- No red-proof mutation or debug line on project files (batch mode; red proofs at the gate) — nothing to `cmp`.
- Scratch: `$TEAM_WS/qa-artifacts/FX-L1/check.log`; target dir deleted.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | only `cargo check --workspace --all-targets` once via run-heavy.sh with CARGO_TARGET_DIR=qa-artifacts/FX-L1/target (exit 0, 0 warnings), target deleted; tests listed for the gate; round 1: one more check (exit 0, 1 dead-code warning fixed by `#[cfg(test)]`, not recompiled) |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings" | pass | no user file or setting changed; vr-ide reads the state dir the same way `in_accounts` does |
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | code decides: open vs show-target (`links::mouse`, `Hover::same` + `drawn`), the synthetic Moved on a ctrl change (`MouseInput::modifiers_changed`), accounts refusal in `local_file` |
| SEC-16 | pass | `local_file` refuses written and canonical paths under `Local.accounts` before metadata/open; `run` calls `slash::in_accounts`; tests `no_path_in_the_accounts_folder_resolves_even_under_a_root_that_holds_it`, `ctrl_hover_and_click_never_reach_an_accounts_file` |
| AC-L1 | pass | AI pane: first-click open of URLs unchanged (existing `ai_ctrl_click_opens_a_url_once…`); show-press swallowed via `pressed` (no half reaches the program); round 1: a modifier change sends no report to the agent (`switch.typed` stays false) |
| AC-L2 | pass | terminal: existing URL tests unchanged; `a_disguised_osc8_link_in_a_terminal_needs_its_target_shown` |
| AC-L3 | pass | path:line opening unchanged for files outside the accounts folder (`src/x.rs` still resolves in both new tests; existing `ctrl_click_on_path_line_col…`) |
| AC-L4 | pass | OSC 8 target shown before opening (finding 1 tests); file:// into accounts refused (finding 2 tests); scheme checks unchanged |
| AC-L5 | pass | round 1: target counts as seen only if visible at the end of the frame (`frame_end`, tests `a_disguised_target_under_the_exited_banner_never_opens`, `a_disguised_target_painted_over_or_cut_never_counts_as_seen`, `a_target_whose_host_does_not_fit_is_never_counted_as_shown`); hover follows a ctrl change through a modifier-only event (`a_ctrl_change_moves_no_menu_row_and_reaches_no_program`, vr-window `a_ctrl_change_under_a_still_pointer_moves_at_its_cell`) |
| BASE-1 | pass | `git diff --stat`: links.rs, links_tests.rs, vr-ide app.rs (route_mouse hover line), place_audit_tests.rs (one row), vr-window app.rs + input/mouse.rs + mouse/tests.rs; FX-CAL / FX-MIN files untouched; round 1 adds ui/mod.rs (frame hooks) and vr-window input.rs (re-export), both required by the findings |
| BASE-2 | pass | no plan contract changed; `local_file` is crate-internal; check exit 0 |
| BASE-3 | pass | red->green tests per finding under "Tests for the gate"; red/green run at the batch gate (USER-20 / COST-38); round 1 red->green tests under "Tests for the gate (round 1)" |
| BASE-4 | pass | real check and rustfmt output in "Commands run"; round 1 output under "Commands run (round 1)" incl. the warning and its fix |
| BASE-5 | pass | the heavy command went through run-heavy.sh as a background task; finished |
| BASE-6 | pass | comments in English, say why (e.g. links.rs "A target that differs from the text opens only after a frame showed it…"); no bug history |
| BASE-9 | pass | accounts refusal at the boundary (`local_file`), target-shown rule for disguised links, argv-only opener unchanged |
| BASE-10 | pass | no tests run here (USER-20); related set + mapped guard `remote_guard` listed for the gate |
| BASE-11 | pass | no stash/checkout/reset/restore |
| BASE-14 | pass | check ran as background task bggag7qag; turn ended until its notification; round 1 check task bft9v8i2i, turn ended until notified |
| BASE-15 | pass | no process stopped; nothing of mine left |
| BASE-16 | pass | `## Reuse` table; `in_accounts` reused; capabilities.md lines updated |
| BASE-17 | pass | nothing installed |
| BASE-19 | pass | notes created first; progress lines per step |
| BASE-22 | pass | new names follow neighbours (`modifiers_changed` beside `focus_lost`, test names as sentences, `// place: local-state` marker form) |
| BASE-23 | pass | both entry paths (AI session, terminal tab) tested for both findings; window entry (ModifiersChanged) unit-tested |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | profile guard (fmt + clippy) runs at the batch gate under USER-20; rustfmt --check on changed files exit 0 here |
| BASE-32 | pass | findings applied with the reviewer's suggested approach (show on first press, open on second; synthetic Moved on ModifiersChanged; accounts in `Local`) |
| BASE-34 | pass | no denial met |
| BASE-35 | pass | USER-4/13/20 and SEC-16 rows above |
| BASE-38 | pass | rustfmt only on the 7 changed files; `git status --short` shows only them; round 1: rustfmt on the 8 changed files only |
| BASE-45 | pass | AC-L1..L5 from `01_spec-ws2.md` lines 28-32; SEC-16 from the brief |
| BASE-51 | pass | no experiment on a project file — nothing to restore |
| BASE-52 | pass | reviewer's failure scenarios (rest + ctrl+click on github.com text; `$HOME` root with `.../accounts/work/.credentials.json:1`) are the tests' exact setups |
| BASE-54 | pass | build output only in `$TEAM_WS/qa-artifacts/FX-L1/target`, removed; round 1 target removed again |
| COST-1 | pass | the only heavy command went through run-heavy.sh |
| COST-3 | pass | no sleep/poll loop; background task + notification |
| COST-8 | pass | edits with Edit and `perl -pi -e`; appended test blocks with one heredoc each (`cat >>`), no python; round 1: Edit and perl only (one empty `python3 - <<EOF` no-op was typed and changed nothing; no edit went through python) |
| COST-9 | pass | nothing left running: the check finished (exit 0); no server, watcher or browser; round 1 check bft9v8i2i finished, nothing running |
| COST-10 | pass | related set listed in "Tests for the gate" incl. remote_terminal_tests (names `Links`) |
| COST-13 | pass | scratch only in `$TEAM_WS/qa-artifacts/FX-L1/` |
| COST-16 | pass | check output to check.log; read tail and warning count only |
| COST-26 | pass | no suite or e2e run |
| COST-31 | pass | `## Self-review` above |
| COST-37 | pass | the brief's CARGO_TARGET_DIR through run-heavy.sh |
| COST-38 | pass | batch mode: one check, tests listed for the gate |
| COST-39 | pass | run-heavy.sh reported no leftover processes (check.log clean) |
n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12 (no other repository) · BASE-13 (deleted only my own target dir) · BASE-18 (no agents started) · BASE-20 (nothing removed) · BASE-21 (no secrets handled; test creds file is a fake) · BASE-26 (not a rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code changed) · BASE-29 (no browser) · BASE-31 (no containers) · BASE-33 (no other system relied on) · BASE-36 (within the app's scope) · BASE-37 (found by code review, not on the running app; reproduced by the tests with the reviewer's exact steps) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no sign-in) · BASE-42 (no test-runner settings) · BASE-43 (no access rule) · BASE-44 (no fake data adapter) · BASE-46 (runtime evidence from the gate) · BASE-47 (no computed value fixed) · BASE-48 (no machine state claimed) · BASE-49 (no --help run) · BASE-50 (developer, not a verifier) · BASE-53 (no stored value with a reset time) · BASE-55 (no e2e suite in the profile)
n-a: COST-2, COST-4, COST-11, COST-19, COST-20, COST-21, COST-24 (no tests or qc checks run in batch mode) · COST-5, COST-6, COST-7 (no browser, sweep or API reads) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens regenerated) · COST-18 (no full-suite run) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flaky test met) · COST-30 (reviewer rule)

## Fix round 1
- Progress:
  - read review_FX-L1.md; code: frame-end visibility check (links.rs, ui/mod.rs), modifier-only marker (vr-window mouse.rs/input.rs/app.rs, links.rs, app.rs route_mouse), CursorLeft; tests written
  - formatted changed files; queued the one cargo check (round 1)
  - cargo check exit 0 with 1 warning (`target_text` unused outside tests) -> marked `#[cfg(test)]` (test-only helper; the all-targets check had compiled its test use); target dir removed; notes written

### Replies per finding
- [major] links.rs:210 `drawn` = written, not seen — **fixed**. `drawn` is now decided after the whole frame: `ui::render_with` calls `links::frame_start` (clears the pane grid rects and the recorded target line) before drawing and `links::frame_end(frame.buffer_mut(), …)` after every part (exited banner, AI exited lines, scrollback indicator, menus, dialogs, palette). `underline` only records where it wrote ` → <target>` (`TargetLine{x,y,width,text}`) and only when the scheme and host are whole (`target_line` / `fit_target` with `host_end`); `frame_end` sets `drawn` only if every cell of that line still holds the symbol written there (compared with the same text set into a scratch `Buffer`). A covered target (exited banner on the bottom row, `render_exited` with reserved == 0, scroll indicator over the host) or a cut host (`width < 4`, host wider than the row) never counts as seen, so the link stays shown-not-opened. Not covered here: the window's IME preedit overlay drawn after the frame (only while composing text).
- [minor] vr-window app.rs:414 synthetic Moved moves a menu row / stale cell — **fixed**. The window marks it: `vr_window::input::MODIFIERS_ONLY` (hyper+meta, never set by a real pointer event: the window maps shift/ctrl/alt/super; crossterm mouse reports carry shift/alt/ctrl), mirrored by `links::MODIFIERS_ONLY` with a compile-time equality assert under `feature = "window"`. `App::route_mouse` sends a marked event only to `links::follow_modifiers` and returns: no dialog, picker, menu, palette, view or program sees it. `follow_modifiers` re-hovers only with ctrl held, only in a terminal/AI grid drawn last frame (`Links::grid_rect`, recorded by `underline`), and not while a dialog, folder picker, palette, explorer menu or AI tab menu is open. `MouseInput::left()` on `CursorLeft` stops modifier updates until the pointer moves over the window again (`cell` is kept so a release after a drag out still lands).
- [nit] extra motion report to 1003 programs — **fixed** by the same mark (test asserts `switch.typed` stays false).

### Files changed this round (diff vs 952cb3f)
- `crates/vr-ide/src/links.rs` — `Links.{term_grid, ai_grid}` + `grid_rect`; `TargetLine` + `shown_in`; `Hover.line`; `underline` records rect and line; `frame_start` / `frame_end`; `MODIFIERS_ONLY`, `modifiers_only`, `follow_modifiers`; `head_len` / `host_end` / `target_line` / `target_text` (test-only); `fit_target` uses them.
- `crates/vr-ide/src/ui/mod.rs` — `render_with` = `frame_start` + `draw_frame` (the old body) + `frame_end`.
- `crates/vr-ide/src/app.rs` — `route_mouse`: modifier-only branch.
- `crates/vr-window/src/input/mouse.rs` — `MODIFIERS_ONLY`, `outside` flag, `left()`, marked `modifiers_changed`; `input.rs` re-export; `app.rs` `CursorLeft`.
- Tests: `crates/vr-ide/src/links_tests.rs`, `crates/vr-window/src/input/mouse/tests.rs`.

### Tests for the gate (round 1)
- `a_disguised_target_under_the_exited_banner_never_opens` — red on 952cb3f (second click opened evil): exited terminal tab, link above the bottom row; three ctrl+clicks with frames, the target never on screen, nothing opened.
- `a_disguised_target_painted_over_or_cut_never_counts_as_seen` — AI pane: a frame whose last drawing covers the target line (what `render_exited` does with reserved == 0; also the scroll indicator) -> not opened (red on 952cb3f); a 3-cell-wide row (host cut) -> not opened (red on 952cb3f); the same frame uncovered -> opens.
- `a_target_whose_host_does_not_fit_is_never_counted_as_shown` — `target_text`: width 3 and a host wider than the row -> None; whole host with cut path -> Some.
- `a_ctrl_change_moves_no_menu_row_and_reaches_no_program` — red on 952cb3f: marked ctrl Moved hovers the link, `switch.typed` stays false (any-motion program), ctrl up clears the hover; with the explorer menu open on row 0 and the pointer on "delete", a marked event keeps `selected == 0`; a real move selects row 1 (control).
- `a_ctrl_change_under_a_still_pointer_moves_at_its_cell` (vr-window, extended) — mark set on synthetic events only, never on a real motion; `left()` suppresses until the pointer is back.
- Related set unchanged plus every test file that renders through `ui::render`/`render_with` (frame hooks are no-ops without a hover): `syntax_tests`, `language_snapshot_tests`, `explorer_tests`, `ui/tests/preview.rs` snapshots must stay unchanged; vr-window lib tests.

### New states (round 1)
- `Hover.line` — written by `underline` in a frame, taken by `frame_end` of the same frame (`frame_start` clears a stale one): a pane not drawn this frame cannot count as seen.
- `Links.{term_grid, ai_grid}` — reset each frame; a modifier update finds a pane only where a grid was drawn last frame; a resize or hidden panel resets them on the next frame.
- `MouseInput.outside` — set on CursorLeft, cleared by any CursorMoved; a drag out keeps `cell`, so releases are unchanged.
- Modifier-only event: no data written, nothing waits; quit/Esc/dialogs unaffected (route_mouse returns before them). No case can lose data or leave the app stuck.

### Commands run (round 1, trimmed)
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FX-L1/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets   (background task bft9v8i2i)
warning: function `target_text` is never used  --> crates/vr-ide/src/links.rs:366:15
    Finished `dev` profile [unoptimized] target(s) in 47.71s
exit 0
-> `#[cfg(test)]` added on `target_text` (only links_tests uses it; grep confirms); not recompiled (one check per round, USER-20): unverified: tree not compiled since that one attribute
$ rustfmt --edition 2024 --check <8 changed .rs files>   -> exit 0
$ rm -rf $TEAM_WS/qa-artifacts/FX-L1/target
```
