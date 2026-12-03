# L1 Ctrl+click opens links (URL, OSC 8, path:line) in AI sessions and terminal tabs
Worktree: /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-l1 (branch team/ws2-l1). Batch mode (USER-20): no tests run here; one cargo check at the end.

## Progress
- 10:14 started; read spec D-WS2-4 / AC-L1..L5, rule packs BASE §3, COST §7, implementation skill
- 10:25 code written: vr-term hyperlink.rs + Grid.wrapped/hyperlinks, vr-ide links.rs + hooks + underline + tests
- 10:26 formatted changed files; queued the one cargo check (USER-20)
- 10:27 cargo check --workspace --all-targets: exit 0, 0 warnings (log qa-artifacts/L1/check.log)
- 10:28 cargo fmt --all --check: exit 0; self-review done; notes written

## What changed
- `crates/vr-term/src/types.rs` — `Grid.wrapped: Vec<bool>` (row soft-wrapped into the next, from alacritty `WRAPLINE`) and `Grid.hyperlinks: Vec<HyperlinkRun{row,start,end,uri}>` (OSC 8 runs). Every other Grid literal in the workspace already uses `..Grid::default()`.
- `crates/vr-term/src/snapshot.rs` — fills both after the emulator lock is released (`hyperlinks()` merges neighbouring cells of one row with the same URI; alacritty 0.26 cells carry `Cell::hyperlink()`).
- `crates/vr-term/src/alt.rs` — `fit` drops main's wraps/links (they belong to rows the composed view no longer shows).
- `crates/vr-term/src/hyperlink.rs` (new, pure, unit-tested) — `link_at(grid,row,col) -> Option<LinkHit{target, spans}>`: OSC 8 run first; else joins the logical line over wrapped rows (cap 64), maps chars <-> cells (wide chars, spacers, combining marks), scans it regex-free: `http(s)://` URLs (case-insensitive scheme, word boundary, ASCII-graphic body ending at `<>"`{}|\^`/space/non-ASCII, trailing `.,;:!?'"` and unbalanced `)`/`]` cut), then file refs `path[:line[:col]]` (needs `/` or an extension plus a letter; no `//`). `find_links(text)` for tests. Exported from lib.rs with `HyperlinkRun`.
- `crates/vr-ide/src/links.rs` (new) — `Pane::{Terminal, Ai}`, `Links{pressed, hover}` on `App.links`; `mouse(app, pane, ev, grid_rect)` hook; `resolve` (decides what may open), `web_url` (http/https only, no control/whitespace, <= 8192 bytes), `file_uri_path` (empty host / localhost / this machine's name from /proc/sys/kernel/hostname; percent-decoded; NUL, bad escape, other host refused), `local_file` (existing regular file whose canonical path is under a canonical root; `~` not expanded; returns the cleaned written path when it names the same file, else the real path), `spawn_opener` (reuses `ai::login::opener_command` + `OPENER`: argv `[xdg-open, url]`, no shell, BROWSER removed, null stdio, own process group, reaped on a `vr-link-open` thread), `underline` (AC-L5). Tests record URLs in a thread-local instead of spawning (`take_opened`).
- Hooks (one `if … { return true; }` each, kept off P1's paste functions): `commands/terminal.rs` handle_mouse right after the tab-bar block, before focus/selection/forwarding; `ai/mod.rs` handle_mouse right after the scrollbar block, before `active_session_mut`/forwarding.
- `app.rs` — `links` field + init, and `self.links.hover = None` at the start of `route_mouse` (underline only while ctrl moves over a link).
- `ui/terminal_view.rs`, `ui/ai_view.rs` — one `links::underline(...)` call after the grid is drawn.
- `ai/login.rs` — `OPENER` made `pub(crate)` (reuse).
- `i18n/{en,vi}.toml` — `nav.link_failed` (opener could not start).
- `place_audit_tests.rs` — MARKED row `("links.rs", "local", 6)`; each audited line in links.rs carries `// place: local (...)`.
- `docs/keymap.md` — Terminal and AI session rows describe ctrl+click and the ctrl+hover underline.

## Decisions
- Hook position: after each view's own drag/tab-bar/scrollbar handling (where the grid rect is known), before focus, selection and forwarding. The link check uses the grid the last frame drew (what the user clicked on), not a fresh snapshot.
- The release (and drags) of a link's ctrl+click are swallowed (`Links.pressed`), so a program with mouse reporting gets neither half (AC-L1); a ctrl+press on no link, or on a path that does not resolve, falls through to the old behaviour ("does nothing" for the link; the press is an ordinary press).
- Relative paths: terminal tab -> the shell's current folder (`/proc/<pid>/cwd`), else the folder it started in, else the first workspace folder; allowed roots = local workspace folders + the tab's start folder. AI session -> base and root = the session's folder.
- Remote: AI session on an SSH place (`tab.place()` not LOCAL), a terminal tab on an SSH place, or a terminal running an FR-25 ssh session (`tab.ssh`) -> no `Local`, so paths and file:// never open; http(s) still opens in the local browser.
- After a file opens: `focus.editor` (the existing command keeps the keys in a panel that covers the editor).
- AC-L5 done (small): hover state + text check at render, so a redrawn screen loses the underline.

## Tests for the gate
vr-term (unit, `crates/vr-term/src/hyperlink.rs`):
- `urls_leave_out_trailing_punctuation` — AC-L2 trailing `.,;:)]'"`, balanced parens kept, box drawing / `<>` stop.
- `no_url_without_a_host_part_or_inside_a_word` — `https://` alone, `xhttps://`, `ftp://` not URLs.
- `file_references_with_line_and_column` — rustc `-->`, grep `path:42:fn`, python `File "x"`, `./run.sh:7`.
- `words_and_numbers_are_not_paths` — words, `3.14`, `.hidden.`, `note:`; `src/x.rs:042` span counts the written digits.
- `ranges_count_characters` — char (not byte) ranges with non-ASCII text.
- `a_url_wrapped_over_rows_opens_whole` — AC-L2 wrapped URL from each row, spans per row.
- `rows_not_wrapped_are_separate_lines`.
- `wide_characters_keep_cells_and_characters_apart`.
- `an_osc8_hyperlink_wins_over_the_text`.
vr-term (integration, `crates/vr-term/tests/hyperlink.rs`, real emulator over a PTY):
- `osc8_hyperlinks_reach_the_snapshot_as_cell_runs` — OSC 8 runs in `Grid.hyperlinks`, `link_at` returns the URI.
- `a_url_wrapped_at_the_edge_is_found_whole_from_any_row` — `Grid.wrapped` from WRAPLINE, whole URL from rows 0..2.
vr-ide (`crates/vr-ide/src/links_tests.rs`):
- `ai_ctrl_click_opens_a_url_once_and_the_program_gets_no_part_of_it` — AC-L1 (mouse reporting on; opened once; `switch.typed` stays false = no report reached the agent; plain click still forwarded).
- `ai_plain_click_on_a_url_still_selects_and_ctrl_click_elsewhere_does_too` — D-WS2-4 plain click unchanged.
- `terminal_ctrl_click_opens_a_url_and_a_plain_click_selects` — AC-L2.
- `terminal_url_wrapped_over_two_rows_opens_whole` — AC-L2 wrap + trailing `.`.
- `terminal_mouse_program_gets_no_part_of_a_link_click` — AC-L1/L2 on a real /bin/sh with `?1000h ?1006h` + `cat -v`: no `[<16;`/`[<0;`, a later right click arrives.
- `ctrl_click_on_path_line_col_opens_the_file_at_that_line` — AC-L3 (line 42 col 3; missing path opens nothing).
- `terminal_path_opens_relative_to_the_tab_folder` — AC-L3 in a terminal tab.
- `only_http_and_https_urls_without_controls_go_to_the_opener` — AC-L4 schemes, controls, spaces, leading `-`, length cap.
- `file_uris_name_this_machine_only` — AC-L4 file URI host / escapes / NUL / control.
- `a_path_opens_only_as_an_existing_file_under_the_folder` — AC-L3/L4: folder, missing, symlink out, absolute outside, `../`, `~`, empty.
- `osc8_links_open_by_scheme` — AC-L4 OSC 8: https ok, file under root ok, file without Local refused, javascript/ftp/data/outside refused.
- `an_osc8_hyperlink_in_a_session_opens_its_uri_not_the_text`.
- `a_session_on_an_ssh_place_opens_urls_but_never_a_local_path` — AC-L4 / D-WS2-4 remote.
- `the_opener_gets_the_url_as_its_one_argument_without_a_shell` — AC-L4 argv (`$#`=1, URL with `$(id)`, backticks, quotes, spaces byte-identical; BROWSER unset).
- `ctrl_hover_underlines_the_link_and_a_plain_move_takes_it_away` — AC-L5 terminal.
- `ctrl_hover_underline_in_a_session_goes_when_the_screen_changes` — AC-L5 AI.
Related set for the gate (COST-10): vr-term lib tests + tests/hyperlink.rs + tests/alt_exit.rs (alt.rs changed) + tests/attach.rs (snapshot path); vr-ide links_tests, terminal_tests, terminal_full_tests, ai_tests, ui/tests/ai_view_tests, place_audit_tests, i18n_tests, remote_terminal_tests, remote_ai_tests; mapped guard `cargo test -p vr-ide --test remote_guard`; guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (fmt part run here: exit 0; clippy at the gate under USER-20). `rule-checks.sh related-tests L1` listed the whole repo (diff base = master tip), so the set above is from the changed files.

## Commands run (trimmed)
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/L1/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets
    Checking vr-ide v0.1.0 (.../worktrees/ws2-l1/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 40.71s
exit 0   (grep -c '^warning' check.log -> 0)
$ cargo fmt --all --check     -> exit 0
$ rustfmt --edition 2024 <changed files>   (only files this task changed; git status shows no other file touched)
```
Not run here (USER-20 batch): tests, clippy. `runtime: pending gate`.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| desktop opener, no shell, BROWSER dropped, leading `-` safety | capabilities.md, `grep -rn xdg-open crates` | reused `crates/vr-ide/src/ai/login.rs` `opener_command` + `OPENER` (made pub(crate)) |
| open a local file / go to line | capabilities.md (`App::open_path`, `nav::goto`) | reused `App::open_path`, `commands::nav::goto`, `focus.editor` command |
| local roots of the workspace | `Workspace::local_paths` | reused |
| OSC 8 data | alacritty_terminal 0.26 `Cell::hyperlink()` / `Flags::WRAPLINE` | reused through vr-term snapshot |
| link detection | capabilities.md, `grep -rni "link\|url" crates/vr-term/src` | new `crates/vr-term/src/hyperlink.rs` — nothing existed (link.rs is the PTY seam) |
| test grid / mouse helpers | terminal_tests (`term_app`, `typ`, `wait_text`, `tab`, `ctrl_backtick`) | reused; small local `grid`/`find` helpers in links_tests.rs |

## Self-review (COST-31, code-review-checklist)
- Correctness: ctrl press consumed only when a link resolves; release/drag swallowed per pane; stale `pressed` cleared by any new press — ok.
- Edge cases: wide chars/spacers, combining marks, wrapped lines capped at 64 rows, digits with leading zeros, u32 overflow (parse fails -> no line), empty/`~` paths, folders, FIFOs (not regular -> refused), symlinks out of root — ok.
- Contracts: no plan contract changed; `Grid` gains two fields (all literals use `..Grid::default()`, compile clean) — ok.
- Error handling: open_path error -> notice; goto error -> notice; opener spawn error -> `nav.link_failed` notice; reaper thread spawn failure returns Err — ok.
- Security: http/https/file only; control chars/whitespace refused; argv element, no shell; own process group; paths confined to canonical roots; remote panes never resolve paths locally — ok.
- Tests: one per AC path plus the real-PTY forwarding proof — ok (run at the gate).
- Performance: hover does one canonicalize per ctrl+move over a path candidate; scanning is linear in one logical line — ok. A hung network file system under a root would block that stat on the UI thread, as other local opens do (noted below).
- Maintainability: pure scanner in vr-term, policy in links.rs, one-line hooks — ok.

## Out-of-scope notes
- Ink-style agents hard-wrap long URLs with newlines (no WRAPLINE); those halves open only as far as the row shows. Claude Code prints OSC 8 for many links, which opens whole.
- The exited banner drawn over a terminal's last row can show an underline if a hovered link sits on that row (cosmetic).
- Path checks stat on the UI thread (like `open_path`).

## Experiments / scratch
- No red-proof mutation or debug edit on project files (batch mode; red proofs at the gate) — nothing to `cmp`.
- Scratch: `$TEAM_WS/qa-artifacts/L1/` (check.log; target dir deleted before hand-back).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: vr-term types/snapshot/alt/lib + new hyperlink.rs, vr-ide links.rs + one hook each in commands/terminal.rs / ai/mod.rs, render line in ui/{terminal_view,ai_view}.rs, App field, i18n key, audit row, docs/keymap.md — all in the board row's scope; out-of-scope items only in notes |
| BASE-2 | pass | no plan contract changed; `Grid` grows two fields additively (all literals use `..Grid::default()`; `cargo check --workspace --all-targets` exit 0) |
| BASE-3 | pass | tests written with the code, listed under "Tests for the gate"; red/green proofs wait for the batch gate (COST-38 / USER-20) |
| BASE-4 | pass | "Commands run" holds the real check and fmt output; test/clippy output comes from the gate (USER-20) |
| BASE-5 | pass | the one cargo check went through `run-heavy.sh` as a background task; nothing left running |
| BASE-6 | pass | code, comments and notes in English; comments say why (e.g. links.rs "A new press: a release vr-ide never saw ended the last one"); no bug history |
| BASE-9 | pass | links.rs: scheme allowlist `web_url`, control/whitespace refusal, argv-only exec via `opener_command`, paths confined by `local_file` to canonical roots, remote panes get no `Local` |
| BASE-10 | pass | no tests run here (USER-20); related set + mapped guard `remote_guard` listed for the gate |
| BASE-11 | pass | no stash/checkout/reset/restore; only edits and new files in the worktree |
| BASE-14 | pass | cargo check ran as background task b9jq3kq91; turn ended until its notification |
| BASE-15 | pass | no process stopped; nothing of mine left |
| BASE-16 | pass | `## Reuse` table; `opener_command`/`OPENER` reused; capabilities.md line added for links.rs / hyperlink.rs |
| BASE-17 | pass | no SDK/tool installed; nothing written to `$TEAM_TOOLS` |
| BASE-19 | pass | notes created at 10:14, progress lines after each step (`date` times) |
| BASE-22 | pass | new names follow neighbours: test file `links_tests.rs` beside `*_tests.rs`, i18n key `nav.link_failed` in `[nav]` beside `nav.hint`, thread name `vr-link-open` like `vr-login-path-i`, audit marker row format |
| BASE-23 | pass | entry paths: AI session and terminal tab each have tests (fake grid + real PTY for the terminal); URL, OSC 8 and path targets each tested |
| BASE-24 | pass | no git add/commit/index command run |
| BASE-25 | pass | profile guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`: part 1 `cargo fmt --all --check` exit 0 here; part 2 (clippy, a compiler run) at the batch gate per USER-20 |
| BASE-32 | pass | D-WS2-4 kept: ctrl+click only, plain click unchanged (tests `ai_plain_click_…`, `terminal_ctrl_click_…_plain_click_selects`), http/https/file only (`osc8_links_open_by_scheme`), xdg-open exec'd directly; docs/keymap.md Terminal + AI session rows |
| BASE-34 | pass | no denial met |
| BASE-35 | pass | USER-4/5/13/20 rows below |
| BASE-38 | pass | rustfmt only on the files this task changed; `git status --short` shows no other file |
| BASE-45 | pass | AC-L1..L5 and D-WS2-4 are in `01_spec-ws2.md` lines 19, 28-32 with the brief's text |
| BASE-51 | pass | no experiment on a project file (no mutation, no debug line) — nothing to restore |
| BASE-52 | pass | user words "links in the AI tool terminal cannot be clicked": AI session part -> AC-L1/AC-L3 tests on the AI pane; terminal tabs -> AC-L2; covered by tests listed |
| BASE-54 | pass | build output only in `$TEAM_WS/qa-artifacts/L1/target`, removed before hand-back |
| BASE-55 | n-a | TUI/window app, no e2e suite in the profile; screen flows covered by TestBackend tests and the real-PTY test |
| COST-1 | pass | the only heavy command (cargo check) went through `run-heavy.sh` |
| COST-3 | pass | no sleep/poll loop by the agent; background task + notification |
| COST-8 | pass | edits with Edit, `perl -pi -e` on single files, one `sed -i` on one line of one file; new files with one Write each; no python heredocs |
| COST-9 | pass | nothing left running: the background check finished (exit 0); no server, watcher or browser started |
| COST-10 | pass | related set listed in "Tests for the gate" (rule-checks related-tests output was the whole repo; set derived from changed files incl. tests naming them) |
| COST-13 | pass | scratch only in `$TEAM_WS/qa-artifacts/L1/`; no disk search for tools |
| COST-16 | pass | check output to `qa-artifacts/L1/check.log`; read only its tail and warning count |
| COST-26 | pass | no suite or e2e run (batch gate) |
| COST-31 | pass | `## Self-review` section above |
| COST-37 | pass | the check used the brief's `CARGO_TARGET_DIR` under qa-artifacts/L1 through run-heavy.sh |
| COST-38 | pass | batch mode: only the profile's `check` command, once; tests listed under "Tests for the gate" |
| COST-39 | pass | run-heavy.sh reported no leftover processes (stderr in check.log clean) |
| USER-4 "never change other applications or system settings to make a feature work" | pass | only the existing desktop opener is exec'd; no system/app setting touched |
| USER-5 "vr-ide's own window is the reference for keys; one key per command; never add a fallback key" | pass | no key binding added; ctrl+click is a mouse gesture with no fallback; window frontend passes ctrl in `live.mods` (vr-window/src/app.rs CursorMoved/MouseInput) |
| USER-13 "vr-ide code is the primary decision maker" | pass | links.rs decides scheme, path containment, remote vs local, swallowing the release, focus after open — nothing left to the model or the user |
| USER-20 "batch mode: write code and tests without running cargo build/test/clippy; one compile check" | pass | exactly one `cargo check --workspace --all-targets` (background, exit 0); target dir deleted before hand-back |
| AC-L1 | pass | `ai_ctrl_click_opens_a_url_once_and_the_program_gets_no_part_of_it`, `terminal_mouse_program_gets_no_part_of_a_link_click` (runtime: pending gate) |
| AC-L2 | pass | `terminal_ctrl_click_opens_a_url_and_a_plain_click_selects`, `terminal_url_wrapped_over_two_rows_opens_whole`, vr-term `urls_leave_out_trailing_punctuation`, `a_url_wrapped_over_rows_opens_whole`, tests/hyperlink.rs wrap test (runtime: pending gate) |
| AC-L3 | pass | `ctrl_click_on_path_line_col_opens_the_file_at_that_line`, `terminal_path_opens_relative_to_the_tab_folder`, `a_path_opens_only_as_an_existing_file_under_the_folder` (runtime: pending gate) |
| AC-L4 | pass | `only_http_and_https_urls_without_controls_go_to_the_opener`, `file_uris_name_this_machine_only`, `osc8_links_open_by_scheme`, `the_opener_gets_the_url_as_its_one_argument_without_a_shell`, `a_session_on_an_ssh_place_opens_urls_but_never_a_local_path` (runtime: pending gate) |
| AC-L5 | pass | implemented (small): `ctrl_hover_underlines_the_link_and_a_plain_move_takes_it_away`, `ctrl_hover_underline_in_a_session_goes_when_the_screen_changes`; window and --tui share `ui::render` (runtime: pending gate) |
| AC-P3 | pass | fix round 1 (coordinator addition): one-cell click copies nothing, drag copies: `terminal_one_cell_click_keeps_the_clipboard_and_a_drag_copies`, `ai_one_cell_click_keeps_the_clipboard_and_a_drag_copies` (runtime: pending gate) |
n-a: BASE-7 (no commit in this task; leader commits) · BASE-8 (no dependency added) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted except my own target dir; no shared environment) · BASE-18 (no agents started) · BASE-20 (nothing removed) · BASE-21 (no secrets handled) · BASE-26 (not a rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code changed) · BASE-29 (no browser session used) · BASE-31 (no containers) · BASE-33 (no other system's state relied on) · BASE-36 (within the app's scope) · BASE-37 (new feature, not a runtime defect fix) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no sign-in) · BASE-42 (no test-runner settings changed) · BASE-43 (no access rule) · BASE-44 (no fake data adapter flow) · BASE-46 (runtime evidence comes from the gate on the final code) · BASE-47 (no computed value fixed) · BASE-48 (no machine state claimed) · BASE-49 (no program run with --help) · BASE-50 (developer, not a verifier) · BASE-53 (no stored value with a reset time)
n-a: COST-2, COST-4, COST-11, COST-19, COST-20, COST-21, COST-24 (no tests, e2e or qc checks run in batch mode) · COST-5, COST-6, COST-7 (no browser, sweep or API reads) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI or deploy wait) · COST-15, COST-17 (no goldens regenerated; existing snapshots unchanged because hover is off in them) · COST-18 (no full-suite run) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flaky test met) · COST-30 (reviewer rule)
- 10:29 rule table ok (rule-checks notes-table); capabilities line added; target dir removed. DONE L1

