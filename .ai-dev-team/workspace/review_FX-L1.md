# Review FX-L1 — re-check of the 2 Phase 5 security findings (by reading, USER-20)

Scope: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-fx-l1 show 952cb3f`. Notes: 04_dev_FX-L1.md. I ran no cargo and wrote no project file.

Verdict: **CHANGES_REQUESTED** — major 1, minor 1, nit 1.

## Findings

[major] crates/vr-ide/src/links.rs:210 (`h.drawn.set(true)`) with ui/terminal_view.rs:335-361 and ui/ai_view.rs:97-105 — `drawn` means "written to the buffer", not "visible". The exited banner covers the target line, and the hidden target opens on the second click (finding 1 not closed).
Scenario: a script prints `ESC]8;;https://evil.example ESC\ https://github.com/login ESC]8;; ESC\` on a row other than the last one, then exits. `underline` draws " → https://evil.example" on the grid's bottom row and sets `drawn = true`. `render_grid` then paints the exit banner over that whole row (terminal_view.rs:337-361). For an exited AI session with `reserved == 0`, `render_exited` paints the bottom rows of `cells`. The user's first ctrl+click shows nothing visible and is swallowed, so they click again. `seen` is true and `https://evil.example` opens without ever having been on screen. The scrollback indicator (terminal_view.rs:416-420) can also cover the host on the top row in a narrow pane. When `width < 4`, `fit_target` leaves no host but `drawn` is still set to true.
Fix: decide `drawn` after everything is drawn over the grid. Option 1: `underline` returns the rect and text of the target line, and the renderers clear `drawn` when the banner, exited lines or scroll indicator overlap that rect. Option 2: check the frame buffer at the end of the frame and set `drawn` only if those cells still hold the text. In both cases, keep `drawn = false` when `fit_target` cut the host (scheme and host not whole). Add a test: an exited terminal tab with a disguised link above the bottom row, two ctrl+clicks with a frame between them, nothing opened.

[minor] crates/vr-window/src/app.rs:414-419 / input/mouse.rs:99-112 — the synthetic `Moved` on a ctrl change moves the selection of an open menu to the row under a still pointer.
Scenario: the explorer context menu (explorer_menu.rs:286) or the AI tab menu (tab_menu.rs:490) was opened from the keyboard, and the user selected "Rename" with the arrow keys. The pointer rests over "Delete" or "Remove account…". Pressing ctrl (any ctrl+key) sends `Moved` at that cell, `selected` jumps to that row, and Enter then acts on it. `cell` is also never cleared when the pointer leaves the window, so the event can come at a stale edge cell. Dialog buttons are not affected (ConfirmDialog reacts only to `Down`).
Fix: send the synthetic event only when a link can react to it. For example, use a distinct kind or flag (`Moved` with a "modifier-only" marker that `links::mouse` honours and the other handlers ignore). Alternatively, route a modifier change straight to the link hover refresh, not through `route_mouse`. Clear `MouseInput.cell` on `CursorLeft`.

[nit] Same source — a program with any-motion tracking (1003) receives one extra motion report with the ctrl bit on each ctrl press or release (commands/terminal.rs:2174). The notes accept this. The flag above would also stop it.

Confirmed fixed:
- Stale `before`: `route_mouse` overwrites it on every event, and `same()` compares pane, cells, cell text and target.
- A target changed between frames, a resize, a scroll or another pane is shown again, never opened.
- A press in the same batch as its hover has `drawn == false`, so it does not open.
- The show-press is swallowed through `pressed`, and Drag/Up put the hover back.
- Plain URLs and paths open on the first click.
- (2) `local_file` refuses the cleaned written path before any disk call, and the canonical path before `metadata`. A literal path, `..`, a symlink, `file://` and `path:line` all go through it. `hit` returns None, so nothing is underlined, and `run` repeats `in_accounts`.
- The residue is acceptable: `canonicalize` lstat's the components of a symlinked route into the folder. It opens and reads nothing, and only a same-uid process can plant that link.

Out of scope, `App::open_path` without a guard: yes, other callers reach it with an accounts path when a root holds the state dir (for example `$HOME`). These are user-driven and existed before this run, so they do not block FX-L1:
- Go to File (palette.rs:256): `file_index` walks hidden files (`hidden(false)`, file_index.rs:339) and lists `.local/state/vr-ide/accounts/<name>/…`.
- Project search (search.rs:1217): vr-search project.rs:66 also walks hidden files, so it reads the account files' contents.
- The explorer (explorer.rs:1315, 2293) when hidden files are shown.
- The typed Open (file.rs:709), the CLI argument (main.rs:210), and session restore (session.rs:775).

