# FU-HOOKLOW Round-4 lows of BUG-ROOTCWD (roots.rs hook)
Task: fix; side be. Source: review_BUG-ROOTCWD.md `## Round 4 (fresh reviewer)` items 1–8 + 2 minors; decisions D-WS2-35/37/38/46/48. No cargo (D-WS2-41): nothing compiled or run by this agent; every test below runs at the gate.

## Progress
- read review round 4; copies of roots.rs, roots_tests.rs, hook_roots.rs, README.md in qa-artifacts/FU-HOOKLOW/ (BASE-51)
- read roots.rs (whole), roots_tests.rs shell tests, hook_roots.rs folder-name test, README Workspace access; plan: lexer group_here + quoted substitutions, expand -> Option with ~user/~+, plane-16 MARK + cwd/HOME/TMPDIR check, shell_operand, find/rsync removes, move_sources, glob_match escaped paren
- code: roots.rs edits for items 1-8 done, rustfmt applied
- tests: roots_tests (2 new tests, 3 changed), hook_roots (folder-name test split by roots file, new rows); README + module doc limits
- re-read every changed function for types (list under Self-review); `rustfmt --edition 2024 --check` on roots.rs (+ its roots_tests.rs module) and hook_roots.rs: clean

## Files changed
- crates/vr-ide/src/ai/roots.rs — lexer, `expand`, `user_home` (new), `literal_path` (now a fn), `shell`, `writes_of` (mv / rsync / find / shells), `shell_operand` + `move_sources` (new), `glob_match`, `SPECIAL`/`MARK`, module doc item 4
- crates/vr-ide/src/ai/roots_tests.rs — tests (below)
- crates/vr-ide/tests/hook_roots.rs — `the_real_hook_takes_a_folder_name_literally_and_guards_the_config_parents`
- README.md — Workspace access section only (shell bullet, config-parent bullet, new "Stricter than bash" bullet)
Diff vs the copies (changed lines): roots.rs 409, roots_tests.rs 139, hook_roots.rs 79, README.md 27.

