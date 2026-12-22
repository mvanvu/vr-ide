CHANGES_REQUESTED MP-3

Scope: commit 40529c5f, read at the commit. Nothing was built, run or seen on a screen. Counts: 0 blocker, 1 major, 7 minor.

## Findings

[major] crates/vr-ide/src/media.rs:853 — a "not connected" answer applied while the link is up leaves the tab stuck (AC-10, BASE-23)
Scenario: a server picture is loading when the link drops. The read fails with `NotConnected`, but `connected()` still (or again) says Connected when `apply` runs: `tab.load = !connected` becomes false and the body becomes `Failed(NotConnected)`. The tab then says "the file shows here once you reconnect", yet `ensure` never starts a read again, also not after the next reconnect (`files_changed` names only files that changed). Only opening the file again or Reload gets it out. `RemoteFs::read_max` also returns `Disconnected` for an unexpected answer on a live link, with the same result.
Reachability: the state follows from the code. How often it happens is uncertain: the order in which `Session` reports the drop and fails its open calls was not read. The time window is short.
Fix: do not decide this from the link state at apply time. Keep `load = true` for `NotConnected` and stop a tight loop in another way: remember that the last read failed this way and let `ensure` retry after a short pause, or when the place reports `Reconnected`.
Test: a decode-free read that answers `NotConnected` while the place is connected; then a reconnect and a frame -> the picture is read.

[minor] crates/vr-ide/src/media.rs:635 — English error text in the Vietnamese interface (AC-13, BASE-16)
Scenario: a picture without read permission, on this machine or on a server, gives `DocError::PermissionDenied`. `read_failure` keeps `e.to_string()`, so the translated `media.failed` line ends in the English error message "permission denied: <path>". The translated text `doc.permission_denied` exists and the other open routes use it through `i18n::doc_error`.
Fix: keep the `DocError` (or a `Failure::Denied`) and word it in `message` with `i18n::doc_error(app.lang(), …)` and `sanitize`.
Test: a chmod 000 picture with the interface in Vietnamese.

[minor] crates/vr-ide/src/media.rs:1094 — a mouse release over a picture is swallowed and a text selection stays "in progress" (BASE-47)
Scenario: start selecting text in a text tab; before the button is released the picture tab becomes active (tab key, or a late server open). The release over the picture returns true from `handle_mouse` (`_ => return inside`), so app.rs:2105 never clears `app.dragging`. Back in the text tab, a press on the tab strip dragged into the text selects text. The next release outside a picture clears it.
Fix: let `Up(Left)` with no media drag fall through (return false), or clear `app.dragging` there.
Test: Down in a text tab, `set_active` on a picture, Up in the editor area -> `dragging` is false.

[minor] crates/vr-ide/src/place_jobs.rs:1484 — `recheck_media` ignores `quiet` (BASE-47)
Scenario: after a reconnect `files_changed` shows one notice that names every changed file and calls `recheck_at(.., quiet = true)`. A deleted picture still adds its own warning through `media::checked`; ten deleted pictures give ten extra warnings. Text tabs are only marked.
Fix: pass `quiet` on and skip the warning in `checked`.
Test: `files_changed` with two deleted pictures -> one notice, both tabs marked deleted.

[minor] crates/vr-ide/src/commands/search.rs:1704 — Replace in Project gives a false reason for an SVG open as a picture (USER-25, BASE-47)
Scenario: an SVG is open as a picture and matches a project replace. Its row says "open read-only (not UTF-8); not replaced" although the file is UTF-8. The file is left alone, which is right (AC-9), but the reason sends the user the wrong way.
Fix: test `media::is` first and use a text of its own, such as "open as a picture; close its tab to replace here", in both languages (`worker_text`).
Test: preview with an open SVG picture tab -> that text, file bytes unchanged.

[minor] crates/vr-ide/src/commands/nav.rs:18, crates/vr-ide/src/ui/find_bar.rs:32 — text tools still act on the empty document (BASE-47)
Scenario: Go to Line on a picture opens a question about a 1-line file and then does nothing visible. A find box left open in File scope stays over the picture and says "No results". Neither place is in the notes' `## Readers`.
Fix: use `media::no_text` in both, as ctrl+f already does: the "no file" notice for Go to Line, no File-scope rows over a picture.
Test: both commands on a picture tab.

[minor] crates/vr-ide/src/commands/search.rs:1296 — opening a server file from the search results skips the retry (BASE-23)
Scenario: a server SVG tab shows a failure. Opening the same file from the project search only calls `set_active`; `opened_again` runs in `open_path` and `open_at_then` only, so this route does not retry.
Fix: call `media::opened_again(app, i)` before `set_active`.
Test: failed server SVG tab, file readable again, open its search result -> a new read.

[minor] crates/vr-ide/src/media.rs:942 — an animation keeps waking and repainting a minimised window
Scenario: a GIF tab is active and the window is minimised or fully covered. `next_wake` has no window state, `vr-window` handles no `WindowEvent::Occluded`, and each frame is a new `Picture` that is scaled again. AC-5 names only hidden and inactive tabs, so this is not an AC fail. It costs CPU and battery for nothing on screen.
Fix: pass the occluded state from `vr-window` to the app and return `None` from `next_wake`, with no frame step in `tick`, while it is set. This touches vr-window, outside this task: the leader decides where it goes.

## Notes, not findings
- MP-4B: New File `x.svg` in the explorer opens the empty file as a damaged picture nobody can type into. "Open as text" should cover this route by itself.
- MP-3T: the notes' lists do not name these cases: the replace claim is released when a media open fails (`open_path`, `open_result`); keys and mouse with a dialog, palette or explorer menu open; tab hit areas and close button for a name with control characters (D7). Add them with the tests named above.

