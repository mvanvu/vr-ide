# MENU right-click menus in the chosen language; narrow welcome rows

## Progress
1. Survey: every context menu is built in `commands/explorer_menu.rs` and drawn by `ui/explorer_menu.rs`. The editor text, the Changes view and the find panel have no right-click menu.
2. Red: walking test failed on "New…". Implementation, then related tests, red proof, clippy. Done.

## Menus and their vi texts
| Menu | English (unchanged) | Vietnamese |
|---|---|---|
| Explorer file / folder / root | New… / Rename… / Copy / Cut / Paste / Delete | Mới… / Đổi tên… / Sao chép / Cắt / Dán / Xóa |
| Explorer folder / root | Search in Folder / Replace in Folder | Tìm trong thư mục / Thay thế trong thư mục |
| Explorer SVG file | Open as Text (command title, already translated) | Mở dưới dạng văn bản |
| Explorer root | Add Folder to Workspace… / Remove Folder from Workspace | Thêm thư mục vào không gian làm việc… / Gỡ thư mục khỏi không gian làm việc |
| WORKSPACES header and add row | Add Workspace… | Thêm không gian làm việc… |
| SSH header and add row | Add Connection… | Thêm kết nối… |
| SSH connection (by state) | Connect / Stop Connecting / Disconnect / Retry / New Terminal / Edit… / Details… / Remove… | Kết nối / Dừng kết nối / Ngắt kết nối / Thử lại / Cửa sổ dòng lệnh mới / Sửa… / Chi tiết… / Xóa… |
| Terminal tab (panel bar and editor strip) | Rename / Close | Đổi tên / Đóng |

Only the Explorer file, folder and root entries were hard-coded English; the others already used i18n. Entries act through `MenuAction`, never through their text. A menu takes its labels when it opens; any key or click closes it, so `/lang` cannot run while one is open.

## Narrow welcome rows
- Every welcome text goes through `Pen::put`, which now cuts with `ui::tabs::truncate` (`…`).
- Monitor values too wide for the pane drop the less important part (Disk: the word "free"; RAM and Swap: the total), then end in `…`.
- A menu label wider than the screen also ends in `…`.
- D? (MENU): on a pane too narrow for "còn trống 166.2 GiB" the Disk row shows "166.2 GiB" (the free size) without the word "free".

## Failure cases
- Narrow pane, value or tip too wide: test `ui/tests/welcome_tests.rs::narrow_rows_keep_their_units_or_end_in_an_ellipsis`.
- Menu label wider than the screen: test `explorer_menu_tests.rs::a_menu_narrower_than_its_label_cuts_it_with_an_ellipsis`.
- Entry without a translation: test `explorer_menu_tests.rs::every_context_menu_entry_is_translated_in_vietnamese`.
- Language changed while a menu is open (settings file edited outside): n-a, the menu is short-lived and reopens in the new language.
- Network, async answers, concurrent writers, sign-out: n-a, drawing and fixed texts only.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| ellipsis cut | `ui/tabs.rs`, `ui/status_bar.rs` | reused `ui::tabs::truncate` |
| menu wording | `i18n/vi.toml` [cmd], [explorer], [terminal], ssh/vi_explorer.toml | terminal and SSH keys reused; ten `explorer.menu_*` keys added with the palette's vi wording |

## Commands (final code)
- `cargo check --workspace --all-targets`: Finished, no warnings.
- `cargo test -p vr-ide --lib -- menu i18n welcome explorer workspace_ui changes tabs`: `544 passed; 0 failed; 1 ignored`.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: Finished, clean.
- rustfmt on the changed .rs files.
- Red proof: walking test failed on `no Vietnamese text for the menu entry "New…"` before the change; with the old `ui/welcome.rs` and `ui/explorer_menu.rs` copied back, `narrow_rows_keep...` and `a_menu_narrower...` both FAILED; restored and `cmp` equal.

## Tests added
- `every_context_menu_entry_is_translated_in_vietnamese`
- `a_menu_narrower_than_its_label_cuts_it_with_an_ellipsis`
- `narrow_rows_keep_their_units_or_end_in_an_ellipsis`

