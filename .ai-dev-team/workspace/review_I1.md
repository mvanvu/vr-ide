# Review I1 — i18n foundation (commit 29081f9, worktree .claude/worktrees/i1)

Tools available: Read, Bash (read-only use), Write (this report only), Skill, SendMessage, SubagentHandback.
Skills loaded: code-review-checklist, security-review-checklist, ui-ux-design (design QA). No suites run (brief item 8).

## Findings

[major] crates/vr-ide/src/i18n_tests.rs:15-45 — the missing-key scanner works line by line, so a rustfmt-wrapped call fails the test
Scenario: I2 adds a long call; rustfmt (part of the guard) wraps it as `app.tf(\n    "status.x",\n    &[...],\n)` or `i18n::tf(\n    lang,\n    "x.y",`. `call_site_keys` sees `.tf(` with nothing after it on that line (or no `,` for `i18n::tf(`) and returns "the key is not a string literal". Both `every_key_a_call_site_names_has_an_english_entry` and `every_english_entry_is_used` panic on correct code. The developer then has to rework the code or the scanner, so the test blocks I2 (brief item 5 asks that it does not). Today every call fits on one line, so this is not visible yet.
Fix: scan the whole file text, not each line. After the pattern (and after the skipped first argument's `,`), skip all whitespace including newlines. Strip `//` comments per line first, so a trailing `// app.t("x")` no longer counts as a use (also a gap now: only lines that *start* with `//` are skipped). Add a scanner case with a wrapped `app.tf(` and a wrapped `i18n::tf(` to `the_scanner_finds_literal_keys_and_refuses_others`.

[minor] crates/vr-ide/src/i18n_tests.rs:20 — calls the scanner cannot see go unchecked
Scenario: `use crate::i18n::t;` followed by `t(lang, "welcome.typo")` matches none of the four patterns. The missing key is never reported and the screen shows `welcome.typo`.
Fix: fail the scan on any `use ... i18n::{t|tf}` import (and on `i18n::{` imports that list `t`/`tf`), or match a bare `t(` / `tf(` whose second argument is a literal.

[minor] crates/vr-config/src/settings.rs:258-264 — `save_value` drops the comment at the end of the line and turns CRLF line breaks into LF
Scenario: `language = "en" # my note` becomes `language = "vi"` and the note is lost (the test at language_tests pins this loss). A settings.toml saved with CRLF comes back with LF on every line, because `lines()` and then `join("\n")` are used.
Fix: keep the old line's text after the value (`#...` outside the quoted value), or at least write the comment again. Detect `\r\n` in `text` and join with it.

[minor] crates/vr-config/src/settings.rs:246 — a dangling symlink is replaced by a regular file
Scenario: settings.toml is a link to a dotfiles file that does not exist yet. `canonicalize` fails, the code falls back to the link path, and `write_atomic` renames a new file over the link, so the dotfiles setup is cut off without a word.
Fix: when `symlink_metadata(path)` says the path is a symlink, use `read_link` (resolved against the link's folder) as the target.
Symlink safety (brief item 5): writing through the link is safe here. The link sits in the user's own config folder and the app runs as that user, so no privilege boundary is crossed. `write_atomic` writes a temp file in the target's folder and renames it, so it cannot truncate a device or FIFO. A target in a folder the user cannot write fails cleanly and leads to the session-only warning. The read-back check refuses an edit that would corrupt the file.

[minor] crates/vr-config/src/settings.rs:31 — doc comment in the wrong place
Scenario: `/// Where the terminal panel sits (D227).` is now the first line of `UiLanguage`'s docs, and `TerminalPosition` has lost its doc.
Fix: move that line back above `TerminalPosition`.

[minor] crates/vr-ide/src/i18n/vi.toml:1 — a repository comment in Vietnamese (user rule: files in English; D55 only allows Vietnamese as catalog data)
Fix: `# vr-ide interface text, Vietnamese. Same keys as en.toml; ...`.

[minor] crates/vr-ide/src/i18n/vi.toml:39 — `read_only_short` is the same as the long form
Scenario: the short tier exists to free room on a narrow status bar. `[chỉ đọc]` takes 9 cells, against 4 for `[RO]`, so at 40–60 columns the file name gets cut earlier in Vietnamese than in English. Nothing overflows, because the widths are measured. Options: `[đọc]` (6 cells, costs nothing), or keep the current text and accept the shorter file name. The user decides.

[minor] crates/vr-ide/src/commands/slash.rs:1448 — a new notice part is not in the catalog
Scenario: with `/lang vi` and no config folder, the warning reads "Ngôn ngữ giao diện: Tiếng Việt cho phiên này; chưa ghi được settings.toml: no configuration folder is known", which mixes English into a Vietnamese line. The `save_value` errors ("could not place ...", "has an error ...; fix it first") are English too. They are app text, not program output.
Fix: add `lang.no_config_dir` (or leave it for I2 and list it in the I2 notes).

Note, not a finding: `save_value` reads, edits and then renames. Another program that writes settings.toml between that read and the rename has its write overwritten. The only writers are user actions in another program in the same few microseconds; the app's own buffer save runs on the same thread and cannot interleave. I could not find a reachable path. If the leader wants it closed anyway: re-read the file just before the rename and redo the edit if it changed.

## Verified, no defect
- Catalog: stable `area.name` keys; `include_str!` embedding; OnceLock parse; English used when the vi key is missing; the key itself shown when no catalog has it (`&'static` key, no panic). `fill` makes one pass, and a value holding `{b}` is not filled again (tested). Unknown braces are kept.
- Cost per frame: one OnceLock get plus one HashMap lookup per string, with small Vec/String allocations for the welcome actions and hints. Negligible.
- Watcher: the event for the app's own write compares against `settings_file.language`, which was already set to `to`, so `changed` is empty, nothing is applied and no notice is shown (`saved=false`). The test drives `config_file_changed`. Event handling is single-threaded, so the update happens before the event is handled.
- The `/lang` overload: `en`/`vi` are checked first, any other id keeps the grammar path (the test checks that `/lang rust` still needs a file). `languages.toml` ids `en`/`vi` are shadowed, as documented. The "already" case avoids a write.
- Vietnamese, line by line: natural wording, full diacritics in NFC (there is a test), placeholders the same as English (there is a test). Acceptable choices: "Dòng lệnh" (Terminal), "Cây thư mục" (Explorer), "theo dõi: chỉ có trên Linux". Key chords, paths, LF/UTF-8, metric names and numbers are left untranslated.
- Snapshots: 7 new vi snapshots read; no clipping at 120x40, 80x24 or 40x12; the add-workspace button and its key fit at 40x12 (D85). No existing snapshot changed.
- Docs: the README settings line, the docs/commands.md text and the `/lang` table row match the code; `/set language` stays session-only, as documented.
- Settings save refuses a file that does not parse and leaves it unchanged (there is a test); the folder is created when missing; file permissions are restored.

## Files read
- README.md — read
- docs/commands.md — read
- crates/vr-config/defaults/settings.toml — read
- crates/vr-config/src/lib.rs — read
- crates/vr-config/src/settings.rs — read
- crates/vr-ide/src/app.rs — read
- crates/vr-ide/src/commands/palette.rs — read
- crates/vr-ide/src/commands/slash.rs — read
- crates/vr-ide/src/i18n/en.toml — read
- crates/vr-ide/src/i18n/mod.rs — read
- crates/vr-ide/src/i18n/vi.toml — read (line by line)
- crates/vr-ide/src/i18n_tests.rs — read
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/ui/mod.rs — read
- crates/vr-ide/src/ui/palette.rs — read
- crates/vr-ide/src/ui/status_bar.rs — read
- crates/vr-ide/src/ui/tests/i18n_view_tests.rs — read
- crates/vr-ide/src/ui/tests/welcome_tests.rs — read
- crates/vr-ide/src/ui/welcome.rs — read
- 7 new .snap files (palette_vi 40x12/80x24, welcome_vi 120x40/80x24/40x12, welcome_no_folder_vi 80x24/40x12) — read
- Followed contracts: crates/vr-ide/src/config_reload.rs (reload diff), crates/vr-config/src/recent.rs write_atomic

## Rule check I1
| Rule | Result | Evidence |
|---|---|---|
| AC-19 | pass | live switch via /lang, /set and reload (i18n_view_tests); en fallback and key shown (`lookup`, test); keys, paths and output untranslated; missing-string test exists, but see the major on its robustness |
| D55 | pass | settings `language`, live /lang; docs and code English; vi only in the catalog (except the vi.toml:1 comment, minor) |
| D85 | pass | overload slash.rs:1416; only the `language` line written (settings.rs:232-288); /set session-only; button "+ Không gian làm việc" fits at 80x24/40x12 snapshots |
| BASE-1 | pass | diff limited to the files listed; reserved files untouched |
| BASE-2 | pass | contract as in AC-19/D85; deviations listed in the notes |
| BASE-3 | pass | red runs quoted (E0609/E0599/E0432, 5 FAILED, mutation proof) |
| BASE-6 | fail (minor) | vi.toml:1 comment in Vietnamese |
| BASE-9 | pass | `UiLanguage::from_id` check; save refuses a file that does not parse, plus a read-back check |
| BASE-16 | pass | reuses write_atomic, toml_error_message, apply_settings |
| BASE-20 | pass | removed consts grep-clean (ADD_WORKSPACE etc. only in migrated files) |
| BASE-22 | pass | snake_case key, test file naming |
| BASE-23 | pass | /lang, reload, restart (Settings::load + pty run2), /set completion |
| BASE-25 | pass | guard.log exit 0 in the notes |
| BASE-32 | pass | D227 exception flagged and recorded in D85 |
| BASE-38 | pass | only ui/mod.rs rustfmt'd |
| COST-15 | pass | vi snapshots made once; no existing snapshot changed |
| SEC (symlink/file write) | pass | see the symlink note: same user, temp file and rename, refuses a broken file |

CHANGES_REQUESTED

## I1 re-check (fix round 1)
Scope: commit 2fb7918 on i1-task (`git show HEAD`). Only that round's diff was read; the merge commit 0449ccc was not reviewed. No suites run.

Files read: crates/vr-config/src/lib.rs, crates/vr-config/src/settings.rs, crates/vr-ide/src/commands/slash.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/mod.rs, crates/vr-ide/src/i18n/vi.toml, crates/vr-ide/src/i18n_tests.rs, crates/vr-ide/src/ui/tests/i18n_view_tests.rs — all read.

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| major: line-by-line scanner fails on wrapped calls | fixed | i18n_tests.rs `call_site_keys` scans the whole text after `strip_comments`; whitespace and newlines skipped after `(` and after the first-argument `,`; wrapped `app.tf(` and `i18n::tf(` cases in `the_scanner_reads_wrapped_calls_comments_and_bare_calls` |
| minor: bare `t(` not scanned | fixed (gap remains, see below) | `imports_bare_t` + bare patterns; free-call filter skips `x.t(`, `a::t(`, `format(`, `fn t(` |
| minor: trailing comment dropped / CRLF lost | fixed | settings.rs `trailing_comment` (quote-aware, escapes handled); `eol` detected; tests keep `# was en`, `#tight` and CRLF |
| minor: dangling symlink replaced | fixed | settings.rs `link_target`: canonicalize, else `read_link`, a relative target joined to the link's folder; test covers absolute and relative links |
| minor: doc comment misplaced | fixed | settings.rs:69 doc back on `TerminalPosition` |
| minor: Vietnamese comment in vi.toml | fixed | vi.toml:1 English |
| minor: `read_only_short` same as long | fixed | `[đọc]` |
| minor: English failure text in the vi notice | fixed | `SaveError` typed; slash.rs `save_error_text` uses `lang.err_*` keys (en + vi); only `{error}` (OS io text, program output) and `{detail}` (toml parser text) stay English, as AC-19 allows |

### Questions from the brief
- **Relative `read_link`:** correct. `dir.join(target)` is the path the OS itself resolves for a relative link, and `..` parts are handled by the OS when the file is opened, so the write lands exactly where the user's link points and nowhere else. Only one hop is followed, and only when `canonicalize` fails (dangling). For a dangling chain (link → link2 → missing), the rename replaces link2 with a regular file. That is the user's own link setup, in an edge case; no finding.
- **`i18n-scan: forwards` marker:** it blanks the whole line, so `app.t("x.missing") // i18n-scan: forwards` would hide a real missing key. Only a deliberate marker does that, and today it appears only on the three forwarders (app.rs:1209, app.rs:1214, i18n/mod.rs:121). The one in mod.rs is not needed, because mod.rs has no `use ...i18n::` import and so is not bare-scanned. Harmless. See minor 1.

### New findings (fix round)
[minor] crates/vr-ide/src/i18n_tests.rs `strip_comments` — any line can carry the forwards marker, so it can silence a real call
Scenario: a developer adds the marker to a line with `app.t("area.typo")`. The key is never checked and the screen shows `area.typo`.
Fix: assert that the marker appears only in an allowlist (`app.rs` ×2, `i18n/mod.rs`), or that a marked line holds no string-literal key.

[minor] crates/vr-ide/src/i18n_tests.rs `imports_bare_t` — some imports of `t` are not seen
Scenario: `#[cfg(test)]\nuse crate::i18n::t;` (the statement starts with `#[`), a `use` right after `{` inside a fn or `mod` (the segment starts with `fn f() {`), or `use crate::i18n::t as tr;`. Bare calls in such files are not scanned, so a missing key goes unreported. No such import exists today.
Fix: test each line for `use ...i18n::` with `t` or `tf` (trimmed, after removing a leading `pub`/attribute), not each `;` segment. Refuse `as` renames of `t`/`tf`.

Vietnamese, new keys: `err_broken` and `err_place` read naturally. `err_no_config_dir = "chưa biết thư mục cấu hình"` is understandable; "không xác định được thư mục cấu hình" would read more naturally (polish, the user decides). `err_unknown` is fine.

## Rule check I1
| Rule | Result | Evidence |
|---|---|---|
| AC-19 | pass | the scanner now handles rustfmt-wrapped calls; /lang error texts are in the catalog; English fallback unchanged |
| D55 | pass | vi only in catalog data; vi.toml comment English |
| D85 | pass | only the `language` line edited, with its comment, CRLF and symlink kept |
| BASE-3 | pass | notes: the new scanner test was red on the old scanner; the CRLF, comment and dangling-link tests were red before the fix |
| BASE-6 | pass | vi.toml:1 English |
| BASE-9 | pass | read-back check kept; typed `SaveError`; broken file still refused (test) |
| BASE-16 | pass | reuses write_atomic and toml_error_message; no duplicate helper |
| BASE-25 | pass | notes: guard as written, exit 0 |
| BASE-38 | pass | notes: no formatter run beyond the changed files |
| COST-15 | pass | no snapshot changed in this round |
| SEC (symlink/file write) | pass | `link_target` follows only the user's own link; temp file and rename; refuses a broken file |

APPROVED
