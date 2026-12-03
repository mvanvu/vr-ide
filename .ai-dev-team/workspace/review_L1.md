# Review L1 — ctrl+click links (commit 59bbeae on team/ws2-l1)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback. Reviewed by reading only (USER-20: no cargo command run). Project files written: none.

## Findings

[major] crates/vr-term/src/snapshot.rs:40-58: an unbounded OSC 8 URI is compared and copied for every cell on every snapshot (DoS, CWE-400)
Scenario: vte 0.15 is built with `std`, so `osc_raw` is a `Vec` with no cap, and alacritty keeps any URI length. Untrusted output (`cat evil.txt`, an agent echoing fetched text, the far side of a manual `ssh`) sends `ESC]8;;<1 MB>ESC\` and then fills the screen. `hyperlinks()` runs `last.uri == link.uri()`, a full memcmp, for every linked cell (about 10k cells × 1 MB = 10 GB), plus one `to_string()` of 1 MB per row run. `TermTab::refresh` takes that snapshot on every frame (cursor blink included) and on every mouse event over the terminal (commands/terminal.rs:2077), so the IDE freezes for as long as that screen is shown. Before this change, the snapshot never touched hyperlinks.
Fix: in `hyperlinks()`, skip URIs longer than `MAX_URL` (move the 8192 constant into vr-term; links.rs refuses longer ones anyway). Keep the previous cell's `Hyperlink` and compare `Hyperlink == Hyperlink`: `Arc<T: Eq>` short-circuits on the same pointer, so a run costs O(1) per cell. Add a vr-term test that a URI over the cap gives no run.

[minor] crates/vr-term/src/hyperlink.rs:195-215 and 126-149: the scan is quadratic on hostile text
Scenario: on a wrapped line of about 18k chars, `https://a` followed by `)` repeated: `trim_end` recounts `(`/`)` over the whole URL for every trailing `)` (about 6·10^8 compares). `scan` also searches `found` once per character. Every ctrl+move or click over that line stalls the UI thread for a long time.
Fix: count the parentheses and brackets once, then decrement as characters are cut. Advance a cursor into the sorted `found` list instead of `iter().find` per char.

[minor] crates/vr-term/src/hyperlink.rs:72-75: a URL cut by the bottom edge or by the 64-row cap opens cut short
Scenario: while scrolled back, a wrapped URL starts on the last visible row (`wrapped[last] == true`, so the next row exists but is not in the grid). Ctrl+click opens `https://example.com/a/ve` (a 404). AC-L2 requires that wrapped URLs open whole.
Fix: when the join stops while `wraps(last)` is still true, drop a URL match that reaches the end of the joined text. Better: capture the continuation row(s) past the viewport in `capture`.

[minor] crates/vr-ide/src/links.rs:173-191: relative paths resolve against the shell's folder, not the foreground program's (USER-13)
Scenario: in a local tab the user runs `make -C sub` or a manually typed `ssh host`. `sub/...` paths, or the remote's `src/main.rs:10`, resolve against the shell's local cwd and open a different local file with the same name. Code can tell this case apart: `Terminal::shell_in_foreground` and `foreground_pgid` exist.
Fix: when the shell is not in the foreground, take `/proc/<foreground_pgid>/cwd` as the base. Return no `Local` when that cwd cannot be read or the foreground program is `ssh`/`mosh`.

[minor] crates/vr-ide/src/ui/ssh_view.rs:39 and ui/terminal_view.rs:31: the underline is missing in full screen and drawn over the exited banner (AC-L5)
Scenario: a tab in f11 full screen, or a logged-in SSH session, renders through `ssh_view::render`, which never calls `links::underline`, so ctrl+hover shows nothing there. In the panel the underline is drawn after `render_grid` has drawn the exited banner, so a hovered link on the last row underlines the banner text. The developer's notes call this "cosmetic".
Fix: one change fixes both. Call the underline inside `render_grid`, after `render_cells` and before the banner, passing `&app.links` and the pane.

[low] crates/vr-ide/src/links.rs:242-251: the OSC 8 target is never shown, and Unicode format characters pass (CWE-451)
Scenario: a hostile program prints the text `https://github.com/login` with the OSC 8 target `https://evil.example`. Ctrl+hover underlines the text, the click opens the other host, and nothing showed the real target. `web_url` refuses only `Cc` and whitespace, so bidi overrides and zero-width characters (U+202E, U+200B) reach the opener.
Fix: also refuse `Cf` characters. On ctrl+hover of an OSC 8 link whose URI differs from its text, show the URI in the status row, as VTE and kitty do.

[nit] links.rs:283: `u8::from_str_radix` accepts a sign, so `%+1` decodes to 0x01. Check that both bytes are hex digits.
[nit] The underline stays after ctrl is released until the next mouse event. The window frontend could clear `hover` on a modifier change.