## Per item (change; red→green by mutation, run at the gate)
1. [item 1, AC-1] `(` glued to a keyword. `Lexer::group_here`: a `(` after word text is a glob group only when the word is a program's argument (a non-keyword, non-assignment word precedes it in the same simple command) or a redirection's target; in a command word's place (`if(`, `then(`, `else(`, `while(`, `until … do(`, `time(`, `!(`, `f() {`) it is a separator, so the subshell's commands are read. Red: M17 `group_here` returns `glued` only → the `if(…)`, `then(…)`, `else(…)`, `while(…)`, `do(…)`, `time(…)`, `!(…)`, `if !(…)`, `f() {…}` rows of `keywords_tildes_and_quoted_substitutions_hide_no_write` give Silent instead of Deny(OWN). Kept green: `rm -rf .config/@(vr-ide|x)`, `echo x > .config/vr-id@(e|x)/…` (OWN), `rm -rf !(src)` (Ask), `rm -rf .cl@(aude)` (existing).
2. [item 3, AC-1] `~user`. `expand` now returns `Option`: `~`/`~/…` → home, `~+` → working folder, `~user` → `user_home` (libc `getpwnam_r`, growing buffer up to 1 MiB; no entry or no absolute home → `None`), `~-` → `None`; `$HOME`/`$PWD` present without a usable value → `None`; `None` → `Deny(BROKEN)` (writes and `cd` targets). `~` added to `SPECIAL`, so a quoted or escaped `~` is literal (bash does not expand it). Red: M18 `user =>` arm returns `Some(w)` → `~root` row (want = the same path spelled out: Outside, or BROKEN when /root cannot be looked into) and the two `~no-such-user…` rows go Silent; `"-" => return None` removed → `~-/f.txt` row goes Silent.
3. [item 4, AC-1] `$(…)` / backquotes inside double quotes. The `"` arm hands an unescaped `$(` (to its matching `)`, across nested parens, quotes, backslashes: `substitution`) and a backquote pair (with `\$ \` \\` unescaped) to `Lexer::scripts`; `read_command` reads each at depth + 1 (`NEST_MAX`). The word text is unchanged (marked). Red: M19 drop both `lx.scripts.push(inner)` → `x="$(rm …)"`, `echo "a \`rm …\` b"`, nested `"$(echo "$(rm …)")"`, `"$(cat ')' "("; rm …)"` rows go Silent; outside rows `x="$(rm {b}/f.txt)"`, `echo "\`rm {b}/f.txt\`"` go Silent.
4. [item 5, AC-1] `bash -c -O opt`, `bash +x <<<`. New `shell_operand`: options start with `-` or `+`; `-o +o -O +O --rcfile --init-file` take the next word; `--` ends options. Used for the `-c` script and the stdin test. Red: M20a drop `-O`/`+O` from the list → `bash -c -O extglob '…'`, `-c +O`, `bash +O extglob <<<` rows go Silent; M20b only `-` starts an option → `bash +x <<< '…'` goes Silent. Green kept: `bash run.sh -O extglob <<< 'rm /x'` Silent, all round-3 `-c -e`, `-c -o pipefail`, `-ce`, `-`, `/dev/stdin`, `-s` rows.
5. [item 6, AC-1] `find -delete` / `-exec rm` / `-execdir`, `rsync --delete*`. `find`: `-delete` or an `-exec/-execdir/-ok/-okdir` program with removes puts the start folders (`.` when none) into `removes`; the inner command's own removes are carried (without `{}` words). `rsync`: `--del` or `--delete*` puts the destination into `removes`; rsync/scp no longer read `-t` as a target folder (`rsync -at` = keep times; it made the source the destination). Red: M21a `removes` never set in `find` → the six `find` OWN rows of `find_rsync_and_mv_remove_what_they_remove` and real-binary `find ~ -name x -delete` turn Silent/exit 0; M21b drop the rsync `removes` line → the three rsync OWN rows and real-binary `rsync -a --delete out/ ~/` turn Silent; M21c restore `-t` for rsync → `rsync -at --del src/ .` turns Silent. Green kept: `find build -delete`, `-exec ls`, `-exec touch`, `rsync -a src/ .`, `rsync -at src/ .`.
6. [item 8, AC-1] escaped `\(`. `glob_match` looks for an unescaped `(` only (skips `\x` pairs). Red: M22 back to `pat.contains(&b'(')` → glob rows `("\\(*", ".claude", true, false)` and shell row `rm "report (1)"*` (Silent next to a `.claude`) fail.
7. [item 2, AC-2] stand-ins. `MARK = 0x10_0000` (plane-16 private use; icon fonts use the BMP area and plane 15). `literal_path` (now a fn) returns `None` for a folder holding a stand-in, so such a working folder → `Deny(BROKEN)`; `HOME` or `TMPDIR` holding one → `Deny(BROKEN)`; both checks run only when the command writes (reads pass, D-WS2-38). A command holding a stand-in is still refused before parsing (a nested script is unmarked before it is read, so one could become a quote that hides a write); plane-16 characters are not typed in practice. Red: M23a `MARK = 0xE000` → `echo x > \u{E02A}` row (now Silent) is refused; M23b `literal_path` without the `has_marks` filter → `echo x > f.txt` in `a/\u{10002E}\u{10002E}` gives Outside (checked as `a/..`) instead of BROKEN; M23c drop `env_marked` → real-binary marked-HOME row exits 0.
8. [item 7, AC-2, D-WS2-48] `mv` by its sources. `move_sources`: the non-option words without the destination (the last word, or the value of `-t` / `-ft` / `--target-directory` / `-Destination`; `-tDIR` glued has no following value), for `mv`, `move-item`, `mi`, `move`; `writes` unchanged (destination still checked for outside / own). Row `mv x .config` moved from OWN to Silent. Red: M24 removes = all plain words again → `mv f.txt .`, `mv -t . f.txt`, `mv -t. f.txt`, `Move-Item -Path f.txt -Destination .`, `mv x .config` (Silent rows) and real-binary `mv out.txt ~/` are refused. Green kept: `mv .config x`, `mv -t x .config`, `mv -ft x .config`, `Move-Item -Destination x -Path .config` (OWN).
9. [minors, AC-3] README "Workspace access" and module doc item 4 now state both limits (unquoted absolute path through a folder with glob characters is judged as a glob; a relative path with `..` after a `cd` to a glob is judged as `/`), plus items 1–8. The real-binary test `the_real_hook_takes_a_folder_name_literally_and_guards_the_config_parents` now runs its folder-name rows with a roots file that lists only `w` (`w.roots`) and the D-WS2-46 rows with `w` + home (`home.roots`). Red: M12 (`literal_path` → `p.to_str().map(PathBuf::from)`, no marking) → `echo x > out.txt` is split at `[` to `home/`, which is not writable in `w.roots` → exit 2 → the test fails (before: green under M12, `+home`).

