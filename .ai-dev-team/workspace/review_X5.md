# Review X5 (847fbd72 on team/x5)

## Findings

[major] crates/vr-ide/src/commands/welcome_ws.rs:381-405 (handle_key, line_count) with ui/welcome.rs:858-890 — the keys walk and open lines that are not drawn
Scenario: at 40x12 (and any size where the WORKSPACES or SSH section is dropped for lack of rows) the lists are not on screen. The user presses Down, then Enter. `handle_key` counts the full list, so it selects line 0 with nothing highlighted and `activate` opens a hidden recent workspace (switches the whole workspace) or starts an SSH connection to a host the user never saw. The dev notes admit this ("keys still walk the full list"). D-UX4-15 asks for a list reachable by keyboard; an unseen list is not reachable, and Enter acts without feedback.
Fix: make the key list the drawn lines only. Either have `render` store how many workspace and host lines it drew (an App field, like the hit list) and let `line_count`/`selection` use it, or return false from `handle_key` while the lists are dropped. The selection must never point at a line that is not on screen. Add a 40x12 test: Down + Enter with hosts saved does nothing.

[minor] crates/vr-ide/src/commands/welcome_ws.rs:372-375 (+ app.rs:1550) — doc says "nothing else bound to the key" but the keymap is not consulted
Scenario: the user binds `enter`, `up` or `down` for the editor context. With the welcome shown (editor focus) `handle_key` runs before the keymap lookup and takes the key whenever any list line exists.
Fix: do the `chord_from_key` / `keymap.command_for_in` check as the explorer branch does, or drop the claim from the comment.

## Design QA (snapshots only, no UI spec)
- hosts_120x40, 80x24 and vi_80x24: order START, SSH, tip, SYSTEM is calm. `●` is the only accent. The tip is one dim line. Connect SSH… sits beside + Add workspace. The vi text is complete and the width is fine.
- 40x12 and vi_40x12: the hosts section and the tip drop and START stays. This matches D-UX4-21. In vi the two buttons wrap onto two rows, which is fine.
- Name and detail are not column-aligned ("build  ci@…" / "edge  edge…"). It matches the existing workspace rows, so it is not filed.

