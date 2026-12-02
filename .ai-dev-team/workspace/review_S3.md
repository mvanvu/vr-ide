# Review S3: explorer per place (code + security + design QA)

Verdict: **CHANGES_REQUESTED** (security: SECURE, no cross-place path; 3 major, 3 minor)

Scope: worktree `.claude/worktrees/s3` (team/s3 at 4b59144), uncommitted diff + 2 untracked snapshots; renders in `qa-artifacts/S3/ans/`.

## Findings

[major] crates/vr-ide/src/commands/explorer.rs:1217-1232 (`expand_row`), :919-926 (`sync_places` reread) — a `(missing)` folder of a live section is read
Scenario: a live SSH place has `/srv/old-release` in `SshWorkspace.missing`. `sync_places` adds it as a root with `missing = true`. The user presses Enter on (or clicks) that row: `Row::expandable()` is true (kind Dir, not header), so `toggle_row` → `expand_row` → `s.tree.expand` → `list` → `list_on` lists the folder on the server. If the folder exists again, `list` (:500-502) clears `r.missing` and the tree shows its contents, though the folder is not a workspace root. The same read happens on reconnect: the `.chain(s.tree.expanded…)` arm of the reread list has no `!missing` filter, so a root that was open before the drop and is now in `missing` is read. This breaks the brief rule "`(missing)` folders never read" (plan §2, AC-S5). The disconnected-only test does not cover it.
Fix: in `expand_row`, return early with no I/O when `row.missing` is set on a section row. In the reread, filter out expanded paths under a missing root, or drop those paths from `expanded` when the root is marked missing. Test: a live testkit place whose `missing` folder exists on the server; after Enter its `children` stay empty and the row stays `missing`.

[major] crates/vr-ide/src/ui/explorer.rs:185-195 — the `(disconnected)` text does not show at 120x40 or 80x24
Scenario: both snapshots show `✗ SSH: alice@build-01      x`. The text only appears when the whole title fits, which for a normal target needs about 36 columns, and the panel is 30 wide at 120x40. `✗` is also the missing-folder icon, and the only other cue is the dim colour. In text, a dropped host therefore looks the same as a missing folder, and nothing says that Enter reconnects. Plan §2 names the `(disconnected)` mark.
Fix options (the user decides):
- (a) Show `(disconnected)` dimmed on its own row under the header, where it fits from 17 columns. Costs one row.
- (b) Cut the target first and keep the text: `✗ SSH: al… (disconnected)`. Loses most of the host name at 25 columns.
- (c) Use a shorter text such as ` (offline)`. Still does not fit for long targets.
(a) is recommended.

[major] crates/vr-ide/src/ui/explorer.rs:174-177 — the disconnected header is unreadable in the light theme
Scenario: `window-light-*.ans` draws the header as rgb(229,229,229) on rgb(255,255,255), about 1.3:1. The light `dim` is `Color::Gray` (theme.rs:243), which is index 7 in vr-window/src/palette.rs:80, and a light terminal shows the same. The host name of a dropped place cannot be read. Missing roots already have this problem (theme-wide), but S3 makes the header, the section's only label, use it.
Fix: draw the header title in `theme.text` (bold) and dim only the `✗` and the mark, or use `theme.warning`. Separately, open a theme row for light `dim` to meet 3:1 (theme.rs:879 checks only the RGB themes).

[minor] crates/vr-ide/src/commands/explorer.rs:1201-1208 (`activate`) — a single click on a server file in a section raises a warning with vague wording
Scenario: clicking `server-only.txt` shows `SSH: bob@devbox: this action is not available in this SSH section yet` on every click, and does not say that opening is the action refused. Only reachable after S10a (B5).
Fix: until S10a routes opening, use a dedicated key (`explorer.other_place_open`, "files of {place} open from here once …"), or show nothing on a plain click and keep the notice for Enter.

[minor] crates/vr-ide/src/commands/explorer.rs:862-863 — `copied`/`copied_place` outlive a removed place
Scenario: copy in section P, then close P. `copied` keeps P's paths, Paste stays enabled, and every Paste warns `explorer.cross_place`, which describes the situation wrongly. No I/O happens.
Fix: in `sync_places`, clear `copied`, `cut` and `copied_place` (and `selected`/`sel_place`) when their place has no section anymore.

[minor] crates/vr-ide/src/commands/explorer.rs:1112-1120 — sections follow `places` only when the explorer calls `attach`
Scenario: a place added, dropped or closed by the lifecycle shows its old section state until the next explorer action. This is harmless now: every row action calls `attach` first, and S2's wrappers refuse non-window places.
Fix: add to the S10a/S10b notes that `add_ssh`, `disconnect_place` and the supervisor's give-up call `explorer::sync_places`.