## Tests for the gate (to run at the gate; none run by this agent, D-WS2-41)
- roots_tests `keywords_tildes_and_quoted_substitutions_hide_no_write` (new): items 1, 3, 4, 5, 8 — OWN rows (keyword subshells, `~+`, quoted `$(…)`/backquotes, extglob arguments), outside rows (quoted substitutions, `-c -O`, `-c +O`, `-O … -c`, `+x <<<`, `+O <<<`, `--rcfile <<<`), `~root` = spelled-out path, BROKEN rows (`~unknown`, `cd ~unknown`, `~-`), Silent rows (`~+/out.txt`, quoted/escaped `~`, `"$(date)"`, `"\`date\`"`, `rm "report (1)"*`, `bash run.sh -O extglob <<<`), Ask `!(src)`.
- roots_tests `find_rsync_and_mv_remove_what_they_remove` (new): items 6, 7 — OWN and Silent rows above.
- roots_tests `a_folder_with_glob_characters_in_its_name_is_written_as_any_other` (changed): BMP / plane-15 icon characters Silent; plane-16 in the command BROKEN; plane-16 in the working folder BROKEN for a write, Silent for `ls`.
- roots_tests `shell_options_hard_link_copies_scripts_and_config_parents` (changed): `mv x .config` moved to Silent (D-WS2-48).
- roots_tests `braces_and_globs_expand_as_bash_does` (changed): rows `@(x)`, `r\(1\)*`, `\(*`.
- hook_roots `the_real_hook_takes_a_folder_name_literally_and_guards_the_config_parents` (changed): two roots files; new Silent rows `mv out.txt ~/`, `find ~/x -delete`; new exit-2 rows `find ~ -name x -delete`, `rsync -a --delete out/ ~/`; HOME = `h\u{10002A}` → exit 2 with the BROKEN reason.
- Counts: roots_tests 38 `#[test]` (was 36), hook_roots 12.
Mutations M12, M17–M24 above: copy the final roots.rs to qa-artifacts/FU-HOOKLOW/roots.rs.final, mutate, run items 1–2, `cp` back, `cmp` (BASE-51).
Commands (each `( cd /home/vu-dev/DEV/vr-ide && $TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FU-HOOKLOW/target … )`):
1. `cargo test -p vr-ide --lib -- roots`
2. `cargo test -p vr-ide --test hook_roots`
3. related (COST-10: files naming roots.rs items — ai_switch_tests, remote_ai_tests, app_workspace, usage; no signature of theirs changed, so 1–2 hold the changed behaviour): `cargo test -p vr-ide --lib -- a_switch_carries_the_workspace_grant remote_ai_sessions_get_no_workspace_grant`
4. guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
5. mapped guard: `cargo test -p vr-ide --test remote_guard`
Watch points (written without a compiler): `user_home` uses `libc::getpwnam_r` (libc is already a vr-ide dependency; three `unsafe` blocks with SAFETY comments); `expand` now returns `Option<String>` (both callers use `let … else`); `tokens` returns a triple (one caller); hook_roots closures take `as_path()` / `as_str()`.