DONE L1

## Fix round 1
Brief: review_L1.md findings (major 1, minor 5, nit 2) + coordinator addition AC-P3 (one-cell click copies nothing). Base 59bbeae, worktree ws2-l1. Batch mode (USER-20).

### Progress
- 11:00 read review_L1.md, `git show 59bbeae`, links.rs, hyperlink.rs, snapshot.rs, terminal_view.rs, ssh_view.rs, ai_view.rs, status_bar.rs, alacritty 0.26 `Hyperlink` (Arc<{id,uri}>, derives Eq), TermTab foreground helpers, copy_selection in commands/terminal.rs + ai/mod.rs
- 11:25 code + tests written for all findings and AC-P3; rustfmt --edition 2024 on the 13 changed .rs files (rc 0); queued the one cargo check (background, USER-20)
- 11:27 cargo check --workspace --all-targets: exit 0, 0 warnings (qa-artifacts/L1/check-r1.log); cargo fmt --all --check exit 0; target dir removed

### Per finding
- MAJOR snapshot.rs `hyperlinks()` — fixed. `vr_term::MAX_LINK_LEN` (8192, new in hyperlink.rs, exported) — a URI over it is no run. The previous cell's `Hyperlink` is kept and the same link is told by `std::ptr::eq` on its URI `&str` (cells written under one OSC 8 share the Arc's buffer: O(1) per cell); only a link from another OSC 8 sequence is compared/copied, charged to `HYPERLINK_BUDGET` (256 KiB per snapshot; past it, links are left out). Same-URI runs from separate sequences still merge (old behaviour). `links::MAX_URL` = `vr_term::MAX_LINK_LEN`.
- minor 1 quadratic scan — fixed. `trim_end` counts `( ) [ ]` once and decrements as it cuts; `scan` walks the ordered URL list with one cursor (`url_start` bound) instead of `find`/`any` per char.
- minor 2 URL cut at the bottom edge / 64-row cap (AC-L2) — fixed. `link_at`: when the last joined row still wraps and no whitespace follows the match to the end of the joined text, nothing opens; when the first joined row is a continuation (cap) and the match starts at index 0, nothing opens. Not covered: a URL that began ABOVE the top visible row while scrolled back (the snapshot has no WRAPLINE of the row above the viewport); its visible half has no scheme, so it is not a URL (it can only be taken as a path, which opens only when that file exists under the roots).
- minor 3 foreground cwd (USER-13) — fixed. `local_of` (terminal): when the tab runs and the shell is not in the foreground, base = `/proc/<foreground_pgid>/cwd`; no `Local` when the pgid, its `comm` or its cwd cannot be read, or the program is in `REMOTE_PROGRAMS` (ssh, mosh, mosh-client, autossh, sshpass, telnet, docker, podman, kubectl). Shell in foreground, an exited tab or a fake tab: old base (shell cwd, start folder, first root).
- minor 4 underline in full screen / over the banner (AC-L5) — fixed. `render_cells` takes `hover: Option<(&Links, Pane)>` and calls `links::underline` after the cells and before the scrollback indicator; `render_grid` (panel + f11/SSH full screen) passes `&app.links`, and draws the exited banner after; `ai_view` passes `(&app.links, Pane::Ai)`. The separate `underline` calls in terminal_view/ai_view are gone.
- minor 5 low security (CWE-451) — fixed. `web_url` and `file_uri_path` refuse Unicode Cf characters (`is_format`: U+00AD, U+0600-0605, U+061C, U+06DD, U+070F, U+0890-0891, U+08E2, U+180E, U+200B-200F, U+202A-202E, U+2060-2064, U+2066-206F, U+FEFF, U+FFF9-FFFB, U+110BD, U+110CD, U+13430-1343F, U+1BCA0-1BCA3, U+1D173-1D17A, U+E0001, U+E0020-E007F). On ctrl+hover of an OSC 8 link whose URI differs from its (trimmed) text, ` → <uri>` (through `ui::safe_text::sanitize`, cut to the width, popup style) is drawn over the grid's bottom row (top row when the link is on the bottom row), as VTE's overlay does. Deviation from the reviewer's "status row": an SSH session's status row may show only what vr-ide validated (SEC-S12, ssh_view.rs module doc), and the remote side controls the URI; drawing it inside the grid works the same in panel, AI, f11 and SSH views.
- nit `from_str_radix` sign — fixed: `percent_decode` requires two ASCII hex digits.
- nit underline after ctrl release — not done (noted): crossterm (TUI) reports no modifier-only key events without the kitty "report all keys" flag, and the window frontend's `ModifiersChanged` (vr-window/src/app.rs:414) only updates `live.mods`; routing it into the App needs a new event kind in both frontends, more than a cheap hook. The underline (and target overlay) go at the next mouse event, as before.
- AC-P3 (coordinator addition from P1) — fixed. `copy_selection` in commands/terminal.rs and ai/mod.rs: a selection whose anchor == head (press and release on one cell) is cleared and nothing is copied. A drag still copies. A ctrl+click on a link never starts a selection (swallowed press/release), so the two paths do not meet.

