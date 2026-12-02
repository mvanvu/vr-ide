# I1 i18n foundation: string catalog, language setting, /lang, English fallback, missing-string test
Worktree: .claude/worktrees/i1 (branch i1-task, base master 77961d5). Side: fe.

## Progress
- read brief, common.md, task row I1, AC-19, D55; worktree is at master head (77961d5), clean.
- vr-config: UiLanguage + language setting + Settings::save_value; red (compile: no field language / no save_value) then green: 7 language_tests pass
- i18n module (crates/vr-ide/src/i18n/mod.rs, en.toml, vi.toml) + i18n_tests.rs written; red: unresolved import crate::i18n
- migrated slice: welcome (ui/welcome.rs), status bar (ui/status_bar.rs), F1 chrome (ui/palette.rs, commands/palette.rs empty_text), /lang notices (commands/slash.rs interface_language); App::lang/t/tf in app.rs
- /lang en|vi implemented (overloads the grammar /lang; en/vi rows listed first); /set language completes en/vi; docs/commands.md updated
- view tests ui/tests/i18n_view_tests.rs: red (5 failing: /lang vi -> "no file is open", lang.* keys unused, snapshots new) then green except new vi snapshots (regenerated at the end)
- red-proof of the missing-string test: mutated welcome.hint_quit -> welcome.hint_quitx (copy in qa-artifacts/I1/welcome.rs.current) -> "keys without an English entry ... ui/welcome.rs: welcome.hint_quitx"; restored by cp, cmp identical
- pty harness: qa-artifacts/I1/scripts/run.sh (+ tui_drive.py copied from T8/qc); build started via run-heavy (background)
- pty proof run (qa-artifacts/I1/screens/run1, run2): en start -> /lang vi -> Vietnamese at once -> restart still vi -> /lang en back
- new vi snapshots accepted once (INSTA_UPDATE=always on vietnamese_snapshots only); no existing snapshot changed (full run with INSTA_UPDATE=no green)
- full tests vr-ide + vr-config green; guard first run: fmt diff in ui/mod.rs (mod order) -> rustfmt on that file only -> guard green

## Summary
- Files changed: README.md, docs/commands.md, crates/vr-config/defaults/settings.toml, crates/vr-config/src/{lib.rs,settings.rs}, crates/vr-ide/src/{app.rs,lib.rs}, crates/vr-ide/src/commands/{palette.rs,slash.rs}, crates/vr-ide/src/ui/{mod.rs,palette.rs,status_bar.rs,welcome.rs}, crates/vr-ide/src/ui/tests/welcome_tests.rs (two helpers made pub(super), ADD_WORKSPACE const -> add_workspace_face(&app)).
- New: crates/vr-ide/src/i18n/{mod.rs,en.toml,vi.toml}, crates/vr-ide/src/i18n_tests.rs, crates/vr-ide/src/ui/tests/i18n_view_tests.rs, 7 vi snapshots (welcome_vi_{120x40,80x24,40x12}, welcome_no_folder_vi_{80x24,40x12}, palette_vi_{80x24,40x12}).
- Tests added: vr-config settings::language_tests (7); vr-ide i18n_tests (10: scanner, missing-string test, unused-key test, vi report, placeholder/orphan check, NFC check, fallback, bad catalog, fill, both languages); ui::tests::i18n_view_tests (9: /lang vi live + saved + restart + /lang en, already, list rows + grammar path still needs a file, unwritable file -> session + warning, no config dir, settings reload live, /set language completion, status bar vi, palette chrome vi, vi snapshots).

