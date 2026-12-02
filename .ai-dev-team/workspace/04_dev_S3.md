# S3 Explorer per place (sections, At rows, cross-place paste refused)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s3 (team/s3 at 4b59144). Target dir: target-s3.

## Progress
- read plan §1/§2/§3/§5/§6 row S3, spec AC-S1/S3/S5/S6, USER-2/3/5/13.
- read S2 notes, places.rs, explorer.rs, explorer_menu.rs, ui/explorer.rs, place_audit_tests MARKED, PlaceFs/At API.
- design: the window's own folders stay the primary tree (`Explorer` fields as today, `place` = `window_place()`); every other SSH place of `places.all()` is a `Section` with its own `Explorer` tree (own expanded/children/pending/announced/filtered maps) listing through that place's `PlaceFs`; rows carry `place` (+ `header`, `offline`); selection and copied paths are tagged with their place (`sel_place`, `copied_place`).
- code: explorer.rs (Row place/header/offline, Section, sync_places, attach, list_on, expand/collapse_row, place_action, refuse_other_place, paste cross-place refusal, guards), explorer_menu.rs (header no menu, other-place rows only copy/cut/paste), ui/explorer.rs (header + x + disconnected mark); tests appended to explorer_tests.rs; remote_explorer_tests `snapshot` made pub(crate) for reuse.
- first compile started in background (qa-artifacts/S3/build1.log).

## Left (for a fresh developer)
1. fix compile errors from build1.log (tests added after the build started; `children` made pub(crate)).
2. run `explorer_tests` (new: same_path_two_sections_separate_state, paste_across_places_refused, section_header_validated_target_only, section_header_x_closes_and_enter_reconnects_its_place, live_section_clicks_on_its_title_do_not_reconnect_and_its_rows_get_no_file_commands, ssh_section_snapshots — create snaps once with INSTA_UPDATE=always at the end, COST-15), then related: explorer_menu_tests, remote_explorer_tests, place, place_audit, workspace_ui_tests, `--test remote_guard`.
3. red proof: copy explorer.rs to qa-artifacts/S3/, remove the cross-place check in `paste` → paste_across_places_refused red; cp back, cmp.
4. .ans/.txt dumps (dark/light, tui/window palette via window_frontend::palette_for, 120x40/80x24) with a throwaway test, file restored + cmp.
5. rustfmt only changed files; guard exactly; notes tables; rm -rf target-s3.
- Known deviation to record: 6 lines changed with one `sed -i` (is_remote → local_tree) instead of Edit (COST-8 slip).
- i18n keys to list: explorer.cross_place, explorer.other_place ({place}).
- build1: 1 test compile error (private `anchor`) fixed; t1: 63 passed, 2 failed (header test expected words that do not fit at 24 cols → asserts the ✗ icon; snapshot new + welcome showed a tmp path → a local file is opened first). rustfmt on the 5 changed files.
- run2.sh started (m1 red proof, snapshots once, related, remote_guard) → qa-artifacts/S3/run2.log
- run2 done: m1 red (paste_across_places_refused FAILED at explorer_tests.rs:2063), restored-identical; explorer_tests 65 ok (snaps written once); explorer_menu 28, remote_explorer 17, place 153, workspace_ui 35, ui::tests 199 ok; remote_guard 11 ok; i18n every_key FAILED (new keys, leader merge route).
- dumps: qa-artifacts/S3/ans/{tui,window}-{dark,light}-{120x40,80x24}.ans + {120x40,80x24}.txt (throwaway test zz_s3_dump_ans, explorer_tests.rs restored-identical).
- guard running → qa-artifacts/S3/guard.log. Left: notes tables, capabilities row, rm -rf target-s3.
- guard1: fmt exit 0; clippy 3 `cloned_ref_to_slice_refs` in explorer_tests.rs (2063/2079/2267) → std::slice::from_ref; guard2 running (qa-artifacts/S3/guard2.log). i18n check lists only explorer.cross_place / explorer.other_place as missing.