Checked with no finding: argv injection (the URL starts with `http`, is one argv element with no shell, `BROWSER` is removed and it runs in its own process group with a reaper thread). `file://` host, percent escapes, `..` and symlinks (canonical file under canonical roots, regular files only). Remote and `tab.ssh` panes get no `Local`. The swallowed release cannot leave a button stuck (the program never got the press). Grid is not serialized (vr-remote streams PTY bytes; every literal uses `..Grid::default()`). Hyperlinks are captured for the visible screen only, so their size does not grow with scrollback. Disk checks happen only on ctrl+move/click. TOCTOU between the check and `open_path` gives a same-user process nothing it could not read already.

## Files read
crates/vr-ide/src/ai/login.rs, ai/mod.rs, app.rs, commands/terminal.rs, i18n/en.toml, i18n/vi.toml, lib.rs, links.rs, links_tests.rs (helpers, AC-L1 and opener tests), place_audit_tests.rs, ui/ai_view.rs, ui/terminal_view.rs; crates/vr-term/src/alt.rs, hyperlink.rs (scanner; the unit tests were skimmed), lib.rs, snapshot.rs, types.rs, tests/hyperlink.rs; docs/keymap.md: all read. Context: ui/ssh_view.rs, vr-term terminal.rs (foreground), and alacritty 0.26 / vte 0.15 sources (OSC 8 length).

## Rule check L1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the 19 files match the board row's scope |
| BASE-2 | pass | Grid gains 2 fields additively; no serde or Grid comparisons outside tests |
| BASE-6 | pass | English comments that explain why; no bug history |
| BASE-7 | pass | author mvanvu, imperative English message, no attribution |
| BASE-8 | n-o | no dependency change |
| BASE-9 | pass | scheme allowlist links.rs:242, root confinement links.rs local_file, argv-only opener; the DoS is filed as a separate finding |
| BASE-16 | pass | reuses `opener_command`/`OPENER`, `open_path`, `nav::goto` |
| BASE-20 | n-o | nothing removed |
| BASE-22 | pass | `nav.link_failed`, `links_tests.rs`, `vr-link-open` follow their neighbours |
| BASE-23 | pass | AI and terminal entry paths each have tests |
| BASE-25 | pass | fmt --check exit 0 in notes; clippy at the batch gate (USER-20) |
| BASE-32 | pass | D-WS2-4: ctrl+click only, plain click unchanged (ai_plain_click…, terminal_ctrl_click…_plain_click_selects) |
| BASE-35 | pass | USER-13 below; USER-20 kept |
| BASE-38 | pass | rustfmt run on changed files only |
| BASE-45 | pass | AC-L1..L5 and D-WS2-4 are in 01_spec-ws2.md lines 19 and 28-32 |
| BASE-46 | n-o | runtime evidence comes at the gate |
| BASE-52 | pass | the user's AI-session and terminal parts map to AC-L1 and AC-L2 |
| BASE-12, 21, 26, 27, 28, 30, 33, 36, 37, 39, 42, 44, 47, 48, 53, 55 | n-o | not exercised by this task |
| AC-L1 | pass | links.rs:83-102 swallows the press and the release; tests cover fake and real-PTY setups |
| AC-L2 | fail (minor) | wrapped URLs open whole on screen, but a URL cut by the bottom edge opens cut short (finding 3) |
| AC-L3 | pass | `resolve` → `local_file` → `open_path` + `goto`; a missing path is refused |
| AC-L4 | pass | http/https/file only; one argv element; Cc refused; remote panes get no `Local` (Cf: low finding) |
| AC-L5 | fail (minor) | no underline in full screen; underline drawn over the exited banner (finding 5) |
| D-WS2-4 | pass | ctrl+click opens; plain click unchanged |
| USER-13 | pass | code decides scheme, containment, place and swallowing (the foreground-cwd finding is minor) |

CHANGES L1 — blocker 0, major 1, minor 5 (one of them low security), nit 2

## Re-check (fix round 1)
Diff read: `git show 31a4c2b` (14 files: vr-term hyperlink.rs, snapshot.rs, lib.rs, tests/hyperlink.rs; vr-ide links.rs, links_tests.rs (new tests), ui/terminal_view.rs, ui/ssh_view.rs, ui/ai_view.rs, commands/terminal.rs, ai/mod.rs, place_audit_tests.rs, remote_terminal_tests.rs, docs/keymap.md, all read). Context: `TermTab::foreground_name`/`foreground_pgid` (commands/terminal.rs:220-238), `ui::safe_text::sanitize`. No cargo run (USER-20); project files written: none.