## Checks
- Tip keys: `tip()` calls `app.display_key(cmd)` for 6 commands, and a command with no key is skipped. Nothing is hard-coded. A test covers it. Seed is a fixed 0 in tests.
- Keyboard routing: `handle_key` needs editor focus, `visible(app)` (no docs, no terminal editor), no modifier, and runs after the modal, palette, terminal and find routes. So it does not take up/down/enter from an editor, terminal, palette or dialog while the welcome is hidden. Enter with no selection returns false.
- i18n: every new key is in en and vi (connect_ssh, section_ssh, tip, 6 tip_*).
- Snapshots: 5 new and 22 changed. The diff of the changed ones shows only the tip line added and the blank rows after it shifted; no other text changed. `SYSTEM`, `CPU` and the dialog-border rows move by the 2 added rows. The text under the dialog in remote_file_link_prompt_vi_80x24 ("Mẹo" left of the dialog box) is the welcome beneath an overlay. Intended.
- Host names in tests and snapshots are `*.example.test`, `build`, `edge`, `ci`; generic.
- Docs: plain language, one line per feature, no IDs.
- Not run: tests (qc's job).

## Files read
crates/vr-ide/src/ui/welcome.rs (diff), crates/vr-ide/src/commands/welcome_ws.rs (diff), crates/vr-ide/src/app.rs (diff + route_key 1440-1560, display_key), crates/vr-ide/src/i18n/{en,vi}.toml (diff), docs/usage.md (diff), the 5 new and several changed .snap files, ui/tests/welcome_tests.rs (host-name grep only), 04_dev_X5.md

## Rule check X5
| Rule | Verdict | Evidence |
|---|---|---|
| REAL | pass | Hosts come from the saved connections and the tip key from the keymap; no placeholder data |
| EASE | fail | the finding above: Enter acts on a line the user cannot see at small sizes; the rest passes (a gone host does nothing, a refused store warns) |
| GOLDEN | pass | 27 snapshots: the diff shows only the tip line and the row shift; the new ones show hosts, the tip, and the 40x12 drop |
| USER-5 | pass | no key added to the keymap; up/down/enter are built-in list keys; the tip reads the keymap |
| USER-13 | pass | tip pick, click target and Enter target are decided by code |
| USER-21 | pass | hosts are `*.example.test`; names are generic |
| USER-25 | pass | docs/usage.md new sections are plain, one line per feature, no IDs |
| design_taste | pass | single accent `●`, one dim tip line, no new chrome |

CHANGES_REQUESTED X5

## Re-check (fix round 1)

- Major (keys reaching undrawn lines): closed for the 40x12 case. `reachable_lines` (welcome_ws.rs:366-382) returns 0 when no list was drawn, and `handle_key` uses it. Test `keys_never_reach_lines_a_short_pane_did_not_draw` covers it.
- Minor (user-bound keys / doc claim): closed. `handle_key` (welcome_ws.rs:407-414) returns false when `command_for_in` binds the chord. The doc comment matches.
- Tip before START: the `tip_fits` change (welcome.rs:908-914) is fine.

New finding:
[major] crates/vr-ide/src/commands/welcome_ws.rs:366-380 (reachable_lines) — "drawn" is inferred from clickable hits, but the open workspace and a connected host are drawn without a hit (welcome.rs workspace_rows `!e.current`, ssh_rows `e.click.is_some()`).
Scenario: a folder is open, no file tab, and the recent list holds only that open workspace (the usual case) plus saved hosts. The workspace line is drawn but has no `Workspace` hit, so `ws_drawn` is false and `reachable_lines` returns 0. Up/Down/Enter then do nothing, and the drawn hosts cannot be reached by keyboard (D-UX4-15). The same happens if every drawn host is connected: the section is drawn but counted as not drawn.
Fix: have `render` record what it drew (the drawn workspace and host line counts, set beside `welcome_hits`) and use those in `reachable_lines`, rather than inferring from hits. Add a test with one current workspace plus one host: Down + Enter connects the host.

## Rule check
| Rule | Verdict | Evidence |
|---|---|---|
| REAL | pass | no change to the data shown |
| EASE | fail | hosts drawn under the only (open) workspace cannot be reached by keyboard (new finding) |
| GOLDEN | pass | no snapshot changed in the round; tip rule covered by a sweep test |
| USER-5 | pass | user bindings win, no key added |
| USER-13 | pass | reachability decided in code |
| USER-21 | pass | no new names |
| USER-25 | pass | no doc change |
| design_taste | pass | no visual change |

CHANGES_REQUESTED X5

## Re-check (fix round 2)

- New major (reachable_lines inferred "drawn" from click hits): closed. `render` now sets `welcome_drawn` (ui/welcome.rs:870-897) when a section prints its label and lines, and resets it at the start (welcome.rs:822). `reachable_lines` (welcome_ws.rs:366-376) reads it, so an open workspace or a connected host that has no hit still counts.
- Partial drawing: a section cut to fewer lines than its list is drawn with a scroll window that follows the selection (`window_start`), so the selected line is always on screen and the "+N more" lines are reached by scrolling. A section dropped whole sets no flag, so its lines (and the hosts behind a dropped workspace list) are not reachable. An early return in render (zero width/height) leaves the reset `(false, false)`. No undrawn line is reachable. No new finding.

## Rule check
| Rule | Verdict | Evidence |
|---|---|---|
| REAL | pass | no change to the data shown |
| EASE | pass | keys reach every drawn line and none that is not drawn; user-bound keys win |
| GOLDEN | pass | no snapshot changed in the round |
| USER-5 | pass | no key added |
| USER-13 | pass | reachability decided by code from the draw |
| USER-21 | pass | no new names |
| USER-25 | pass | no doc change |
| design_taste | pass | no visual change |

APPROVED X5