## Commands run + result (trimmed)
- `rustfmt --edition 2024 crates/vr-ide/src/ai/roots.rs crates/vr-ide/tests/hook_roots.rs` (formats roots_tests.rs as roots.rs's module) → then `--check` → `fmt-ok`
- `diff` against the copies → changed lines: roots.rs 409, roots_tests.rs 139, hook_roots.rs 79, README.md 27
- `grep -c '#\[test\]'` → roots_tests.rs 38, hook_roots.rs 12
- `awk 'length > 100'` on the three .rs files → only roots.rs:350 (unchanged line)
- No cargo command (D-WS2-41).

## Self-review (COST-31; security checklist items 1, 2, 6)
- Fail closed kept: every new "cannot tell" path is `Deny(BROKEN)` (unknown user, `~-`, missing home/PWD for a variable, stand-in in folder/home/TMPDIR, passwd buffer over 1 MiB, NSS hang → watchdog).
- Each change is stricter than before except three intended ones: BMP/plane-15 private-use characters pass (item 2), an escaped `\(` is literal (item 8, bash semantics), `mv` destinations leave the D-WS2-46 check (D-WS2-48; destinations are still checked as writes for outside / own).
- `mv dir ~/.config` can still create the config folder when it does not exist; it is the same class as the documented create/copy-into-parent limit (`cp -r d ~/.config`), so no new gap.
- Re-read for types: `expand` `?` on `Option<&str>`/`Option<PathBuf>` inside `fn -> Option<String>`; `literal_path(&user_home(user)?)?.to_str()?.to_string()` owns its result before the temporary drops; `getpwnam_r(*const c_char, &mut passwd, *mut c_char, usize, &mut *mut passwd)`; `CStr::from_ptr(pwd.pw_dir)` (`*mut` → `*const` coercion); `substitution` takes `&mut Peekable<Chars>` and `out.extend(Option<char>)`; the `"`-arm guard `chars.peek() == Some(&'(')` ends before `chars.next()`; `group_here` takes `&self` in the `'('` guard; `writes_of`: `out.removes` beside `w = &mut out.writes` is a disjoint field borrow (as in round 3), `all` moved only in the first `dest` branch; `(changes, removes) = (true, true)` as an arm expression; `move_sources` returns `Vec<&String>` (`.into_iter().cloned()`); tests: `matches!(want, Decision::Outside(_) | Decision::Deny(BROKEN))` does not move `want`, `super::user_home` is reachable from the child test module.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a user's home from the passwd database | capabilities.md, `grep -rn "getpwnam\|getpwuid\|/etc/passwd\|pw_dir" crates` | vr-server `hello::parse_passwd` reads /etc/passwd text by uid (other crate, misses NSS users); used libc `getpwnam_r` (libc already in vr-ide's Cargo.toml) as the brief allows |
| first non-option word of a shell | roots.rs `plain`, the `-c` loop | the round-3 `-c` loop became `shell_operand`, now used for both the script and the stdin test |
| literal folder text | roots.rs `literal_path` closure | made a fn, reused by `expand` for `~user` |

## Deviations from the plan (with reason)
- rsync/scp no longer read `-t` as a target folder: needed for item 6, else `rsync -at --delete src/ ~/` takes `src/` as the destination (it was also a plain outside-write miss before).
- `bash --rcfile` / `--init-file` values skipped in `shell_operand` (same rule as `-O`, item 5).

## Out-of-scope issues noticed (not changed)
- An unquoted here-document body runs `$(…)` / backquotes (`cat <<EOF > f` + `$(rm …)`); bodies are read only when fed to a shell.
- `rsync --remove-source-files` deletes source files; rsync sources are not counted as written. rsync options with a value placed after the operands (`rsync a/ b/ --exclude x`) shift the destination; `--backup-dir`, `--temp-dir`, `--log-file` writes are not seen.