## Design
- Where: `crates/vr-ide/src/i18n/` (module, not a crate). Every user-visible string lives in vr-ide (the frontends only draw cells vr-ide renders); a crate would add a workspace member with one consumer. vr-config holds only the setting's type (`UiLanguage`), as it does for `TerminalPosition`.
- Catalog: TOML files compiled in (`include_str!`), `[area]` tables flattened to `area.name` keys, parsed once (OnceLock). English = source + fallback; missing everywhere -> the key itself (no panic). TOML is translator-friendly and diffable.
- Language in use: `app.settings.language`, read on every frame through `App::t/tf/lang` — no global mutable state, so tests stay isolated and start / settings reload / `/set language` / `/lang` all switch live with no extra wiring.
- Interpolation: named `{name}` placeholders, filled in one pass (`i18n::fill`), so a file name holding `{x}` is never filled again.
- Not translated (D55/AC-19): key chords (ctrl+p, Esc), file paths, LF/CRLF/UTF-8, program/io error text, metric abbreviations (CPU, RAM, SWP, DSK, LOAD, UP, RSS, CORE), the product name, numbers (formats stay 1,284 / 9.4 GiB). The almanac block (LỊCH) was already Vietnamese and is untouched.

## Deviations / decisions for the leader
1. `/lang` already existed (highlight the file as grammar `<id>`). I overloaded it: `en` / `vi` switch the interface language, any other id keeps the old meaning (and still needs an open file). No grammar id is `en` or `vi` (vr-syntax D7_LANGUAGES); a user `languages.toml` id `en`/`vi` would be shadowed — documented in docs/commands.md. The list shows `en  English · interface language`, `vi  Tiếng Việt · interface language` first. Alternative if the user prefers: a separate command name; trivial change.
2. Persistence: no existing settings command writes settings.toml (`/set`, `/theme`, ctrl+f7 are session-only, D227 "the file is never written"). The brief requires restart persistence, so `/lang` writes the single `language` line through the new `Settings::save_value` (line-level edit: comments and other lines kept, symlink written through, broken file refused and left untouched, atomic). After the write `app.settings_file.language` is updated so the watcher's reload of our own write applies nothing and shows no second notice. `/set language vi` stays session-only like every `/set`. This is a deliberate exception to D227 for this one key; flag to the user if D227 should hold strictly.
3. vi "+ Add workspace" is "+ Không gian làm việc" (the "+" carries "add"): "+ Thêm không gian làm việc" clipped its key at 80x24 (left column 36 cells).