### Files changed (round 1)
crates/vr-term/src/hyperlink.rs, crates/vr-term/src/snapshot.rs, crates/vr-term/src/lib.rs, crates/vr-term/tests/hyperlink.rs, crates/vr-ide/src/links.rs, crates/vr-ide/src/links_tests.rs, crates/vr-ide/src/ui/terminal_view.rs, crates/vr-ide/src/ui/ssh_view.rs, crates/vr-ide/src/ui/ai_view.rs, crates/vr-ide/src/commands/terminal.rs (copy_selection only), crates/vr-ide/src/ai/mod.rs (copy_selection only), crates/vr-ide/src/place_audit_tests.rs (links.rs local 6 -> 7: the new `/proc/<pgid>/cwd` read), crates/vr-ide/src/remote_terminal_tests.rs (render_grid's new `links` argument), docs/keymap.md (Terminal row). handle_mouse hooks untouched; no paste, ai.new/picker or team/switch code touched.

### Tests for the gate (round 1; each fails on 59bbeae)
vr-term unit (`crates/vr-term/src/snapshot.rs`):
- `an_over_long_uri_gives_no_run` — MAJOR: a URI over MAX_LINK_LEN gives no run; one at the cap does.
- `distinct_long_links_stay_within_the_budget` — MAJOR: 400 cells, each its own ~8 KiB link: copied bytes <= HYPERLINK_BUDGET, fewer than 400 runs.
- `neighbouring_cells_of_one_link_make_one_run_per_row` — the pointer fast path and the same-URI merge keep the old runs (regression guard).
vr-term integration (`crates/vr-term/tests/hyperlink.rs`, real emulator):
- `an_over_long_osc8_uri_reaches_the_snapshot_as_no_link` — MAJOR end to end: text drawn, `Grid.hyperlinks` empty.
vr-term unit (`crates/vr-term/src/hyperlink.rs`):
- `hostile_text_scans_in_linear_time` — minor 1: `https://a` + 60k `)` and 10k URLs with paths between, under 3 s (the old trim recount is ~7e9 compares).
- `a_link_running_on_below_the_screen_opens_nothing` — minor 2 bottom edge (also trailing `.` before the edge; a link followed by a space still opens).
- `a_link_cut_by_the_joined_rows_cap_opens_nothing` — minor 2 cap, tail and head.
vr-ide (`crates/vr-ide/src/links_tests.rs`):
- `a_path_opens_from_the_folder_of_the_program_holding_the_terminal` — minor 3: real /bin/sh, `(cd sub && echo x.rs:2 && exec cat)`, ctrl+click opens sub/x.rs line 2 (59bbeae opened ./x.rs).
- `a_path_printed_under_a_typed_ssh_never_opens_locally` — minor 3: `./bin/ssh` (symlink to /bin/cat, comm `ssh`) in the foreground: nothing opens.
- `ctrl_hover_underlines_in_full_screen_too` — minor 4 (f11 view).
- `the_exited_banner_is_never_underlined` — minor 4 (hovered link on the banner row).
- `ctrl_hover_on_an_osc8_link_shows_a_target_that_differs_from_its_text` — minor 5: ` → https://evil.example/steal` shown; none for text == target, a plain URL, or without ctrl.
- `invisible_format_characters_and_signed_escapes_refuse_a_link` — minor 5 Cf + nit `%+1`.
- `terminal_one_cell_click_keeps_the_clipboard_and_a_drag_copies` — AC-P3 terminal (+ ctrl+click on a link leaves the clipboard too).
- `ai_one_cell_click_keeps_the_clipboard_and_a_drag_copies` — AC-P3 AI session.
Related set for the gate: as in round 1 (vr-term lib + tests/hyperlink.rs + tests/alt_exit.rs + tests/attach.rs; vr-ide links_tests, terminal_tests, terminal_full_tests, ai_tests, ui/tests/ai_view_tests, place_audit_tests, i18n_tests, remote_terminal_tests, remote_ai_tests; guard remote_guard) plus ssh_view's tests (`grep -rl ssh_view crates/vr-ide/src` test files) since render_grid's signature changed; snapshots: `ui/snapshots` unchanged expected (hover is off in them).

### New states (round 1)
- `Hover.target` (cached OSC 8 URI for the overlay): lives only until the next mouse event (route_mouse clears hover) and is drawn only while the hovered cells still hold the same text (`Hover::holds`), so a changed screen, Esc, a second hover or a quit cannot leave a stale target; no thread, no I/O.
- Foreground lookup (`/proc/<pgid>/comm`, `/proc/<pgid>/cwd`): runs on ctrl+move/click only, on the UI thread like the existing `/proc/<pid>/cwd` read (procfs, never a network FS); a process that exits between the reads gives `None` (no path opens), never a wrong folder.
- No new thread, job or retry path.

### Commands run (round 1, trimmed)
```
$ rustfmt --edition 2024 <13 changed .rs files>          -> rc 0 (git status: only the 14 listed files modified)
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/L1/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets
    Checking vr-ide v0.1.0 (.../worktrees/ws2-l1/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 40.44s
exit 0   (grep -c '^warning' check-r1.log -> 0)
$ cargo fmt --all --check                                  -> exit 0
$ rm -rf $TEAM_WS/qa-artifacts/L1/target
```
Not run (USER-20): tests, clippy — at the batch gate.

### Self-review (round 1, COST-31)
- Correctness: pointer equality only between live Arcs of one capture (all held in `raw`), so equal addresses mean the same link; empty URIs share a dangling address but are equal anyway. Cut checks leave the existing wrap tests green by construction (their last joined row does not wrap).
- Security: Cf refusal on both URL paths; overlay text sanitized and width-cut; SSH status row untouched (SEC-S12); remote logins typed in a local tab get no `Local`.
- Performance: per snapshot O(cells) plus at most 256 KiB of URI work; scanner linear.
- Contracts: `render_cells`/`render_grid` gained one parameter (all 4 callers updated); `links::underline` signature changed (only caller is render_cells).

### Rule compliance (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round-1 diff = the files listed above; P1 paste, W1 ai.new/picker, TM team/switch code untouched; handle_mouse hooks unchanged |
| BASE-3 | pass | a test per finding listed under "Tests for the gate (round 1)", each failing on 59bbeae by construction; run at the batch gate (USER-20) |
| BASE-4 | pass | real check/fmt output above |
| BASE-9 | pass | Cf refusal (`is_format`), hex-only escapes, MAX_LINK_LEN cap in the snapshot, OSC 8 target shown sanitized, remote foreground gets no `Local` |
| BASE-19 | pass | progress lines 11:00 / 11:25 / 11:27 in this section |
| BASE-32 | pass | review findings applied as written; one deviation (target overlay in the grid, not the status row) explained under minor 5 with SEC-S12 |
| BASE-38 | pass | rustfmt only on the 13 changed .rs files |
| BASE-51 | pass | no red-proof mutation or debug edit on project files this round |
| BASE-54 | pass | target dir only under qa-artifacts/L1, removed |
| COST-1 | pass | the check ran through run-heavy.sh |
| COST-9 | pass | background check finished (exit 0); nothing started, nothing left running |
| COST-26 | pass | no test run; the one allowed check only |
| COST-31 | pass | "Self-review (round 1)" above |
| COST-38 | pass | batch mode: one `cargo check`, tests listed for the gate |
| USER-4 | pass | no other application or system setting touched |
| USER-5 | pass | no key added; ctrl+release clearing not added (would need a modifier event, noted) |
| USER-13 | pass | code decides the base folder from the foreground process, refuses remote-login foregrounds, refuses Cf links, bounds link work, skips one-cell copies |
| USER-20 | pass | one queued `cargo check --workspace --all-targets` (exit 0, 0 warnings); target dir deleted |
| AC-L2 | pass | cut links open nothing: `a_link_running_on_below_the_screen_opens_nothing`, `a_link_cut_by_the_joined_rows_cap_opens_nothing` (runtime: pending gate) |
| AC-L3 | pass | relative paths from the foreground program's folder: `a_path_opens_from_the_folder_of_the_program_holding_the_terminal` (runtime: pending gate) |
| AC-L4 | pass | `a_path_printed_under_a_typed_ssh_never_opens_locally`, `invisible_format_characters_and_signed_escapes_refuse_a_link`, `ctrl_hover_on_an_osc8_link_shows_a_target_that_differs_from_its_text` (runtime: pending gate) |
| AC-L5 | pass | `ctrl_hover_underlines_in_full_screen_too`, `the_exited_banner_is_never_underlined` (runtime: pending gate) |
| AC-P3 | pass | `terminal_one_cell_click_keeps_the_clipboard_and_a_drag_copies`, `ai_one_cell_click_keeps_the_clipboard_and_a_drag_copies` (runtime: pending gate) |
n-a (round 1): all other BASE/COST IDs keep their round-0 rows in the main `## Rule compliance` table (not re-exercised this round: no dependency, commit, removal, data, browser or e2e step).
- 11:30 notes-table ok (BASE-1..55 COST-1..39 AC-L1..L5 AC-P3); nothing left running. DONE L1 (fix round 1)

DONE L1

## Quick pass 1

Findings from `review_L1.md` `## Re-check (fix round 1)`:
- Low security: the ctrl-hover target line cut a long host at the grid edge. Fixed in `crates/vr-ide/src/links.rs` with `fit_target`, called from `underline`. The scheme and host (the whole authority) stay whole and only the path is shortened with a trailing `…`. When scheme+host do not fit, it shows `…` plus the host's right-most cells. Width is measured in display cells.
- Nit: the module doc, the `Hover.target` doc and the L1 comment in `crates/vr-ide/src/place_audit_tests.rs` now say the target is drawn inside the grid and that relative paths use the foreground program's folder.
- Test: `a_hovered_target_keeps_its_scheme_and_host_whole_and_cuts_only_the_path` in `crates/vr-ide/src/links_tests.rs` covers a long host in a wide row (path cut), a long host in a narrow row (host's domain end kept, leading ellipsis) and a short target (unchanged).

Command (USER-20, one queued check plus one re-run):
- `cargo check --workspace --all-targets`: the first run failed on a stray `$1` that my own perl edit left in links.rs. I fixed it, and the second run printed `Finished dev profile`.
- Tests were not run (batch gate). The target dir is removed.

## Rule compliance
| ID | Evidence |
|---|---|
| BASE-10 | Only related files were touched. |
| BASE-19 | This notes section. |
| BASE-24 | Nothing staged or committed. |
| BASE-38 | rustfmt ran only on links.rs and links_tests.rs. |
| BASE-54 | Build output went to `qa-artifacts/L1q1` and was removed. |
| COST-9 | Nothing left running. |
| USER-20 | One check plus a re-run after a failure, as allowed. |
| USER-13 | The cut is decided by code, deterministically. |

n-a: all other BASE-1..55, COST-1..39, USER-4, USER-5.