Snapshots changed: none. Docs: the menu names quoted in `docs/usage.md` and `docs/keymap.md` are still correct.

## Files
- crates/vr-ide/src/commands/explorer_menu.rs
- crates/vr-ide/src/explorer_menu_tests.rs
- crates/vr-ide/src/i18n/en.toml
- crates/vr-ide/src/i18n/vi.toml
- crates/vr-ide/src/ui/explorer_menu.rs
- crates/vr-ide/src/ui/tests/welcome_tests.rs
- crates/vr-ide/src/ui/welcome.rs

## Self-review
- Diff read: `ADD_ROOT` / `REMOVE_ROOT` / `ITEMS` / `FOLDER_ITEMS` constants are gone with no remaining reference (grep).
- At 40 columns and up the welcome snapshots are unchanged.
- Not run: a walk on a real window (qc).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: only the seven files under Files |
| BASE-3 | pass | red proof above |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | every cargo call through `run-heavy.sh`; no process left |
| BASE-6 | pass | comments in English, traps and contracts only |
| BASE-9 | pass | no new input, secret or entry point; drawn texts only |
| BASE-11 | pass | only the menu worktree; no checkout, stash or reset |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | this file created before the first change |
| BASE-20 | pass | grep for the removed constants: zero hits |
| BASE-25 | pass | clippy and i18n_tests clean |
| BASE-32 | pass | D55: walking test; D-FIX5-20/21: welcome tests in the 544 pass |
| BASE-38 | pass | rustfmt on the changed files only |
| BASE-47 | pass | Readers: `Pen::put` serves every welcome row; `Meter.value` is read only by `monitor_block`; menu labels are read by `Menu::size` and `ui/explorer_menu.rs` |
| BASE-51 | pass | `qa-artifacts/MENU/*.new` copies, `cmp` equal after restore |
| BASE-54 | pass | build output in `qa-artifacts/MENU/target`, kept for the merge check |
| BASE-56 | pass | ten keys, one fit step for monitor values, no option or setting |
| COST-1 | pass | `run-heavy.sh` |
| COST-3 | pass | no polling |
| COST-5 | pass | no background task started |
| COST-8 | pass | batched reads and edits |
| COST-10 | pass | related filters from the brief |
| COST-15 | pass | no snapshot regenerated |
| COST-26 | pass | related set only, one test process at a time |
| COST-31 | pass | Failure cases and Self-review sections |
| USER-5 "vr-ide has its own hotkey set, one key per command" | pass | no key added or changed |
| USER-13 "vr-ide code makes every decision it can" | pass | labels and cuts are decided in code |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | test fixtures use `host.example`, `api`, `web` |
| USER-22 "remove everything means everything" | n-a | no feature removed |
| USER-25 "user docs use plain everyday language" | n-a | docs unchanged |

n-a: BASE-2, BASE-23, BASE-26, BASE-39, BASE-44 (no contract, rewrite, schema or fake changed) · BASE-7, BASE-24 (no commit or index change) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-12, BASE-28, BASE-33, BASE-40, BASE-41, BASE-43, BASE-48, BASE-49 (no other repository, system, account or external program) · BASE-13, BASE-14, BASE-15 (nothing deleted, no background wait or process to stop) · BASE-18 (no sub-agent used) · BASE-21 (no secret in output) · BASE-22 (only i18n keys, named like their neighbours) · BASE-27, BASE-30, BASE-31, BASE-42 (no shared data, container or runner setting) · BASE-29 (no browser) · BASE-34 (no step blocked) · BASE-35, BASE-52, BASE-45 (leader records) · BASE-36 (one app) · BASE-37, BASE-46 (real-window replay belongs to the qc walk) · BASE-50 (verifier rule) · BASE-53 (no stored value) · BASE-55 (no e2e suite for this terminal UI) · COST-2, COST-6, COST-7, COST-11, COST-13, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21 (no audit, e2e, CI, script suite, golden merge or qc run) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-23, COST-24, COST-25, COST-28, COST-30, COST-39 (no long run, qc build, load, flake, review or leaked process) · COST-37, COST-38 (build mode is the leader's choice; brief commands followed) · COST-4, COST-9 (merged rules) · BASE-10 (merged rule)