## Files changed (worktree team/s3, nothing staged)
- crates/vr-ide/src/commands/explorer.rs: `Row.{place, header, offline}` + `Row::at()`; `Section` (place, title, live, own `Explorer` tree) and private `SectionFs` (the place's `PlaceFs`, connection); `Explorer.{place, section, sections, sel_place, copied_place}`; `children` pub(crate); `list` lists a section only through its `PlaceFs` with `At`s (`list_on`), NotConnected while disconnected; `is_expanded/is_selected/cursor_place/section`; `rebuild` = own rows + per section header + rows (disconnected: root names only), cursor kept by (place, header, path), selection limited to `sel_place`; `reload_all` takes the toggles to sections; `sync_places(app)` (pub: one section per SSH place ≠ window's, from `places.all()`; offline drops listings; missing folders `(missing)`, never read; reads only once loaded); `attach` sets `place = window_place()` and syncs; `section_title` (validated target via host_label/sanitize, NO_TARGET when empty); `expand_row/collapse_row/toggle_row`; `PlaceAction` + `place_action` → `remote::lifecycle::close_place_asking` / `reconnect_place`; `refuse_other_place` / `on_other_place` / `targets_elsewhere` / `targets_place`; paste refuses another place's copied paths before any I/O (`explorer.cross_place`); new/new_file/new_folder/rename/delete/move/search_folder refused on another place's rows (`explorer.other_place`); `local_tree(app)` replaces `app.is_remote()` at the six local stat/resolve sites (:1684/1906/2092/2864/2900/2994 old numbering) — markers unchanged.
- crates/vr-ide/src/commands/explorer_menu.rs: no menu on a header; another place's rows: only Copy/Cut (+Paste) enabled, no Remove Folder.
- crates/vr-ide/src/ui/explorer.rs: header row `SSH: <target>` bold, `x` at `close_x(area)` (pub(crate), shared with the hit test), disconnected: `✗ ` icon always + ` (disconnected)` when it fits, dimmed; selection/expanded through `is_selected/is_expanded`; empty-folder hint only with no sections.
- crates/vr-ide/src/explorer_tests.rs: S3 tests appended (below).
- crates/vr-ide/src/remote_explorer_tests.rs: `snapshot` → pub(crate) (reused).
- new snapshots: crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_sections_{120x40,80x24}.snap.

## Tests added (explorer_tests.rs)
- `same_path_two_sections_separate_state` (AC-S1, SEC-S2): same path `W` on LOCAL (decoy files) and SSH (testkit server, other files): section shows the server's names; expand/collapse, selection, copied place separate; removed place drops its section; both trees byte-identical after.
- `paste_across_places_refused` (M3): copy/cut LOCAL→SSH, SSH→LOCAL, SSH→another SSH: exactly one `explorer.cross_place` notice, no place job, copied paths kept, both trees unchanged. Red under m1.
- `section_header_validated_target_only` (SEC-S8): host word with ESC/RLO never drawn; empty target → `SSH: (ssh)`; `section_title` sanitizes.
- `section_header_x_closes_and_enter_reconnects_its_place` (AC-S3, AC-S5): disconnected section shows folders by name and `(missing)`, reads nothing; Enter/title click → Reconnect, x → Close, routed to the S2 wrappers (notice `rleave.not_remote` for a non-window place until S10b); header gets no file command.
- `live_section_clicks_on_its_title_do_not_reconnect_and_its_rows_get_no_file_commands`.
- `ssh_section_snapshots` (AC-S6): 120x40, 80x24.

## i18n keys (leader merges into en.toml / vi.toml)
- `explorer.cross_place` en: "Not pasted: copying or moving between this computer and an SSH host, or between two hosts, is not supported; paste into a folder of the same place" · vi: "Chưa dán: không hỗ trợ sao chép hay di chuyển giữa máy này và một máy SSH, hoặc giữa hai máy; hãy dán vào một thư mục cùng nơi"
- `explorer.other_place` en: "{place}: this action is not available in this SSH section yet" · vi: "{place}: thao tác này chưa dùng được trong mục SSH này"
- Until merged, `i18n_tests::every_key_a_call_site_names_has_an_english_entry` fails on exactly these two keys (expected by the merge route); tests compare against `app.t(..)`, so they pass before and after the merge.