Suggested follow-up row: a SEC-16 guard in `App::open_path`, and the accounts folder excluded from the file index, project search and the explorer listing.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/links.rs | read |
| crates/vr-ide/src/app.rs | read (route_mouse) |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-window/src/app.rs | read |
| crates/vr-window/src/input/mouse.rs | read |
| crates/vr-ide/src/links_tests.rs | skipped — test names checked against the notes |
| crates/vr-window/src/input/mouse/tests.rs | skipped — one unit test, per the notes |

## Rule check FX-L1
| Rule | Result | Evidence |
|---|---|---|
| SEC-16 | pass | links.rs `local_file`: written-path check before any disk call, canonical check before `metadata`; `run` calls `in_accounts`; lstat residue of `canonicalize` only (accepted). Other `open_path` callers: follow-up, not this task |
| AC-L1 | pass | window: ctrl press → synthetic Moved shows target, first click opens; plain URLs unchanged; press swallowed (`pressed`) |
| AC-L2 | pass | terminal tab same hook; wrapped URLs unchanged |
| AC-L3 | pass | `path:line` via `local_file`, editor open unchanged |
| AC-L4 | pass | scheme/argv/control checks unchanged; remote panes still get no `Local` |
| AC-L5 | fail | target counted as shown while the exit banner / exited lines / scroll indicator cover it (major) |
| USER-13 | pass | open/show decided by code (`same` + `drawn`); the gap is in what code counts as drawn |
| USER-20 | pass | developer: one queued cargo check, exit 0; reviewer ran no cargo |

CHANGES_REQUESTED FX-L1 — major 1, minor 1, nit 1

## Re-check fix round 1
Diff: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-fx-l1 show HEAD` (d8a0b26). Read only; I ran no cargo and wrote no project file.

| Finding | Result | Evidence |
|---|---|---|
| major: `drawn` = written, not seen | fixed | `underline` only records `TargetLine` when `target_line` keeps scheme + host whole (`whole` = shown starts with `target[..host_end]`; width < 4 or a too-wide host is never recorded). `ui::render_with` = `frame_start` → `draw_frame` → `frame_end(frame.buffer_mut())`. `frame_end` sets `drawn` only when every cell the line wrote still holds its symbol after the whole frame: exit banner, `render_exited`, scroll indicator, menus, dialogs and palette are all drawn before it. `frame_start` drops a stale line, so a pane not drawn this frame can never count as seen. Every production draw goes through `ui::render` → `render_with`: event_loop.rs:434, main.rs:307 (team.rs:312 is a test). No path leaves a stale `drawn = true`: it is rewritten at every frame end and lives on the Hover object, and a new hit starts at false. |
| minor: synthetic Moved reaches menus / stale cell | fixed | A marked event (`MODIFIERS_ONLY` = HYPER\|META) makes `route_mouse` return right after `follow_modifiers`, before `remote::handle_mouse`, dialogs, picker, menus, palette, views and program forwarding. `follow_modifiers` re-hovers only with ctrl held, only inside a grid drawn last frame (`grid_rect`, reset in `frame_start`), and never while a dialog, picker, palette, explorer menu or AI menu is open. `CursorLeft` sets `outside`, and `modifiers_changed` returns None until the next `CursorMoved`. |
| nit: motion report to 1003 programs | fixed | Same early return: the terminal view never sees the marked event. |

Marker: a real event cannot carry it. The window maps only shift, ctrl, alt and super (`input/key.rs:49-56`, used for every real pointer event). crossterm's mouse reports in `--tui` carry only shift, alt and ctrl. The compile-time assert keeps the two constants equal under `feature = "window"`.

IME preedit overlay (open item): accepted, nit, not a finding. vr-window paints the preedit after the frame, at the drawn cursor, only while text is being composed. It can hide a few cells of the target row only when the program's cursor is on that row and the user is composing during the ctrl+click. Exploiting that needs the user's own composition at that moment. Record it as a known residual in docs or the notes; no change is needed.

New issues: none. Unverified build state (notes): `#[cfg(test)]` was added to `target_text` after the round's one cargo check. It is used only by `links_tests`, so the gate compiles it.

Rule check update: AC-L5 pass (a covered or cut target never counts as shown; ctrl hover follows the key in window mode) · AC-L1/L2 pass (no program motion or menu side effects) · SEC-16 pass (unchanged) · USER-13 pass · USER-20 pass.

APPROVED FX-L1 — blocker 0, major 0, minor 0 open (nit: IME preedit residual, accepted)