Carried, not S3 findings (already in the leader's notes): `workspace.rs:72` `remove_folder` and `search.rs:953` `active_workspace_folder` match a section row's path against the window's roots. With S3's rows they become a SEC-S2 defect as soon as S10a makes sections reachable (a keybound `workspace.remove_folder` on a section root of the same path removes the window's root). S7/S9 must land the one-line `row.place == app.explorer.place` check before S10a merges.

## Deviations
1. B5 layering (primary tree + sections): accepted. Verified behaviour-neutral: `window_place()` is filtered out, `local_tree` equals `!is_remote()` while the primary place is LOCAL iff local, the empty hint is unchanged without sections, and `is_remote()` changed only for section trees.
2. Keyed by structure instead of `At`: accepted. Each section owns `expanded/children/pending/announced/filtered`. Window-level `selected`/`copied` carry one place (`sel_place`/`copied_place`). Every reader goes through `is_selected`/`targets`/`targets_place`: I grepped and found no other direct reader of `selected`/`copied` outside explorer.rs, apart from menu `copied.is_empty()`. `rebuild` and `reconcile` respect the tag. No shared map can mix places.
3. File commands refused on other places until S10a: acceptable. On master no section exists (B5); new/rename/move/delete/search are refused before I/O with one notice (tested); the S10a note is recorded in the plan. Condition: S10a must not merge without the routing (keep it in the S10a row's acceptance).
4. No late-listing announcement for sections: acceptable, carried to S10a.
5. `At::on` in vr-ide `list_on`: acceptable, carried to S13a.
6. COST-8 `sed -i`: self-reported; the six swaps were checked by reading (each `!app.is_remote()` → `local_tree(app)`, polarity right).
7. `fenced` markers unchanged: accepted.

## Rule check S3
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2 per-section tree/selection/copied on one place | pass | explorer.rs:1123-1135, 1451-1463 (selection filtered by place), 2169 (`copied_place`), 245-249 `is_selected`; `same_path_two_sections_separate_state` |
| Cross-place paste/cut/move refused before I/O | pass | explorer.rs:2239-2246 runs before `within`/`target_dir`; `paste_across_places_refused` (copy and cut, both directions, SSH→SSH), red under m1 |
| Other-place rows: only Copy/Cut/Paste, one notice | pass | explorer_menu.rs:144-162; `on_other_place`/`targets_elsewhere` on new/new_file/new_folder/rename/move/delete/search; test asserts one notice each |
| SEC-S8 validated target / NO_TARGET, safe_text | pass | `section_title` → `host_label` (sanitize + cut) :103-110; drawn through `display_name` sanitize; notices sanitize path/error :636-637 |
| B5 behaviour-neutral on master | pass | see deviation 1; remote_explorer 17 ok, remote_guard 11 ok (notes) |
| Header x / Enter only S2 wrappers for own place | pass | `place_action` :692-700 → `close_place_asking`/`reconnect_place` with `row.place`; test logs `(Reconnect,id)x2,(Close,id)` |
| `(missing)` folders never read | **fail** | finding 1 |
| Design: bold header, x placement, no overflow 80x24 | pass | snapshots; x at width-3 with a gap before the separator; title cut with `…` |
| Design: ✗/(disconnected) fit, readable | **fail** | findings 2, 3 |
| USER-2 | pass | .ans dark/light × tui/window × 2 sizes |
| USER-3 | pass | no mockup round |
| USER-5 no new key | pass | `handle_builtin_key` key set unchanged |
| USER-13 | pass | sections from `places.all()` by code; header actions routed by code |
| BASE-51 | pass (self-attested) | m1 and dumper on copies, `cmp` identical |
| BASE-2 | pass | deviations listed with reasons |
| BASE-16 | pass | reuses host_label, sanitize, PlaceFs, lifecycle wrappers, snapshot helper |

## Files read
- crates/vr-ide/src/commands/explorer.rs — read (full diff, plus callers attach/ensure_loaded/expand/list/paste/target_dir)
- crates/vr-ide/src/commands/explorer_menu.rs — read
- crates/vr-ide/src/ui/explorer.rs — read
- crates/vr-ide/src/explorer_tests.rs — read
- crates/vr-ide/src/remote_explorer_tests.rs — read (visibility only)
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_sections_{120x40,80x24}.snap — read
- qa-artifacts/S3/ans/*.ans — read (header lines, colours)
- Followed: places.rs (window_place, map/unmap), place.rs (become_remote/local), remote/lifecycle.rs:682-700, workspace.rs:66-90, search.rs:945-955, theme.rs light dim, vr-window/src/palette.rs

## Re-check round 1

Verdict: **APPROVED** (all 3 majors and 3 minors fixed; 2 new minors, neither blocks)

Read: this round's diff of commands/explorer.rs and ui/explorer.rs (compared with qa-artifacts/S3/r1/*.r0), the fix notes, the regenerated snapshots, and the .ans renders (window-light-80x24, tui-dark-120x40 header and state lines).

| Earlier finding | Status | Evidence |
|---|---|---|
| M1 `(missing)` read | fixed | `expand_row` returns with `explorer.missing_elsewhere` before any listing when `row.missing` (explorer.rs ~1275). Enter, Right and click all route there. `sync_places` drops `expanded/children/pending/announced` under every missing folder before the `loaded && live` read, so neither the reconnect reread nor `reload_all` lists it. Test `missing_section_folder_never_read_on_enter_click_or_reconnect` was red first. |
| M2 `(disconnected)` not shown | fixed (D131 a) | A state row under the header shows `  disconnected` at both sizes (snapshots) and the hint when it fits. It is a `header` row, so `targets`, the menu and the Left/Right keys ignore it; Enter or a click reconnects, and the x is excluded (`!row.status`). |
| M3 light contrast | fixed | Header: bold, theme.text (light 31,35,40 on white). State: theme.warning (light 175,95,0 on white, 4.70:1; dark index 3). |
| m1 click warning | fixed | A plain click on another place's file only moves the cursor; Enter gives `explorer.other_place_open`. |
| m2 stale copied/selected | fixed | `gone()` in `sync_places` clears `copied/cut/copied_place` and `selected/anchor/sel_place` of a removed place. It excludes the primary place, does no I/O and is tested. |
| m3 lifecycle sync | noted | Note in 04_dev_S3.md for S10a/S10b. The leader should copy it to the plan's "Notes carried from S3". |

New, minor:
- [minor] crates/vr-ide/src/ui/explorer.rs `status_line` — at 120x40 and 80x24 (29-column panel) the hint `— Enter reconnects` never fits, so the default layouts still do not say how to reconnect.
  - Scenario: a user sees `disconnected` and does not know that Enter or a click reconnects.
  - Fix: use a shorter hint key, e.g. vi `Enter: nối lại`, or `disconnected · Enter`. That fits in 22 to 25 columns and costs only the translation.
- [minor] crates/vr-ide/src/ui/explorer.rs:107 — when the cursor is on the state row and the explorer is unfocused, the row uses the light selection background (Indexed 153, #afd7ff) with warning text #af5f00, about 3.1:1.
  - The kind colours are checked against `selection`; `warning` is not.
  - Fix: `plain` should also be false when `ex.cursor == i` (keep the selection's text colour), or add `warning/selection` to the theme contrast test.

Rule check S3 (round 1): "(missing) folders never read" **pass**. Design "✗/(disconnected) fit, readable" **pass**: the state shows in words at both sizes, title and state are readable in dark and light, and there is no overflow at 80x24 (`SSH: alice@buil… x`, `✗ old-re… (missing)`). Every other row is unchanged from round 0 (pass). USER-5: no new key.

## Re-check quick pass 1

Verdict: **APPROVED**

Read: ui/explorer.rs `status_line` and the cursor-row colour (:106-111, :195-220), the 4 explorer keys in en.toml and vi.toml (:411-417), both regenerated snapshots, and the quick-pass notes.

| Re-check minor | Status | Evidence |
|---|---|---|
| Hint never fits at the default sizes | fixed | Code draws the first line that fits: full line, `{state} · {short}`, `{state_short} · {short}`, else the state word cut. Snapshots: 120x40 `  disconnected · Enter`, 80x24 `  offline · Enter`; no overflow, separator untouched. |
| Warning text on the selection background (~3.1:1) | fixed | `plain = ex.cursor != i`: the cursor row keeps the selection's text colour whether the explorer has focus or not. Light #1f2328 on #afd7ff is well above 4.5:1, and the pair is in the contrast test (made red by mutation, then restored identical). |

Vietnamese wording (not blocking):
- [minor] crates/vr-ide/src/i18n/vi.toml:414 — `disconnected_short = "mất nối"` reads oddly; it is not the usual term.
  - At 80x24 (19 columns), `  mất kết nối · Enter` (21) does not fit, so `  mất nối · Enter` is what Vietnamese users see.
  - Fix: `"đã ngắt"` (`  đã ngắt · Enter` = 17 columns, fits) or `"offline"`.
- Optional: `reconnect_hint = "Enter để kết nối lại"` instead of `"Enter để nối lại"`, so it uses the same word as `st_reconnecting` / `reconnected` ("kết nối lại"). Only shown on wide panels.

No new key (USER-5). Code picks the line by panel width (USER-13). The other rule rows stay as in round 1.