| Earlier finding | Status | Evidence |
|---|---|---|
| major: OSC 8 cost per snapshot | fixed | snapshot.rs `hyperlinks()`: a URI over `MAX_LINK_LEN` (8192) is skipped; the same OSC 8 sequence is detected by `ptr::eq` on the shared URI buffer (O(1) per cell); other links are compared and copied within `HYPERLINK_BUDGET` (256 KiB), then `break`. Worst case per frame is bounded. Tests: `an_over_long_uri_gives_no_run`, `distinct_long_links_stay_within_the_budget`, integration test `an_over_long_osc8_uri_reaches_the_snapshot_as_no_link` |
| minor: quadratic scan | fixed | `trim_end` counts once and decrements (only closers and punctuation are ever cut, so the open counts stay right); `scan` walks the ordered URL list with one cursor |
| minor: URL cut at the edge or cap (AC-L2) | fixed | `link_at` `runs_on`/`ran_in` refuse a match that may continue into an unjoined row. A URL that begins above the top row while scrolled back has no scheme in view, so it is not opened as a URL |
| minor: foreground cwd (USER-13) | fixed | `local_of`: when the shell is not in the foreground, the base is `/proc/<fg pgid>/cwd`; no `Local` when the pgid, comm or cwd cannot be read, or for `REMOTE_PROGRAMS`. Root containment still applies |
| minor: underline in full screen and over the banner (AC-L5) | fixed | `render_cells` underlines before the scrollback indicator; `render_grid` (panel + ssh_view f11/SSH) and ai_view draw the banner afterwards |
| low: OSC 8 target / Cf characters | fixed (deviation accepted) | `is_format` refused in `web_url` and `file_uri_path`; ` → <target>` is sanitized and drawn inside the grid. Placing it in the grid instead of the status row is consistent with SEC-S12: that row may show only text vr-ide validated, and the remote side controls the URI |
| nit: `%+1` | fixed | `percent_decode` requires two ASCII hex digits |
| nit: underline stays after ctrl release | not done, reason accepted | needs a modifier-only event in both frontends |

AC-P3: pass. `copy_selection` in commands/terminal.rs:2288 and ai/mod.rs:3036 (each called only from its pane's left-release path, :2028 / :2791) clears a selection whose anchor equals its head and copies nothing; a drag still copies. A ctrl+click on a link never starts a selection. Tests `terminal_one_cell_click_keeps_the_clipboard_and_a_drag_copies` and `ai_one_cell_click_keeps_the_clipboard_and_a_drag_copies` assert the clipboard is unchanged, there is no selection, and the drag copies `? for`.

Nothing new opened by the fix. Remaining non-blocking items:
- [nit] links.rs module doc ("shows the target in the status row") and the `Hover.target` doc ("shown in the status row") contradict the code, which draws inside the grid. The place_audit_tests.rs L1 comment still names only the shell's folder. Fix: reword the three comments.
- [low] links.rs `underline`: the target is cut at the grid width, so a long hostname whose real domain lies past the edge (`https://github.com-login-aaaa…aaaa.evil.example/`) shows only its lookalike start. Fix: when cutting, keep scheme + host whole (elide the path in the middle or at the end).

| Rule | Result | Evidence |
|---|---|---|
| AC-L2 | pass | edge and cap cases refused (`a_link_running_on_below_the_screen_opens_nothing`, `a_link_cut_by_the_joined_rows_cap_opens_nothing`) |
| AC-L4 | pass | Cc, Cf, whitespace and a signed escape refused; one argv element; remote panes and remote foreground programs get no `Local` |
| AC-L5 | pass | `ctrl_hover_underlines_in_full_screen_too`, `the_exited_banner_is_never_underlined` |
| AC-P3 | pass | as above |
| USER-13 | pass | foreground program, remote login and containment are all decided in code |
| BASE-9 | pass | the per-frame cost is bounded on hostile output |
| BASE-1, 2, 6, 7, 32, 45 | pass | changes stay within the findings and AC-P3; `render_grid`/`render_cells` signatures changed and every caller was updated (remote_terminal_tests, ssh_view); commit 31a4c2b by mvanvu, imperative, no attribution; AC-P3 is in 01_spec-ws2.md:47 |

APPROVED L1 — blocker 0, major 0, minor 0; 1 nit and 1 low left open (non-blocking)

## Re-check (quick pass 1)
Diff read: `git show 3141d75` (links.rs, links_tests.rs, place_audit_tests.rs; all read). No cargo run (USER-20); project files written: none.

| Earlier item | Status | Evidence |
|---|---|---|
| low: target cut hides the real domain (CWE-451) | fixed | links.rs `fit_target`: subtracts the ` → ` marker and the trailing space (4 cells); keeps scheme + authority whole and shortens only the path with `…`; when scheme + host does not fit, shows `…` + the host's right-most cells (where the registrable domain is, so `github.com@evil.example` and `github.com.evil.example` show `evil.example`). Byte slices split only at ASCII `://`, `/?#`, so every slice falls on a char boundary; widths are measured in cells (wide and IDN characters included); `width < 4` gives `…` and `set_stringn` cuts the rest. Test `a_hovered_target_keeps_its_scheme_and_host_whole_and_cuts_only_the_path` covers the wide, narrow and short cases |
| nit: 3 stale comments | fixed | module doc, `Hover.target` doc and the place_audit L1 comment now describe drawing over the grid's edge row and the foreground program's folder |

Nothing new opened. Cosmetic only: two edited doc lines run past 100 columns. rustfmt leaves comments alone, so the guard is not affected.

| Rule | Result | Evidence |
|---|---|---|
| AC-L4 | pass | the shown target always contains the real host or its right-most part |
| BASE-1, 6, 7 | pass | only the finding's code and the three comments changed; English comments that explain why; commit by mvanvu, imperative, no attribution |

APPROVED L1 — blocker 0, major 0, minor 0; nothing open