## Rule compliance
unverified: tree not compiled (D-WS2-41: build only at the batch gate); every `pass` naming a test means "written, to run at the gate".

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to roots.rs, roots_tests.rs, tests/hook_roots.rs and README's Workspace access section (brief's file list) |
| BASE-2 | pass | roots-file format, `Decision`, public API unchanged; only shell-command reading changed |
| BASE-3 | pass | red plan by mutations M12, M17–M24 (per item above), run at the gate |
| BASE-4 | pass | no pass claimed for any run: all runs marked for the gate |
| BASE-5 | pass | no heavy command run; the gate runs them via run-heavy.sh |
| BASE-6 | pass | comments English, "why" only, no bug history |
| BASE-9 | pass | fail closed on every new unknown (Self-review) |
| BASE-11 | pass | no checkout/restore/stash/reset |
| BASE-16 | pass | `## Reuse` table; no new module, helpers inside roots.rs |
| BASE-19 | pass | `## Progress` lines |
| BASE-20 | pass | module doc item 4 and README name items 1–8 and the two limits (AC-3) |
| BASE-22 | pass | test names in the files' sentence style; doc comments name the round/item like neighbours |
| BASE-23 | pass | every shell tool via `check_shell` (Bash, PowerShell, Monitor) and the real binary (hook_roots) |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard written exactly as given (gate item 4) |
| BASE-32 | pass | D-WS2-38 (reads pass: plane-16 folder `ls` Silent, checks only when writing), D-WS2-46 (find/rsync), D-WS2-48 (mv sources) applied |
| BASE-34 | pass | no guard or permission refusal met; nothing worked around |
| BASE-38 | pass | `rustfmt --edition 2024` on roots.rs (+ module roots_tests.rs) and hook_roots.rs only |
| BASE-43 | pass | one checker (`decide` → `shell`) serves every local claude session's Bash/PowerShell/Monitor call |
| BASE-51 | pass | originals copied to qa-artifacts/FU-HOOKLOW/ before editing; mutation protocol for the gate |
| BASE-54 | pass | scratch only in qa-artifacts/FU-HOOKLOW |
| COST-1 | pass | no heavy command run here |
| COST-3 | pass | no sleep/pgrep polling |
| COST-8 | pass | edits with the Edit tool, all edits per file in few passes; no python heredocs |
| COST-9 | pass | nothing started, nothing left running |
| COST-10 | pass | related set listed (gate item 3) |
| COST-13 | pass | copies only in qa-artifacts/FU-HOOKLOW |
| COST-16 | pass | notes kept current for a hand-over |
| COST-26 | pass | gate list holds related tests and the mapped guard only |
| COST-31 | pass | `## Self-review` above |
| COST-37 | pass | gate commands use CARGO_TARGET_DIR=qa-artifacts/FU-HOOKLOW/target |
| AC-1 | pass | items 1, 3, 4, 5, 6, 8: `keywords_tildes_and_quoted_substitutions_hide_no_write`, `find_rsync_and_mv_remove_what_they_remove`, `braces_and_globs_expand_as_bash_does` rows, hook_roots `find ~ -name x -delete` / `rsync -a --delete out/ ~/` |
| AC-2 | pass | items 2, 7: `a_folder_with_glob_characters_in_its_name_is_written_as_any_other` (icons pass, plane-16 refused in command and working folder), hook_roots marked HOME; `find_rsync_and_mv_remove_what_they_remove` + `mv x .config` Silent + hook_roots `mv out.txt ~/` |
| AC-3 | pass | README "Stricter than bash" bullet and module doc item 4 sentence; hook_roots folder-name rows on `w.roots` (only `w` writable), red under M12 |
n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change; libc already a dependency) · BASE-10, BASE-14, BASE-15 (no test, background task or process run, D-WS2-41) · BASE-12 (no other repository) · BASE-13 (no file deleted) · BASE-18 (no sub-agents) · BASE-21 (no secrets in output) · BASE-26 (no history rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no outside system or browser) · BASE-31 (no container) · BASE-33 (no other system's state relied on; tests use temp folders and the passwd entry of root only) · BASE-35 (no user rule beyond the brief's) · BASE-36 (no app-scope change) · BASE-37 (no running-app replay without a build; gate) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-44 (no fake adapter) · BASE-45 (AC text from the brief) · BASE-46, BASE-48 (no runtime evidence claimed) · BASE-47 (no computed/displayed value) · BASE-49 (no installed program probed) · BASE-50 (developer, not verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value) · BASE-55 (no screens) · COST-2, COST-21, COST-24 (qc roles) · COST-4, COST-18 (no full suite) · COST-5 (no browser/server) · COST-6 (no audit/screens) · COST-7 (no API/DOM reads) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI/deploy) · COST-15, COST-17 (no goldens) · COST-19, COST-20 (no qc check set) · COST-23 (no long verification run) · COST-25 (no load) · COST-28 (no flake seen) · COST-30 (reviewer rule) · COST-38 (batch gate by D-WS2-41; tests listed under `## Tests for the gate`) · COST-39 (wrapper not run)

DONE FU-HOOKLOW