## How I2 migrates an area (pattern + checklist)
Pattern: for each user-visible literal in the area —
- With `&App`/`&mut App` at hand: `app.t("area.name")` (returns `&'static str`) or `app.tf("area.name", &[("n", &count), ("path", &shown)])`. Without an App: take `lang: crate::i18n::Lang` as a parameter (callers pass `app.lang()`) and call `i18n::t(lang, "...")` / `i18n::tf(lang, "...", ..)` — see `files_text` / `free_text` in ui/welcome.rs and `Palette::empty_text(lang)`.
- Borrow trick: read `let lang = app.lang();` before a `&mut app.palette`-style borrow (ui/palette.rs).
- `pub const X: &str = "Text"` used for drawing becomes a function of the app (`add_workspace_face(&app)`); const tables of labels become a small fn building a Vec / array at draw time (welcome `hints`, `actions`). Keys must stay string literals at the call site (the scanner refuses `app.t(var)`); a forwarding helper marks its line `// i18n-scan: forwards`.
- Padding / brackets / separators stay in code (`format!(" {} ", app.t(..))`), not in the catalog.
- Plurals: two keys `_one` / `_other` (vi gives both the same text).
Checklist per area:
1. Add keys to `i18n/en.toml` under `[area]` (exact current English text, so existing snapshots do not change) and the Vietnamese text to `vi.toml` (NFC, full diacritics, same placeholders).
2. Replace call sites; never translate key names, paths, chords, program output.
3. `cargo test -p vr-ide i18n` — the missing-string, unused-key, placeholder, NFC tests; `cargo test -p vr-ide vi_missing_keys_report -- --nocapture` prints what vi still lacks; extend the prefix list in `vi_missing_keys_report` with the finished area so it stays complete.
4. Existing en snapshots must be unchanged; add a vi render (snapshot or `contains`) of the area at 80x24 and 40x12 and look for clipped text (Vietnamese is often longer).
5. Tests asserting English text keep working (default language is en).
Not migrated in I1 (I2): command titles/descriptions (registry, slash `description`, docs table must stay equal to `docs_table()` — keep docs English, so slash descriptions probably need a separate display path), notices from commands, dialogs, menus, explorer, find bar, terminal/AI status bars, completion tags (`tab: list (N)`), the welcome "{n} s" graph label, number formatting. Files reserved for other tasks and not touched: crates/vr-ide/src/ai/limits.rs, ai/switch.rs, ai_switch_tests.rs, crates/vr-window/** — I2 must migrate their strings (AI auto-switch notices) after A2 / V1 merge.

## Commands run (trimmed)
- vr-config red: `cargo test -p vr-config --lib language_tests` -> error[E0609]: no field `language`; error[E0599]: no method named `save_value`. Green: 7 passed.
- vr-ide red: `cargo test -p vr-ide --lib i18n_tests` -> error[E0432]: unresolved import `crate::i18n`; view tests red: 5 FAILED (/lang vi -> "no file is open", unused lang.* keys, new snapshots).
- Missing-string red-proof: mutated key -> `keys without an English entry in i18n/en.toml:\nui/welcome.rs: welcome.hint_quitx`; restored with cp, cmp identical.
- `INSTA_UPDATE=no run-heavy.sh cargo test -p vr-ide -p vr-config` (qa-artifacts/I1/tests.log):
  vr-config lib 24 passed; tests/config.rs 29 passed; tests/languages.rs 8 passed;
  vr-ide lib 1319 passed, 0 failed, 7 ignored; desktop_cli 3; login_helper 4; statusline_helper 4; tests exit 0.
  (After this run only `rustfmt crates/vr-ide/src/ui/mod.rs` reordered one `mod` line; no code change.)
- Guard as written `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` (qa-artifacts/I1/guard.log): `Finished dev profile ... guard exit 0`.
- pty proof `qa-artifacts/I1/scripts/run.sh` (debug build `run-heavy.sh cargo build -p vr-ide`, exit 0; `--tui`, 100x30, throwaway HOME/XDG dirs, removed after): screens in qa-artifacts/I1/screens/
  - run1/01_start_en: "START", "Go to file", "master · 1 file"
  - run1/03_lang_vi_typed: list row "vi  Tiếng Việt · interface language"
  - run1/04_after_lang_vi: "HỆ THỐNG", "BẮT ĐẦU", "Đi tới tệp", "Bảng lệnh", "Thoát", "1 tệp", "còn trống 25.9 GiB", notice "Ngôn ngữ giao diện: Tiếng Việt (đã lưu vào settings.toml)  (+1 nữa · Esc)"
  - run1/05_palette_vi: "┌ Bảng lệnh ─"
  - run1/06_file_status_vi: status bar " ĐỌC src/main.rs · ... · Dòng 1, Cột 1 · LF · UTF-8"
  - settings_after_run1.toml: `language = "vi"`; run2/07_restart_vi: welcome in Vietnamese after restart
  - run2/08_after_lang_en: back to "SYSTEM"/"START", notice "Interface language: English (saved in settings.toml)"; settings_after_run2.toml: `language = "en"`
  - Some screen dumps hold stray `38;2;...m` fragments: the harness's minimal parser losing escape sequences split across pty reads (same in the en screens), not app output.

## Out-of-scope noticed
- none new.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| atomic file write | capabilities.md, vr-config recent.rs | reused `vr_config::write_atomic` in `Settings::save_value` |
| setting enum pattern | vr-config settings.rs | followed `TerminalPosition` (serde lowercase, default) |
| apply a settings change live | commands/slash.rs | reused `apply_settings`; reload path `config_reload.rs` unchanged (works through `Settings::names()`) |
| pty driver | qa-artifacts T8/qc/tui_drive.py | copied to qa-artifacts/I1/scripts/tui_drive.py |
| welcome test fixtures | ui/tests/welcome_tests.rs | reused `welcome_app` / `empty_welcome_app` (made pub(super)) |
| i18n catalog | capabilities.md, grep i18n/t( | none existed; built `crates/vr-ide/src/i18n/` (added to capabilities.md) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to i18n module, vr-config setting, the slice's call sites, docs/README lines for the setting; ai/limits.rs, ai/switch.rs, ai_switch_tests.rs, crates/vr-window untouched (`git status` above) |
| BASE-2 | pass | AC-19 contract: `language = "en"\|"vi"`, `/lang en\|vi` live, en fallback, missing-string test; deviations 1-3 listed above |
| BASE-3 | pass | red runs quoted in Commands run (vr-config E0609/E0599, vr-ide E0432, 5 view tests FAILED, mutation red-proof) |
| BASE-4 | pass | tests.log / guard.log trimmed output above |
| BASE-5 | pass | build, full tests, clippy via run-heavy.sh; pty session exited (exit_status 0 in run1/run2) |
| BASE-6 | pass | code, comments, notes English; Vietnamese only in vi.toml / test expectations (D55) |
| BASE-9 | pass | `/lang` arg is checked against `UiLanguage::from_id`; settings file write refuses unparseable files and verifies the result reads back (`save_value_refuses_a_broken_file_and_leaves_it_alone`) |
| BASE-10 | pass | per-step related runs (`-p vr-config language_tests`, `-p vr-ide i18n`, slash/welcome/status/palette/config_reload filters); whole vr-ide + vr-config once at the end as the brief asks |
| BASE-14 | pass | build / tests / guard ran as background tasks, turn ended, resumed on notification |
| BASE-15 | pass | no process stopped by name; only my own background tasks, all finished |
| BASE-16 | pass | `## Reuse` table |
| BASE-17 | pass | nothing installed; no write to $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first, progress lines per step (top of this file) |
| BASE-20 | pass | removed consts ADD_WORKSPACE / AI_SESSION / NO_FOLDER_LINE / ACTIONS / FOLDER_ACTIONS: `grep -rn` over crates found uses only in welcome.rs, status_bar.rs and welcome_tests.rs, all migrated |
| BASE-22 | pass | setting key `language` follows settings.toml snake_case; test files `i18n_tests.rs`, `ui/tests/i18n_view_tests.rs` follow neighbours |
| BASE-23 | pass | entry paths tested: `/lang` (live + saved), settings reload (`a_settings_reload_switches_the_language_live`), restart (`Settings::load` + pty run2), `/set language` completion |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | guard run exactly as written, exit 0 (guard.log) |
| BASE-32 | pass | D55 kept (docs/code English, keys/paths/output untranslated); D227 exception for `language` only, flagged in Deviations 2 |
| BASE-35 | pass | user-rules: English in repo files; Vietnamese only as catalog data per D55 |
| BASE-38 | pass | rustfmt run on the changed files only; `cargo fmt --all --check` used only as check |
| BASE-45 | pass | AC-19 text present in $TEAM_WS/01_spec.md line 71 unchanged |
| BASE-46 | pass | pty run on the debug build made after the last runtime change (only test/catalog-free fmt change to ui/mod.rs mod order afterwards, a cfg(test) module line) |
| BASE-51 | pass | mutation started from qa-artifacts/I1/welcome.rs.current, restored by cp, `cmp` identical |
| COST-1 | pass | heavy commands through run-heavy.sh |
| COST-3 | pass | no sleep/pgrep loops; background tasks + notifications |
| COST-4 | pass | one full vr-ide/vr-config run at the end, as the brief asks |
| COST-8 | pass | edits batched per file through spec files (qa-artifacts/I1/scripts/*.spec) |
| COST-9 | pass | nothing left running (all background tasks completed; pty child exited) |
| COST-10 | pass | related set included test files naming changed files (welcome_tests.rs, slash/slash2_tests, config_reload_tests) via the filters |
| COST-13 | pass | scripts in qa-artifacts/I1/scripts |
| COST-15 | pass | new vi snapshots generated once after the code was final; existing snapshots unchanged |
| COST-16 | pass | full outputs in qa-artifacts/I1/{build,tests,guard}.log; only summaries read |
| AC-19 | pass | i18n_view_tests (9) + i18n_tests (10) + pty screens qa-artifacts/I1/screens |

n-a: BASE-7 (no commit in this task) · BASE-8 (no new dependency; toml/tempfile already deps) · BASE-11, BASE-13 (no shared-tree git ops, nothing untracked deleted beyond my throwaway HOME under qa-artifacts) · BASE-12 (no other repository written) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data/app) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser session / outward write / credentials) · BASE-31 (no containers) · BASE-33 (no other system relied on) · BASE-34 (no blocked step) · BASE-36 (within the app scope) · BASE-37 (not a runtime-defect fix) · BASE-39 (no schema) · BASE-42 (no test-runner settings change) · BASE-43 (no access rule) · BASE-44 (no fake adapter) · BASE-47 (no fixed computed value) · BASE-48 (no machine state claimed beyond quoted files) · BASE-49 (no installed program's usage probed) · BASE-50 (developer, not verifier) · COST-2 (developer role checks only) · COST-5 (no browser/server/watcher started) · COST-6 (no audit) · COST-7 (no API/DOM checks) · COST-11 (no e2e target) · COST-12, COST-22 (leader rules) · COST-14 (no CI) · COST-17 (no merge conflict) · COST-18 (no doomed run) · COST-19, COST-20, COST-21 (qc rules)

DONE I1

## Fix round 1
Merged master first (D60). Every finding of review_I1.md fixed test-first.
- i18n_tests.rs: scanner reads the whole text; whitespace/newlines skipped after `(` and after the skipped `lang,`; `//` comments stripped anywhere outside string literals; bare `t(`/`tf(` scanned when a `use ... i18n::` imports them. New test `the_scanner_reads_wrapped_calls_comments_and_bare_calls` (red on the old scanner: "key is not a string literal" on a wrapped `app.tf(`). Forwarding helper in i18n/mod.rs `tf` carries the `i18n-scan: forwards` marker.
- settings.rs: `save_value` keeps the trailing comment, keeps CRLF, writes through a dangling symlink (read_link, relative to the link's folder); new tests for each (red before). Returns a typed `SaveError` (exported from vr-config), Display = English text. Docs: `TerminalPosition` doc restored, `UiLanguage` doc proper.
- slash.rs: `/lang` failure texts via catalog keys `lang.err_no_config_dir/err_unknown/err_io/err_broken/err_place` (en + vi); view test updated to Vietnamese texts.
- vi.toml: English header comment; `read_only_short = "[đọc]"`.
- Commands: `INSTA_UPDATE=no run-heavy cargo test -p vr-ide -p vr-config`: vr-ide 1320 passed / 7 ignored, vr-config 27 + 29 + 8 + 3 + 4 + 4 passed, exit 0. Guard as written (fmt --all --check, clippy --workspace --all-targets -D warnings): exit 0. No snapshot changed. Logs: .ai-dev-team/workspace/qa-artifacts/I1/.
- Nothing left running.

| Rule | Result |
|---|---|
| AC-19 | pass |
| D55 | pass |
| D85 | pass |
| BASE-6 | pass |
| BASE-25 | pass |
| BASE-38 | pass |
| BASE-3 | pass |
| COST-15 | n-a |

DONE

## Quick pass
Test-first (two new tests red, then green):
- `strip_comments` now errors when the `i18n-scan: forwards` marker stands on a line holding a string literal; a new test fails if the marker appears outside app.rs (exactly 2 allowed, the forwarding helpers). The unneeded marker in i18n/mod.rs is removed.
- `imports_bare_t` looks at every `use` wherever it stands (after an attribute, inside a block, multi-line braces) and errors on a rename of `t` / `tf`; tests cover each case and a `use` of another module's `t`.
- vi.toml `err_no_config_dir = "không xác định được thư mục cấu hình"` (view test updated).
- `INSTA_UPDATE=no run-heavy cargo test -p vr-ide -p vr-config` exit 0 (vr-ide 1323 tests incl. 3 new); guard as written (fmt --all --check, clippy --workspace --all-targets -D warnings) exit 0. No snapshot changed. Nothing left running.

DONE
