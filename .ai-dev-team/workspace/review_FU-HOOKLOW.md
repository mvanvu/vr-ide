# Review FU-HOOKLOW — round-4 lows of BUG-ROOTCWD (code + security)

Scope: commit d9359b8 only (`git show d9359b8`); other uncommitted changes in the tree (FT-RMTEAM) ignored. Read only; no cargo (D-WS2-41). Tools: Read, Bash (git show / grep), Write, Skill. Severity bar: only a blocker or major blocks.

## Round-4 items
- 1 (`if(…)`): fixed. `Lexer::group_here` keeps a group only for an argument (a non-keyword, non-assignment word earlier in the simple command) or a redirection target. `if(`, `then(`, `else(`, `do(`, `time(`, `!(`, `if !(` and `f()` are now separators, so the subshell is read; `.config/@(vr-ide|x)`, `> …/vr-id@(e|x)/…` and `rm -rf !(src)` stay globs.
- 2 (stand-ins): fixed. `MARK = 0x10_0000`; `has_marks(cmd)` still refuses a command holding one before parsing (JSON `\u` escapes decode first, so they are caught too). The working folder (`literal_path` → `None`), `HOME` and `TMPDIR` (`env_marked`) and a `~user` home are refused when they hold one, only when the command writes (D-WS2-38). BMP and plane-15 icons pass.
- 3 (`~user`): fixed. `getpwnam_r` with a zeroed `passwd`, a 16 KiB buffer growing ×4 while under 1 MiB (16 K → 64 K → 256 K → 1 M, then `None`), `found` null → `None`, `pw_dir` read before `buf` drops. An unknown user, `~-`, or no usable home gives `None` → `BROKEN`. `/root` unreadable: `user_home` gives `/root`, then `resolve` hits EACCES → `BROKEN`; the test accepts `Outside | BROKEN`. A quoted `~` is a stand-in now (bash does not expand it).
- 4 (`"$(…)"`, backquotes): fixed. `substitution` follows nested parentheses, quotes and backslashes; escaped `\$(` and `` \` `` are not substitutions; an unterminated one is read to the end (read, not hidden); each one is read at depth + 1.
- 5 (`-c -O`, `+x`): fixed via `shell_operand`, used for both the `-c` script and the stdin test.
- 6 (find / rsync): fixed. `-delete` or an inner removing program puts the starts (`.` when there are none) into `removes`, and the inner removes are carried without `{}`. `rsync --del*` puts its destination into `removes`. Dropping `-t` for rsync/scp is right: rsync `-t` is `--times`, and before this `rsync -at src/ dst/` took `src/` as the destination.
- 7 (mv, D-WS2-48): fixed. `move_sources` agrees with `values` on `-t`, `-ft`, `-tDIR`, `--target-directory=` and `-Destination`; the destination stays in `writes`, so it is still checked for outside and own.
- 8 (`\(`): fixed (escape-aware scan).
- Minors: README and module doc now name both stricter limits. The real-binary folder-name rows run on `w.roots` (only `w` writable), so M12 now fails them.

## Findings (none blocks)

[low] crates/vr-ide/src/ai/roots.rs:1574-1578 (also `sh -c` and `eval`): past `NEST_MAX` a nested script is skipped, not refused, which fails open.
Scenario: five nested quoted substitutions, `"$(echo "$(echo "$(echo "$(echo "$(rm -rf ~/.config/vr-ide)")")")")"`. The fifth level is lexed at depth 4, where `depth < NEST_MAX` is false → Silent. The same holds for five `sh -c` levels. The pattern existed before, but this commit adds a form that is easy to stack.
Fix: when a script would be read at `depth >= NEST_MAX`, set a flag in `Parsed` and have `shell` answer `Deny(BROKEN)`.

[low] roots.rs:1395-1400 (`"` arm), and unquoted `$((`, which already behaved this way: arithmetic `$((…))` is read as a command.
Scenario: `echo "$((n > 5))"` gives a write to `5` under the working folder. That is Silent in a writable folder, but a false `Outside` after a `cd` to a folder that is not writable.
Fix: when `$(` is followed by `(`, skip to the matching `))` without reading a script.

[low] roots.rs:1489-1545 (`substitution`): a `case` pattern's `)` inside `$(…)` closes the substitution early.
Scenario: `"$(case a in a) rm -rf ~/.config/vr-ide;; esac)"`. The rest after the pattern's `)` is kept as quoted text → Silent.
Fix: count `case … in` / `esac`, or refuse (`BROKEN`) a substitution that holds `case`.

[low, leader cost] roots.rs:2064-2075 (`find` removes, D-WS2-46): in a session whose working folder holds the config folder (started in `$HOME`), `find . -name '*.pyc' -delete` and `find . -exec chmod 644 {} +` are refused. This is the intended D-WS2-46 reach, at a cost the decision did not name.
Option: when every `-name` / `-path` filter cannot match a component of the config folder's path (`glob_match`), leave the starts out of `removes`.

[low, recorded from the notes, out of scope] These are not in README's "Not seen":
- an unquoted here-document body runs `$(…)` and backquotes (`cat <<EOF > f`);
- `rsync --remove-source-files`;
- rsync options with a value placed after the operands;
- `--backup-dir`, `--temp-dir` and `--log-file`.
Fix: one README phrase, or read unquoted here-document bodies for substitutions as the `"` arm does.

Compile by reading: no error found.
- `getpwnam_r` arguments match libc's Linux signature, and `libc` is already a vr-ide dependency (`libc = "0.2.191"`). `&mut pwd` and `&mut found` coerce to raw pointers, and `CStr::from_ptr` takes the `*mut` as `*const`.
- `expand` uses `?` inside `-> Option<String>`; the temporary from `literal_path(..)?` lives through `.to_str()?.to_string()`.
- `chars.peek()` in the `"`-arm guard does not clash with the `d` scrutinee; `out.extend(chars.next())` uses `Extend<char>` from an `Option`; the let-chain in `substitution` needs edition 2024, which the crate uses.
- `(changes, removes) = (true, true)` works as an arm expression; `all` is moved only in the `install` branch; `out.removes` beside `w` is a disjoint field borrow.
- `shell_operand` returns `Option<&String>` borrowed from `args`; `tokens`' triple has one caller.
- Tests: `matches!(want, Decision::Outside(_) | Decision::Deny(BROKEN))` does not move `want`; `super::user_home` is visible to the child module; the `roots_file` / `quiet` closures borrow only.

Mutations, by reading: M17–M24 and M12 turn the named rows red as the notes say. For example, M21c (rsync `-t` back) turns `rsync -at --del src/ .` Silent, and M23b checks `a/\u{10002E}\u{10002E}` as `a/..` → `Outside` instead of `BROKEN`.

## Files read
- crates/vr-ide/src/ai/roots.rs — read (d9359b8 diff, plus the surrounding `shell`, lexer and `writes_of` at d9359b8)
- crates/vr-ide/src/ai/roots_tests.rs — read (d9359b8 diff)
- crates/vr-ide/tests/hook_roots.rs — read (d9359b8 diff)
- README.md — read (d9359b8 diff)
- .ai-dev-team/workspace/04_dev_FU-HOOKLOW.md — read (also in the commit)
- crates/vr-ide/Cargo.toml (`libc` line), decisions.md D-WS2-48 — followed

## Rule check FU-HOOKLOW
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | items 1, 3, 4, 5, 6, 8: `keywords_tildes_and_quoted_substitutions_hide_no_write`, `find_rsync_and_mv_remove_what_they_remove`, glob rows; real-binary `find ~ -name x -delete` / `rsync -a --delete out/ ~/` exit 2. Low gaps: nesting cap, `case` in `$(…)` |
| AC-2 | pass | plane-16 stand-ins refused in command, working folder, HOME, TMPDIR (writes only; `ls` Silent); icons Silent; `mv` by sources (D-WS2-48): `mv f.txt .`, real-binary `mv out.txt ~/` Silent, `mv -t x .config` Deny |
| AC-3 | pass | README "Stricter than bash" bullet + module doc item 4; folder-name rows on `w.roots` fail under M12 |
| BASE-3 | n-o | red by mutations M12, M17–M24 at the gate (D-WS2-41); by reading each turns its named rows red |
| BASE-13 | pass | d9359b8 deletes or renames no file |
| BASE-16 | pass | `shell_operand` replaces the round-3 `-c` loop and serves both uses; `literal_path` closure made a fn and reused; `user_home` new (vr-server's `parse_passwd` is another crate and misses NSS users) |
| BASE-20 | pass | module doc item 4 and README name items 1–8, the plane-16 range and both stricter limits; out-of-scope gaps not yet listed (low) |
| USER-13 | pass | every answer comes from code (lexer, passwd lookup, tables); no model input |
| USER-21 | pass | added lines hold no user or host names (grep: 0); README example uses `/home/me` |

APPROVED