## What was checked and holds
- Writers of a document, found by an own search: `save_doc`, `keep_mine`, `answer_replace`, `save_as`, `save_as_doc`, `start_save`, `save_as_remote`, `save_as_confirmed` are all refused on a media tab. The revert in changes.rs writes the committed bytes on the user's order and then goes through `reload_doc`.
- Routes that set `read_only` or replace content: `Document::reload` (file.rs:864, app.rs:2247) and `apply_fresh` (place_jobs.rs:1363, 1444) are not reached for a media tab. changes.rs:925 replaces only the diff tab, slash.rs:1461 only the key table.
- Stale answers: matched by document id, job id, path and `stale`. `close_doc` is the only place that removes a document, and it cancels the worker.
- Decode turns: released by `Drop`, and the panic is caught inside the turn.
- D7: `label` is the one source of the strip's widths, drawing and hit areas, so they stay in step for ordinary tabs.
- Keys: dialog, form, folder picker, menu, rename field, palette, terminal and find box all take the key before `media::handle_key`.

## Not checked
The context limit ended the reading. Not read: `render_svg` and `backend.rs` `set_pictures` (MP-2 and MP-1 code), what Save As does with another open tab on its target, the drop order inside `Session`. No visual check: no screenshots exist.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/commands/edit.rs | read |
| crates/vr-ide/src/commands/explorer.rs | read |
| crates/vr-ide/src/commands/file.rs | read |
| crates/vr-ide/src/commands/find.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/git.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/main.rs | read |
| crates/vr-ide/src/media.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/place_jobs.rs | read |
| crates/vr-ide/src/recovery.rs | read |
| crates/vr-ide/src/ui/editor_view.rs | read |
| crates/vr-ide/src/ui/media_view.rs | read |
| crates/vr-ide/src/ui/mod.rs | read |
| crates/vr-ide/src/ui/status_bar.rs | read |
| crates/vr-ide/src/ui/tabs.rs | read |
| crates/vr-ide/src/window_frontend.rs | read |

"read" means the file's whole diff in the commit, plus the callers named above; the two new files were read in full.

## Rule check MP-3
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 21 files, all in the task's area; D7 is the one change outside media tabs and serves SEC-MP-15 |
| BASE-2 | pass | `read_media`, `set_pictures`, `svg_child_if_asked` and the `Image` fields are used as in the plan's contract changes 1-8 |
| BASE-3 | n-o | MP-3T writes the tests; the cases missing from the notes are listed under Notes |
| BASE-6 | pass | added comments are English, no history; `rule-checks.sh comments`: every hit in the first 60 lines of output is tagged `other` |
| BASE-9 | pass | kind from a fixed list of extensions, size limits passed to `read_media`, names sanitized |
| BASE-16 | fail | `i18n::doc_error` not reused for read errors, media.rs:635 |
| BASE-23 | fail | search.rs:1296 skips `opened_again`; `NotConnected` path, media.rs:853 |
| BASE-32 | pass | D-MP-1, 3, 4, 5, 6 and 9 seen in the code (`open`, `scale`, `ZOOMS`, `half_blocks`, `ensure`) |
| BASE-47 | fail | readers missed: Go to Line, File-scope find box, replace preview text, `quiet`, `app.dragging` |
| BASE-56 | pass | no setting or option added; one state struct per tab |
| AC-1 | pass | `open_path` and `open_at_then` cover explorer, palette, link, command line and restore; `scale` caps Fit at 1.0 |
| AC-2 | n-o | wiring read (window_frontend.rs `set_pictures`, media_view.rs `half_blocks`); needs the built window and --tui |
| AC-3 | pass | `media::info`: size, format, file size, zoom |
| AC-4 | pass | `handle_key` needs `Focus::Editor`; wheel zooms, drag pans |
| AC-5 | pass | `ensure` runs only for the drawn tab; `tick` and `next_wake` only for the visible one |
| AC-8 | pass | workers with `catch_unwind`; a plain message per failure |
| AC-9 | pass | own search of writers, see "What was checked and holds" |
| AC-10 | fail | images only, limit and outside question kept; the stuck state at media.rs:853 |
| AC-11 | pass | `recheck`, `recheck_media`, `checked`, `apply` keep the last picture and mark the tab as deleted |
| AC-13 | fail | `[media]` is complete in both languages; the permission error is English, media.rs:635 |
| SEC-1 | pass | SEC-MP-1: `read_media` opens a regular file only and checks the size before reading |
| SEC-3 | pass | SEC-MP-3: `Gate` of 2, `catch_unwind`, `give_back` at 512 MiB, late answers dropped |
| SEC-5 | pass | SEC-MP-5: `svg_child_if_asked` is the first statement of `main` |
| SEC-13 | pass | SEC-MP-13: `Backing::External`, `read_only`, and the mark checked in every writer |
| SEC-14 | pass | SEC-MP-14: every reload and recheck route branches before the document |
| SEC-15 | pass | SEC-MP-15: `sanitize` in `name`, `read_failure`, `decode_failure`, tab label, status bar, open error |
| USER-5 | pass | "own hotkey set, one key per command, no alternative keys": + - 0 1 and the arrows, one each |
| USER-13 | pass | "code makes every decision it can": retry, memory and re-render are decided in code; only the outside link asks |
| USER-21 | pass | "no names of the user's other projects, customers, hosts, accounts or company anywhere": none in the diff |
| USER-25 | fail | "plain everyday language in user texts, short": the new texts are fine; the replace reason for an SVG is false, search.rs:1704 |

CHANGES_REQUESTED MP-3