## Render paths
- insta: snapshots above (text). Colour dumps (USER-2, view with `cat`): $TEAM_WS/qa-artifacts/S3/ans/{tui,window}-{dark,light}-{120x40,80x24}.ans (tui: Reset = terminal default; window: Reset/indexed through `window_frontend::palette_for`), plain text 120x40.txt / 80x24.txt.
- Real --tui binary: not rendered — on master no SSH section can exist until S10a (B5), the real build shows only the old remote window, so the dumps come from the real `ui::render_with` on a TestBackend.

## Deviations from the plan (with reason)
1. B5 layering: the window's own folders stay the primary tree (`Explorer` fields as today, `ExplorerFs` kept for it: `remote_lifecycle_tests` (not my file) asserts `explorer.fs.0/.1`); every other SSH place is a `Section` with its own tree and `PlaceFs`. S10a: primary becomes LOCAL only (`places.local`), `ExplorerFs` goes.
2. "Keyed by At": done structurally — each place's tree has its own maps; `selected`/`copied` carry one place (`sel_place`/`copied_place`); rows carry `place` and `Row::at()`. Keeping `PathBuf` keys avoids rewriting ~250 test references.
3. File commands (open, new, rename, move, delete, search in folder) on another place's rows are refused with `explorer.other_place`: their dialogs (`DialogAction` in dialog.rs) and `open_path` (file.rs, S4) carry no place yet. **S10a must route them** (DialogAction + open by `At`) or every SSH section is read-only apart from browsing/copy.
4. No late-listing announcement for sections (one watcher receiver, the window's): a section listing slower than LIST_WAIT shows "reading…" until re-opened. S10a's per-place receiver should feed `Section.tree` (the tree's `pending`/`announced` are ready for it).
5. `list_on` uses `At::on(place)` in vr-ide (the plan's S13a PATTERNS want `.on(` only in vr-fs): one call, on the section's own place; S13a should mark or move it.
6. COST-8 slip: the six `app.is_remote()` → `local_tree(app)` swaps were made with one `sed -i` instead of the Edit tool.
7. `fenced` markers in explorer.rs (2, `Tree::new`) left as they are: `Tree::new` reads nothing, listings go through `ExplorerFs`/`PlaceFs`; MARKED rows unchanged (place_audit 153 place* tests green).

## Out-of-scope issues noticed
- `commands/workspace.rs:72` (`remove_folder`, S9) and `commands/search.rs:953` (`active_workspace_folder`, S7) find a root by the cursor row's path only: with a section row on a path equal to a window root they would act on the window's root. They should check `row.place == app.explorer.place` (SEC-S2).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| per-place listing | vr-fs `PlaceFs::children`, S1 | reused |
| section tree logic | `Explorer` itself | nested `Explorer` per section (expand/collapse/reload/rows reused, no copy) |
| target display | `host_label`, `safe_text::sanitize`, `places::NO_TARGET` | reused |
| close/reconnect | S2 `remote::lifecycle::close_place_asking` / `reconnect_place` | reused |
| test server / tree snapshot | `vr_remote::testkit::remote_at`, `remote_explorer_tests::snapshot` | reused (made pub(crate)) |
| window palette for dumps | `window_frontend::palette_for` | reused |

## Commands run (worktree, CARGO_TARGET_DIR=target-s3, heavy through run-heavy.sh; logs in qa-artifacts/S3/)
- red proof m1 (BASE-51): copy `qa-artifacts/S3/explorer.rs.m1.pre`, cross-place check disabled → `test explorer_tests::paste_across_places_refused ... FAILED` (panicked at explorer_tests.rs:2063); cp back, `cmp` → restored-identical.
- `cargo test -p vr-ide --lib -- explorer_tests::` (final code) → `test result: ok. 65 passed; 0 failed`
- `explorer_menu_tests::` → `ok. 28 passed`; `remote_explorer_tests::` → `ok. 17 passed`; `place` (place_tests, place_audit_tests, places) → `ok. 153 passed`; `workspace_ui_tests::` → `ok. 35 passed`; `ui::tests::` → `ok. 199 passed; 2 ignored`
- `cargo test -p vr-ide --test remote_guard` → `ok. 11 passed; 0 failed; finished in 164.06s` (file unchanged, B5)
- `i18n_tests::` → `17 passed; 1 failed` — `every_key_a_call_site_names_has_an_english_entry`, missing only `explorer.cross_place`, `explorer.other_place` (merge route)
- guard, exactly as written:
  - `cargo fmt --all --check` → `fmt-exit=0` (no output)
  - `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 55.85s`, `clippy-exit=0`
- dumper: throwaway `zz_s3_dump_ans` → `ok. 1 passed`; explorer_tests.rs restored from `explorer_tests.rs.dump.pre`, `cmp` → restored-identical.
- target-s3 removed (`rm -rf target-s3`); nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the row's files + snapshots; `git status` lists 5 .rs + 2 .snap |
| BASE-2 | pass | plan §1/§2/§3 explorer rows; deviations 1–7 with reasons |
| BASE-3 | pass | tests with the code; m1 red proof |
| BASE-4 | pass | real trimmed output above |
| BASE-5 | pass | builds/tests via run-heavy.sh (run2.sh, guard) |
| BASE-9 | pass | SEC-S2/S8 rows below |
| BASE-10 | pass | related set from the brief (explorer, explorer_menu, remote_explorer, place, place_audit, remote_guard) + workspace_ui, ui::tests (explorer snapshots) |
| BASE-11 | pass | no checkout/stash/reset |
| BASE-14 | pass | long runs in background, turn ended, no polling |
| BASE-15 | pass | nothing killed; nothing left running |
| BASE-16 | pass | Reuse table; capabilities.md S3 row |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents |
| BASE-19 | pass | notes from the start, progress lines |
| BASE-22 | pass | plan-named tests; helpers in explorer_tests style |
| BASE-23 | pass | header: Enter, title click, x click; paste: copy and cut, both directions, SSH→SSH |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard exactly as written, both exit 0 |
| BASE-35 | pass | English code/comments, no attribution |
| BASE-38 | pass | rustfmt only on the 5 changed files |
| BASE-46 | pass | final runs on final code (clippy fix only touched test asserts; explorer_tests rerun 65 ok) |
| BASE-51 | pass | m1 and dumper from copies, cp back, cmp identical |
| BASE-54 | pass | only target-s3, removed |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-5 | pass | target-s3 removed |
| COST-8 | fail→noted | one `sed -i` on explorer.rs (6 `is_remote` swaps) instead of Edit; all other edits with Edit; m1 mutation via sed in run2.sh on a copied file (restored) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related includes files mentioning explorer (workspace_ui_tests, ui::tests) |
| COST-13 | pass | scripts/copies in qa-artifacts/S3 |
| COST-15 | pass | snapshots written once (INSTA_UPDATE=always in run2 after code final), dumps once |
| COST-16 | pass | outputs grepped; notes kept current |
| COST-22 | pass | target-s3 removed |
| USER-2 | pass | 120x40 + 80x24 insta; .ans dark/light × tui/window + .txt in qa-artifacts/S3/ans |
| USER-3 | pass | no mockup round; built directly |
| USER-5 | pass | no new key: click, Enter, x only (handle_key unchanged keys) |
| USER-13 | pass | sections decided by code from `places.all()` (`sync_places`); header actions routed by code to lifecycle |
| AC-S1 | pass | `same_path_two_sections_separate_state` (local roots + `SSH: target` section with server files) |
| AC-S3 | pass (S3 part) | x → `close_place_asking(id)` (`section_header_x_closes_...`); removed place drops its section (`same_path_...`); tab/process teardown is S10b |
| AC-S5 | pass (S3 part) | disconnected section: names only, `(missing)`, nothing read; Enter/click → `reconnect_place(id)`; restore itself is S11 |
| AC-S6 | pass | `ssh_section_snapshots` 120x40/80x24; dumps light/dark, window/tui |
| SEC-S2 | pass | `same_path_two_sections_separate_state`, `paste_across_places_refused` (red under m1); section lists only via its `PlaceFs`/`At` |
| SEC-S8 | pass | `section_header_validated_target_only` (host word with ESC/RLO never drawn, NO_TARGET fallback, sanitize) |
| B5 | pass | old remote window = primary tree, renders as before (remote_explorer 17 ok incl. snapshots, remote_guard 11 ok, place 153 ok) |

COST-8: one slip (above) — reported, not hidden.
n-a: BASE-6, BASE-8 (no deps) · BASE-7 (no commit) · BASE-12, 13, 29, 31, 33, 36, 40, 41, 43, 49, 50 (no other repo/shared env/browser/container/deploy/outward write/credentials/probe) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-26 (no rewrite) · BASE-27, 30 (no shared data) · BASE-28 (no third-party code) · BASE-32 (no product decision left open) · BASE-34 (nothing blocked) · BASE-37 (not a runtime defect) · BASE-39 (no schema) · BASE-42 (no new runner) · BASE-44 (testkit server covers the cases) · BASE-45 · BASE-47 · BASE-48 · COST-2, 6, 7, 11, 12, 14, 17–21 (no audit/pages/e2e/requests/CI/images/full run)

## i18n merge
- Added `cross_place` and `other_place` to the `[explorer]` table (after `cross_root`) of crates/vr-ide/src/i18n/en.toml and vi.toml; the call sites `explorer.cross_place` / `explorer.other_place` resolve there. (A first placement under `[cmd]` failed the test and was moved.)
- `cargo test -p vr-ide --lib i18n_tests`: test result: ok. 18 passed; 0 failed
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: Finished, no warnings
- target-s3 removed; nothing left running.

## Rule compliance
| Rule | Result |
|---|---|
| BASE-7 | pass |
| BASE-24 | pass |
| BASE-25 | pass |
| BASE-38 | pass |
| COST-8 | pass |

## Fix round 1 (review_S3.md CHANGES_REQUESTED; D131 option (a))
### Progress
- read review_S3.md, D131, notes; round-0 copies in qa-artifacts/S3/r1/{commands_explorer,ui_explorer}.rs.r0.
- red tests appended to explorer_tests.rs: missing_section_folder_never_read_on_enter_click_or_reconnect (M1), disconnected_section_state_line_shows_at_both_sizes_and_reads_in_light (M2+M3), section_file_click_is_quiet_and_enter_names_opening (m1), removed_place_drops_its_copied_and_selected_paths (m2); i18n keys added (explorer.other_place_open, missing_elsewhere, disconnected, reconnect_hint).
- code: Row.status + Section::status_row (state line), sync_places drops expanded/children under missing + clears copied/selected of a gone place, expand_row refuses missing (explorer.missing_elsewhere), Enter on section file → explorer.other_place_open, click quiet, status row no x; ui header plain bold + status_line (warning colour).
- explorer_tests 68/69 green (snapshot pending regen); dumper zz_s3_dump_ans appended to explorer_tests.rs (copy r1/explorer_tests.rs.dump.pre); run.sh started → r1/run.log
- run.sh done (r1/run.log): snapshots + dumps once, dumper restored-identical, related + remote_guard + guard green. target-s3 kept (D125).

### Per finding
- M1 [AC-S5] `fixed`: commands/explorer.rs `expand_row` returns before any listing on a section row with `missing` (one notice `explorer.missing_elsewhere`); `sync_places` drops `expanded/children/pending/announced` under every folder of the place's `missing` list right after marking, so neither the reconnect re-read (`first` chain) nor `reload_all` lists it. Test `missing_section_folder_never_read_on_enter_click_or_reconnect`: testkit server holds `old/back.txt`; Enter, Right, click and a reconnect with `old` in the tree's expanded set → no `children[old]`, row stays `(missing)`, no `back.txt` row. Red before (Enter tried to list: `cannot open folder …/old: …`).
- M2 [design, D131 (a)] `fixed`: a disconnected section gets a state row under its header (`Row.status`, a header-kind row: Enter or a click anywhere on it reconnects, no x). Drawn `  disconnected — Enter reconnects` when the panel has room, else `  disconnected` (cut only below the word's width). At 120x40 (panel 29 inner) and 80x24 the hint does not fit (needs 33 cols), so `disconnected` shows alone; the hint shows on wider panels. Header keeps `SSH: <target>` (cut with `…`), no `✗` any more (the missing-folder icon). Test `disconnected_section_state_line_shows_at_both_sizes_and_reads_in_light` (both sizes × dark/light); snapshots regenerated.
- M3 [design] `fixed`: header title in the row style (theme.text) + BOLD in both themes, never dim; the state line uses `theme.warning` (light: Indexed(130) = #af5f00 on #ffffff = 4.70:1; dark: Yellow) except on the focused cursor row, which keeps list_selected colours. Global `dim` untouched. Asserted in the same test (title fg == theme.text fg + BOLD; state fg == warning; light contrast ≥ 4.5 via `window_frontend::palette_for("light")` + `theme::contrast`). Dump: window-light-120x40.ans header `38;2;31;35;40` bold, state `38;2;175;95;0` on white.
- m1 `fixed`: a plain click on another place's file only moves the cursor (no notice, every time); Enter says `explorer.other_place_open` ("{place}: files of this SSH section do not open from here yet"). Test `section_file_click_is_quiet_and_enter_names_opening`.
- m2 `fixed`: `sync_places` clears `copied/cut/copied_place` and `selected/anchor/sel_place` when their place has no section any more (not the window's own; no I/O). Test `removed_place_drops_its_copied_and_selected_paths` (copied LOCAL survives another place going; cut+selection on the SSH place cleared).
- m3 note for S10a/S10b: the lifecycle (`add_ssh`, `disconnect_place`, close, the supervisor's give-up) must call `commands::explorer::sync_places(app)` so sections follow `places` without waiting for the next explorer action.

### New states (round 1)
- State row (`Row.status`): exists only while the section is offline; on reconnect `rebuild` drops it and the cursor falls back by index (keep-by-(place,header,path) misses, as for any vanished row). Esc / quit: not involved (no dialog, no job). Enter/click → `reconnect_place` (S2 wrapper; second request is the wrapper's call). No I/O, no thread, no cache.
- Missing-folder pruning: pure in-memory removal on each `sync_places`; a folder later dropped from `missing` (S11) reads afresh as an added root. No new thread or job.

### i18n keys added ([explorer] in en.toml / vi.toml)
- `other_place_open` en "{place}: files of this SSH section do not open from here yet" · vi "{place}: chưa mở được tệp của mục SSH này từ đây"
- `missing_elsewhere` en "{place}: the folder {path} is missing on the host and is not read" · vi "{place}: thư mục {path} không còn trên máy chủ nên không được đọc"
- `disconnected` en "disconnected" · vi "mất kết nối"
- `reconnect_hint` en "Enter reconnects" · vi "Enter để nối lại"

### Files changed (round 1)
- crates/vr-ide/src/commands/explorer.rs (Row.status, Section::status_row, rebuild, sync_places pruning + gone-place clearing, expand_row, activate, handle_mouse)
- crates/vr-ide/src/ui/explorer.rs (header plain bold, status_line, STATUS_INDENT; DISCONNECTED_MARK/OFFLINE_ICON removed)
- crates/vr-ide/src/explorer_tests.rs (4 tests + helpers click_row_at/notice_texts; 2 S3 tests updated for the state row)
- crates/vr-ide/src/i18n/{en,vi}.toml (4 keys)
- crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_sections_{120x40,80x24}.snap (regenerated once)

### Commands run (worktree, CARGO_TARGET_DIR=target-s3, through run-heavy.sh; logs qa-artifacts/S3/r1/)
- red (r1/red.log): `explorer_tests::{missing_section…, disconnected_section_state…, section_file_click…, removed_place_drops…}` → `0 passed; 4 failed` (M1: `left: ["cannot open folder /tmp/.tmpLG7Ofs/old: …"]`; M2: `dark 120x40: "✗ SSH: alice@build-01      x "`; m1: notice on click; m2: copied kept).
- r1/run.log:
  - explorer_tests with INSTA_UPDATE=always + dumper: `zz_s3_dump_ans ... ok`, `ok. 70 passed`; dumper removed: cp r1/explorer_tests.rs.dump.pre back, `cmp` → `restored-identical`
  - explorer_tests (final) `ok. 69 passed; 0 failed`; explorer_menu_tests `ok. 28 passed`; remote_explorer_tests `ok. 17 passed`; i18n_tests `ok. 18 passed`; place `ok. 154 passed`; workspace_ui_tests `ok. 35 passed`; ui::tests `ok. 199 passed; 2 ignored`
  - `cargo test -p vr-ide --test remote_guard` → `ok. 11 passed; 0 failed; finished in 149.25s`
  - `cargo fmt --all --check` → `fmt-exit=0`; `cargo clippy --workspace --all-targets -- -D warnings` → `Finished … in 1m 03s`, `clippy-exit=0`
- rustfmt only on the 3 changed .rs files (before the dumper copy).
- renders: qa-artifacts/S3/ans/{tui,window}-{dark,light}-{120x40,80x24}.ans + 120x40.txt / 80x24.txt (regenerated 00:15).

### Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-S5 | pass | `missing_section_folder_never_read_on_enter_click_or_reconnect` (Enter, Right, click, reconnect) |
| SEC-S2 | pass | `removed_place_drops_its_copied_and_selected_paths`; `paste_across_places_refused`, `same_path_two_sections_separate_state` still green |
| SEC-S8 | pass | `section_header_validated_target_only` (updated: title + state line, no ESC/RLO drawn) |
| AC-S6 / USER-2 | pass | snapshots 120x40/80x24 regenerated once; .ans tui/window × dark/light × both sizes + .txt |
| Design (D131 (a), contrast) | pass | `disconnected_section_state_line_shows_at_both_sizes_and_reads_in_light`; light state 4.70:1, header theme.text bold |
| USER-3 | pass | no mockup round |
| USER-5 | pass | no new key; Enter/click/x only |
| USER-13 | pass | missing / gone-place decisions made by code in `sync_places`/`expand_row` |
| BASE-1 | pass | only the review's findings; files above |
| BASE-3 | pass | 4 red tests first (r1/red.log) |
| BASE-4 | pass | real output above |
| BASE-10 | pass | related set from the brief + workspace_ui, ui::tests; remote_guard |
| BASE-14 | pass | long runs in background, turn ended, no polling |
| BASE-15 | pass | nothing killed |
| BASE-16 | pass | reused `theme.warning`, `theme::contrast`, `palette_for`, `section_title`, `fit`, `sanitize` |
| BASE-19 | pass | progress lines above |
| BASE-23 | pass | missing: Enter, Right, click, reconnect; state row: Enter (header test), click incl. at the x column |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard exactly as written, both exit 0 |
| BASE-35 | pass | English code/comments |
| BASE-38 | pass | rustfmt on the 3 changed .rs files only |
| BASE-46 | pass | final runs on final code |
| BASE-51 | pass | dumper from copy r1/explorer_tests.rs.dump.pre, cp back, cmp identical |
| COST-1 | pass | run-heavy.sh |
| COST-8 | pass | all source edits with Edit (no sed -i) |
| COST-9 | pass | nothing left running |
| COST-15 | pass | snapshots and dumps written once at the end |
| COST-22 / D125 | pass | target-s3 kept as asked |
n-a: BASE-6/8 (no deps), BASE-7 (no commit), BASE-20 (only S3's own consts removed, no other reference: grep clean), BASE-21 (no secrets), COST-2/6/7/11/12/14/17–21 (no audit/pages/e2e/CI/images/full run).

## Quick pass 1 (review re-check minors: short hint, cursor-row contrast)
### Progress
- test disconnected_section_state_line_shows_at_both_sizes_and_reads_in_light extended (short hint at both sizes; light cursor-on-state-line unfocused pair); key explorer.reconnect_short added; red run → q1/red.log
- fix: status_line tiers full / '{state} · {short}' / state; cursor row (focused or not) keeps selection colours; red2 (mutation from q1/ui_explorer.rs.pre, restored-identical): 'light 120x40 cursor=true left: Indexed(130) right: Reset'
- run1 (q1/run.log): 80x24 panel is 19 cols, '  disconnected · Enter' (22) did not fit → added tier '{disconnected_short} · {reconnect_short}' (key explorer.disconnected_short en 'offline', vi 'mất nối'); test expects per size.
- run2 (q1/run2.log): all green; snapshots + dumps regenerated once; dumper restored-identical. target-s3 kept (no new target dir).

### Per finding
- n1 (hint never fits at 120x40 / 80x24) `fixed`: `status_line` takes the first that fits of `  {disconnected} — {reconnect_hint}`, `  {disconnected} · {reconnect_short}`, `  {disconnected_short} · {reconnect_short}`, else the state word cut. 120x40 (29 cols): `  disconnected · Enter`; 80x24 (19 cols): `  offline · Enter`; wider panels: `  disconnected — Enter reconnects`. vi: `mất kết nối · Enter` / `mất nối · Enter`.
- n2 (cursor on the state line, explorer unfocused, light: warning on selection ~3.1:1) `fixed`: the cursor row (focused or not) keeps the selection's text colours (`plain = ex.cursor != i`); light pair now theme.text fg (#1f2328) on Indexed(153) — the contrast test asserts ≥ 4.5:1 for that pair as well as warning on white. Red by mutation from q1/ui_explorer.rs.pre (old `!(cursor == i && focused)`): `light 120x40 cursor=true left: Indexed(130) right: Reset`; cp back, cmp → restored-identical.

### i18n keys added (quick pass 1, [explorer])
- `reconnect_short` en "Enter" · vi "Enter"
- `disconnected_short` en "offline" · vi "mất nối"

### Files changed (quick pass 1)
- crates/vr-ide/src/ui/explorer.rs (status_line tiers, cursor-row colours)
- crates/vr-ide/src/explorer_tests.rs (`disconnected_section_state_line_shows_at_both_sizes_and_reads_in_light`: exact short line per size; light cursor-on-state-line unfocused pair)
- crates/vr-ide/src/i18n/{en,vi}.toml (2 keys)
- snapshots ssh_sections_{120x40,80x24}.snap; qa-artifacts/S3/ans/* regenerated

### Commands (CARGO_TARGET_DIR=target-s3, run-heavy.sh)
- red q1/red.log: `dark 120x40 cursor=false left: "disconnected" right: "disconnected · Enter"`; red2 (cursor pair, mutation) as above.
- q1/run2.log: explorer_tests `ok. 69 passed` (70 with dumper); explorer_menu 28, remote_explorer 17, i18n 18, place 154, workspace_ui 35, ui::tests 199 (2 ignored) ok; remote_guard `ok. 11 passed`; `cargo fmt --all --check` fmt-exit=0; `cargo clippy --workspace --all-targets -- -D warnings` Finished, clippy-exit=0.

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| USER-13 | pass | which hint form is drawn is decided by code from the panel width (`status_line`), the cursor-row colours by code (`plain = ex.cursor != i`); no model involved anywhere in S3 |
| USER-2 / AC-S6 | pass | snapshots 120x40/80x24 + .ans tui/window × dark/light × both sizes regenerated once |
| USER-5 | pass | no new key; Enter is the existing activate |
| Design (D131, contrast) | pass | test asserts short hint whole at both sizes; light warning/white and text/selection pairs ≥ 4.5:1 |
| BASE-3 | pass | red first (q1/red.log, q1/red2.log) |
| BASE-4 | pass | real output above |
| BASE-10 | pass | related set + remote_guard |
| BASE-14 | pass | background runs, no polling |
| BASE-24 | pass | nothing staged/committed |
| BASE-25 | pass | guard exactly as written, exit 0 |
| BASE-38 | pass | rustfmt on ui/explorer.rs and explorer_tests.rs only |
| BASE-51 | pass | mutation and dumper from copies, cp back, cmp identical |
| COST-1 | pass | run-heavy.sh |
| COST-8 | pass | Edit tool only for source |
| COST-9 | pass | nothing left running |
| COST-15 | pass | snapshots/dumps written once at the end (the earlier q1/run.log write was superseded after the 80x24 tier fix; final write in run2) |
| COST-22 / D125 | pass | target-s3 reused, no other target dir |
