# I2 Vietnamese translation + catalog migration
Worktree .claude/worktrees/i2 (branch i2-task, base cd0d1d2). Side fe.

## Progress
- read brief, I1 notes, i18n module (App::t/tf, i18n::t/tf, scan test)
- area 1 palette command titles (cmd.* keys, i18n::command_title, App::cmd_title), find bar/search status, app.rs notices, file.rs prompts, explorer.rs commands migrated; scripts in qa-artifacts/I2/*.pl (never use \| in s|..| patterns: it garbled app.rs/slash.rs/file.rs once, restored from copies)
- migrated also: find.rs, search.rs (app-side), commands/app.rs quit dialog, nav.rs, app_workspace.rs, config_reload.rs, commands/workspace.rs; lib tests green except vi snapshot (regen at end)

## HANDOVER (context limit; tree compiles, `cargo test -p vr-ide --lib` = 1327 pass, 1 expected fail: vi snapshot palette_vi_80x24)
Worktree .claude/worktrees/i2 (branch i2-task), nothing committed. Catalog now 460 keys en = 460 vi (was ~65). rustfmt run on changed files only; guard (fmt --all --check + clippy -D warnings) NOT yet run. run-heavy full test NOT yet run. Snapshots NOT regenerated (do once at the very end: INSTA_UPDATE=always on vietnamese_snapshots; palette_vi_* changes because command titles are now Vietnamese).

### Mechanism added (reuses I1 App::t/tf)
- i18n::command_title(lang,name,english) -> `cmd.<name>` entries (86 palette titles); App::cmd_title(spec); palette ranks/lists localized titles. i18n::slash_description -> `slash.<name>` (34); SlashCommand::describe(lang). i18n::pick(n,one,other) for plurals (caller builds both with literal keys, scanner needs literal keys; `if x {"a"} else {"b"}` as key is rejected).
- Tests added in i18n_tests.rs: vietnamese catalog complete (no missing vi key), command_titles_match_the_registry, slash_descriptions_match_the_command_table, test_reference_constants_equal_their_catalog_entries (app::NO_FOLDER / SPACE_HINT are now #[cfg(test)] consts). unused-key test exempts cmd.* and slash.<command name>.
- Signature changes: slash::parse(lang,input), slash::submit(lang,..), App::needs_folder(what) unchanged but callers pass app.t(..); search status_text/progress_text(lang). Test call sites updated: slash_tests.rs, ai_switch_tests.rs:1997, workspace_ui_tests.rs:956 (one line each; ai_switch_tests is outside ai/ but A2 may touch it: trivial merge).

### Areas done (en text byte-identical to old; existing English tests green)
palette titles; find bar + find.rs notices/dialog; search.rs app-side notices/confirm/apply summary/quit-stuck; app.rs notices (watch, read-only, theme, keyboard notice, goto-file); file.rs (save/save-as/replace/changed/deleted/close dialogs); explorer.rs commands (new/rename/move/trash/paste/describe errors/reveal reasons); commands/app.rs quit dialog; nav.rs; app_workspace.rs (jobs, nested replace, session counts, dialogs); config_reload.rs; commands/workspace.rs; terminal.rs (close/quit dialogs, position notices, errors); slash.rs (parse errors, row descriptions, most notices incl. rider: NO_FILE -> slash.no_file, "no language" -> lang.no_language).
Catalog areas: cmd, slash, dialog, app, file, find, search, what, explorer, quit, nav, ws, config, terminal (+ I1 welcome/status/palette/lang).

### Left to do (not migrated)
1. slash.rs: key_table heading/title text (~3), changed_on_disk() ws-save message, `/help` text, docs table stays English.
2. UI chrome (ui/): folder_picker.rs render (OPEN_LABEL, CANCEL_LABEL, PLACEHOLDER, KEYS words, toggle_label, "enter: go to " — needs a `lang` param on folder_picker::render, called from ui/mod.rs:48,111; test helper draw() line 346; test uses KEYS); dialog.rs footer "Enter: OK · Esc: Cancel" (:420); tabs.rs "untitled" (:38); explorer.rs NO_FOLDER_HINT (ui/explorer.rs:24, used by empty_workspace_tests); terminal_view.rs hints "hide"/"click editor" (leave_text/hint); ssh_view.rs " editor " (:68); find_bar leftovers none known.
3. State modules without app/lang: folder_picker.rs notices ("reading…", "no sub-folders", "no such folder", ...), explorer.rs:311 io message, vr-config ConfigWarning / WorkspaceError Display texts (shown inside {error}), search worker row errors (search.rs ~1246-1315, 1491-1599), ssh detail text (parsed by prefix "runs: "/"in " — leave), git.rs (BLAME_ON etc., ~3 + git.rs notices), session.rs (skipped_notice, 3), place.rs not_available, main.rs, window_frontend.rs menu notices, commands/ssh.rs (6), commands/file.rs `with_errors`/misc, completion.rs rows text, recovery.rs, monitor.
4. Deferred areas (after A2, A3, C3/A4 merge): crates/vr-ide/src/ai/** (switch.rs 15 notices, mod.rs 19, review.rs 9, restore 4, usage 2, limits, tab_menu, accounts, history, spawn; ai dialogs still use commands::file::CANCEL/CLOSE English consts, keep those consts until ai migrates), ui/ai_view.rs, ui/ai_changes.rs?, ui/welcome* (remaining welcome strings beyond I1 slice), remote notices (vr-remote crate strings reaching screen: not inspected).
5. Final steps: live `vr-ide --tui` pass in vi (throwaway VR_IDE_CONFIG_DIR, 80x24: palette, find bar, dialogs, explorer, terminal), regenerate vi snapshots once, add vi snapshot(s) if wanted, `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide -p vr-config`, guard as written in project-profile.md, fill ## Rule compliance table (AC-19, BASE, COST) and counts.

### Gotchas
- Never use `\|` inside `s|..|..|` perl patterns (acts as alternation, garbled app.rs/slash.rs/file.rs once; restored). Use `s~..~..~`. Scripts: qa-artifacts/I2/*.pl, originals *.orig.
- Scanner: key must be a string literal first arg of .t/.tf; build plural pairs with i18n::pick.
- Vi wording conventions used: Cây thư mục (explorer), Dòng lệnh (terminal), Không gian làm việc (workspace), Tệp, Thẻ (tab), Bảng lệnh, Giữ bản của tôi, Thoát luôn.
- Nothing running; no background tasks.

## Continuation
- started: reading remaining items 1,2,3,5 (second developer)
- item 1 done (slash key_table, ws save messages)
- item 2: folder_picker render migrated (lang param, [picker] keys)
- item 2 done: dialog footer, tabs, explorer hint, terminal_view, ssh_view
- item 3: folder_picker.rs notices done (lang field set by renderer, error_text maps reader errors)
- item 3 plan: WorkspaceError::message(lang), config_warning_text(lang,w), session StartNotice/SaveError enums, then git/place/window_frontend/ssh/main/cli/completion/search worker
- item 3: WorkspaceError::message, i18n::doc_error, i18n::config_warning, cli notices as WorkspaceError done
- item 3: session.rs StartNotice/SaveError/skipped_notice done
- item 3: git.rs done (lang field), next place/window_frontend/ssh/main/completion/search worker
- item 3: place.rs, window_frontend/desktop done
- item 3: commands/ssh.rs + LineError::message done (ssh detail text left)
- item 3: completion.rs done
- item 3: search worker_text done; remaining: scan for leftover literals (remote, recovery, main, file.rs)
- item 3 done (vr-remote: no vr-ide screen path yet, remote/ are stubs). Next: rustfmt changed files, guard, tests, snapshots, live
- live vi check done (palette, slash rows, folder picker, quit dialog, welcome; no clipping at 80x24; explorer/terminal not driven: harness cost). Finding: palette search with non-ASCII needle (ô, à) finds nothing: vr-fs FileIndex passes the raw needle to nucleo Matcher (not in I2 scope)
- full test + guard running in background (run-heavy then fmt+clippy); results to follow below

## Continuation result
Done this round: items 1, 2, 3, 5. Item 3: folder_picker notices (lang field set by renderer), WorkspaceError::message(lang), i18n::doc_error, i18n::config_warning (+reload variant), session StartNotice/SaveError, git.rs (GitState.lang; notices, relative_age(lang), detached, blame labels), place.rs not_available(lang), window_frontend/desktop notices, commands/ssh.rs (+LineError::message), completion tag/detail(lang), search worker_text(lang), clipboard::error_text, cli notices as WorkspaceError. Also find-bar scope labels.
Catalog: en 641 keys = vi 641 keys (was 460). Vi snapshots regenerated once (palette_vi_80x24, palette_vi_40x12).
Left English on purpose: ssh detail text ("runs: ", "in "; parsed by prefix), exit_messages (printed after quit), CLI stderr, OS/regex error text, vr-config/vr-core Display (logs), recent_files writer-start error, explorer.rs "outside every workspace folder" (internal invariant).
vr-remote strings: remote/connect.rs, lifecycle.rs and ui/remote_view.rs are stubs in this tree, so no vr-remote text reaches the screen through vr-ide notices yet; nothing migrated, revisit when R28/R29 land.
Deferred (item 4, untouched): ai/**, ui/ai_view.rs, ui/welcome*.
Finding (not fixed, outside fe scope): palette search with a non-ASCII needle ("không", "làm") finds nothing; ASCII ("khong") works. vr-fs file_index.rs passes the raw needle to nucleo Matcher with normalization on. Needs a vr-fs fix (normalize needle) before vi users can type diacritics.
Live: vr-ide --tui, language=vi, 80x24, throwaway VR_IDE_CONFIG_DIR: welcome, palette, slash rows, folder picker (hint, toggle, notices), quit dialog, find bar: Vietnamese, no clipping. Explorer/terminal panes not driven.
Commands: run-heavy cargo test -p vr-ide -p vr-config: vr-ide lib 1327 passed, 0 failed, all other suites ok. Guard (cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings): exit 0.
Nothing running; no commit/stage.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-19 | pass | catalog en=vi=641, vietnamese_catalog_complete + every_english_entry_is_used + source scan green; live vi run; deferred list above |
| BASE-11 | pass | no checkout/stash/reset |
| BASE-14 | pass | long run in background, no polling loops |
| BASE-19 | pass | Continuation written first, updated per step |
| BASE-24 | pass | nothing committed/staged |
| BASE-25 | pass | guard run exactly as profile, exit 0 |
| BASE-38 | pass | rustfmt only on changed files |
| BASE-51 | pass | originals copied to qa-artifacts/I2 before scripted edits; no mutation experiments |
| COST-8,13,15 | pass | perl/Edit only; scripts in qa-artifacts/I2; snapshots regenerated once |
| COST (rest) | pass | per-area related tests, one full run-heavy |
| BASE (others), DESIGN-23, BASE-34 | n-a | not exercised |

## Fix round 1
- started: reading code for 5 fix items
- items 1-5 coded; red proven by mutation (terminal exit text, keys tab refresh, palette sort), vi palette snapshots regenerated once; full run-heavy + guard next
- full run: vr-ide lib 1349 passed, 0 failed; guard (fmt --check && clippy -D warnings) exit 0. Nothing running.

## Fix round 1 result
1 fixed: terminal.exit_long/mid/short in catalog (render_grid takes lang); tests terminal_tests/ssh_tests use the catalog; vi test added in an_exited_terminal_shows_the_banner_and_enter_restarts_it.
2 fixed: apply_settings calls refresh_keys_tab on a language change (test an_open_keys_tab_is_written_again_when_the_language_changes).
3 fixed: i18n::sort_key folds Vietnamese accents/đ; palette empty-query + tie order use it (test the_vietnamese_palette_lists_accented_titles_among_their_letters). Vi palette snapshots regenerated once.
4 fixed: wording changes in vi.toml; replace_label_short "Th ".
5 fixed: WorkspaceError::NoFolder variant.
Red proofs by mutation (copies in qa-artifacts/I2, restored, cmp ok).

## Rule compliance (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-19 | pass | exited terminal Vietnamese test, keys re-render test, catalog en=vi tests green |
| BASE-11, 14, 24, 25, 38, 51 | pass | no checkout/stash/reset; background run; nothing staged; guard exit 0; rustfmt on changed files; mutations restored with cmp |
| BASE-19 | pass | Fix round 1 notes written first |
| COST-8,13,15 | pass | perl/Edit; scripts in qa-artifacts; snapshots once |
| COST (rest) | pass | related tests, one full run |
| others | n-a | not exercised |
