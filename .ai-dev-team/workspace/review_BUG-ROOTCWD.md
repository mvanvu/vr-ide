# Review BUG-ROOTCWD — the start folder survives take-backs (code + security)

Scope: commit 6001fbf on master (`git show 6001fbf`), main tree. Tools used: Read, Bash (git show / grep / ls only), Skill. No suites run.

## Findings

[major / security medium] crates/vr-ide/src/ai/roots.rs:680-685 (`decide`): `.claude` edits in the start folder are no longer put to the user once that folder was taken back, while the session still holds vr-ide's stale `Edit(//<start>/**)` allow (CWE-863)
Data path: workspace take-back of start folder X → `sync` writes `-X` + `@X` → hook `decide` → `revoked(f)` is false (`kept` via start folder) → `ask` looks only at `sets.current` (X is not in it) → `Silent` → claude's own rules → the allow rule `Edit(//X/**)` written at start (session not restarted yet).
Scenario: session started in X with X a root. The user takes X back (the worktree swap that caused this bug). `outdated` plans a restart, but only at the next idle point. Until then the model runs `Edit X/.claude/settings.json` (or `settings.local.json`, adding a hook or `Bash(*)` allow). Before this commit that was `Deny(REVOKED)`. Now it is `Silent`, so the stale allow pre-approves it with no prompt. That breaks the invariant "vr-ide never pre-approves files under .claude/" (`PROTECTED`, `allow_rules` doc). Uncertain: whether claude ≥2.1.295 adds its own prompt for `.claude` under an allow rule. vr-ide's design assumes it does not, which is why the hook asks.
Fix: compute `ask` over the kept folders: `sets.current.iter().chain(&sets.start_dir).any(|r| f.strip_prefix(r).is_ok_and(protected))`. Add to `the_start_folder_is_never_taken_back…` (variants with `x` taken back): Edit/Write `x/.claude/settings.json` → `Ask(PROTECTED)`; `x/.claude/worktrees/n/f` → `Silent`.

[low] crates/vr-ide/src/ai/roots.rs:871-875 (`pieces`): the glob narrowing stops catching globs that a program expands itself after a glued prefix
Judgement (a): the narrowing is right for what the shell expands. The shell globs only the whole word, and the whole word is still checked as a glob from every base. `x/../../y/b/*` folds to `/y/b` and is denied. `-C/y/b/*` is denied because its fixed folder is `/y/b`. `--file=/y/*` and `a:/y/*` are denied because `=` and `:` pieces stay expandable. `/y/{b,c}/f` and `~/y/*` are denied as whole words. What it opens: text after the first `/` that the program globs itself, for example `python3 -c "…glob.glob('/y/*/f')…"` or `-I/y/*` for a tool that expands it. Before: fixed `/y/`, any start → `y/b` below → `Deny`. Now: `/y/` is not revoked → `Silent`. The cost is small because the shell layer is already heuristic: command substitution beats it, and `rm -rf /y` (the parent of a taken-back root) passes today.
Fix (optional): keep the slash piece expandable when the prefix before the `/` is not a plain relative path. That means the word starts with `-`, or the prefix holds one of `'"(),;[`. `docs/*.md` and `.worktrees/*` stay narrowed; `-I/y/*` and `glob('/y/*` are refused again. Cost: a relative glob whose first name holds such a character gets the old over-refusal.

[low] crates/vr-ide/src/ai/roots.rs:622 + 1001-1011 (`Sets::of` → `forms_of`): the start folder is resolved again on every call, so swapping it for a link widens `kept` (CWE-59)
Scenario: the model replaces X (or a link-free component of its path) with a link to taken-back `/y/b`. The direct `ln -s /y/b X` is denied by the word check, so this needs an obfuscated command. From then on `resolve(X)` = `/y/b` is in `start_dir`, and the file tools (the strict layer) are `Silent` for all of `/y/b`. Current roots already have this property. The start folder makes it broader because it is never taken back.
Fix: in `for_session`, store `start_dir.canonicalize()` (drop it when that fails). In `Sets::of`, use only the lexical form of `start_dir` and do not resolve it again. A path under X written through a later-planted link then resolves outside X and stays refused.

[low — decision for leader/user] crates/vr-ide/src/ai/roots.rs:221 (`for_session`): the start folder is not filtered like a grantable root (D143)
Judgement (b): reachable when a session starts in `$HOME` (a workspace root of `$HOME`, or `new_tab_dir`'s home fallback) or in `/`. Every taken-back root below it is then kept for that session's lifetime, so "take back" does nothing for it. The OWN rule still protects vr-ide's state and config, and claude's account folders were never protected by the revoke rule.
Options:
- (a) Keep as is: matches D-WS2-34 word for word. Cost: D130's revoke promise does not hold for such sessions, and the user is not told.
- (b) Drop `start_dir` when it is `/` or `$HOME` (not the whole `grantable` test: "holds own folders" adds nothing while OWN still applies). Cost: a session started in `$HOME` is refused again under taken-back subfolders. That contradicts D-WS2-34 only in that case. One line plus a test.
- (c) Keep it, and show one notice at start when `grantable(start_dir)` is false. Cost: an i18n string and a notice test.
Recommendation: (b). Confirm with the user together with D-WS2-34's own-folder part (already confirm-on-return).

Not filed (existing before this commit, not changed by it): `rm -rf /y` with `/y/b` taken back passes (`shell_path` checks only paths at or below a revoked root, and a glob below it). `{/y/b,}/f` passes (`}` ends no glob and the brace word is read relative). `-C/y` glued is not added to `bases`, so `git -C/y rm -r b` passes. Worth its own task on the shell layer.

Checked with no finding: the start folder comes only from the `@` line that `start_run`/restart writes (`s.root`), never from the hook's `cwd` (`cwd` is only a base; tests cover cwd `y/b`). `parse` fails closed on two `@` lines, a relative `@`, an empty `@` and a missing file (`read_roots` → `None` → `BROKEN`). `render` drops a start folder holding a newline, which only makes the hook stricter. `update` keeps `start_dir` on every sync. OWN is checked independently of `kept`, both in `decide` and in `shell_path` (AC-2). The glob step skips only revoked forms inside kept folders, and every path form is checked separately, so `x/to_b`, `x/../y/b` and `rm to_b/f.txt` stay denied.

## Files read
- crates/vr-ide/src/ai/roots.rs — read (diff + hook side 440-1115, 255-440)
- crates/vr-ide/src/ai/mod.rs — read (diff; `start_run`, `start_at`, restart caller)
- crates/vr-ide/src/ai/roots_tests.rs — read (diff)
- crates/vr-ide/tests/hook_roots.rs — read (diff)
- crates/vr-config/src/settings.rs — read (diff)
- .ai-dev-team/capabilities.md — read (diff)
- .ai-dev-team/workspace/04_dev_BUG-ROOTCWD.md — read (developer notes, also in the commit)
- followed: commands/terminal.rs `new_tab_dir`, ai/picker.rs `FolderStep::build_in`

## Rule check BUG-ROOTCWD
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | `Sets::kept` (roots.rs:627) + both new lib tests and `the_real_hook_keeps_the_start_folder…`; variants with the start folder itself taken back |
| AC-2 | pass | OWN check not gated by `kept` (roots.rs:677, 778); `Deny(OWN)` tests for every edit tool, `echo >`, and real-binary Write |
| AC-3 | pass | path, link, `..`, `cd`, cwd and glob cases denied in lib and real binary; narrowing and start-link findings are `low` above |
| AC-4 | pass | hook_roots tests drive the real binary through the settings' own hook command; red logs present (red-int.log) |
| BASE-3 | pass | red-lib.log / red-int.log show FAILED on master code; mutations mut1/mut2 red |
| BASE-13 | pass | commit removes no file; no destructive git in notes |
| BASE-16 | pass | extends `Roots`/`Grant`/`RootsFile`/`Sets` and the existing harnesses; no parallel mechanism |
| BASE-20 | pass | roots.rs module doc (item 2-3 + D-WS2-34 paragraph), `ai_edit_all_workspaces` doc, capabilities line updated |
| USER-13 | pass | start folder chosen by `start_run` (the spawn cwd) and written by vr-ide; no model input. The `$HOME` case is left to a decision (finding 4) |
| USER-21 | pass | diff holds only synthetic temp paths; grep for user/host names in added lines: none |

CHANGES_REQUESTED

## Round 2

Scope: `git diff 6001fbf 9f1ca36` (one commit, 9f1ca36), rescoped by D-WS2-35, D-WS2-37 rev, D-WS2-38 and D-WS2-41 (no cargo: the code was checked by reading only). The user's access choices are taken as given. That includes the writable state folder with this session's own roots and settings files, so every rule below is a guard rail a determined session can lift, not a boundary. The findings are judged as guard-rail gaps against the module docs and README.

Round-0 findings: finding 1 (`.claude` in the start folder) fixed: the `.claude` check now runs on every writable folder (`Sets::write`). Finding 2 (glob narrowing) fixed: the shell model was replaced. Finding 3 (start-folder link) fixed: writable folders are recorded at first sight and compared lexically (`recorded`, `writable_of`, `Sets::of`). Finding 4 is moot under D-WS2-35.

### Findings

[major / security medium] crates/vr-ide/src/ai/roots.rs:810-823 (`glob_folder`), used at 756: a glob or brace word is judged only by its fixed folder, so a shell write can reach `.claude/` with no ask, vr-ide's config folder with no refusal, and (with braces) any path with no refusal. This breaks AC-4 and, for braces, AC-3. The docs do not admit it.
Scenario (start folder `x`, config `~/.config/vr-ide`):
- (a) `echo '{}' > .clau*/settings.json` or `rm -rf .c*` or `touch {.claude,y}/settings.json`. `glob_folder` cuts at the first glob character, so the checked path is `x/`. `protected("")` is false, so the answer is `Silent` and there is no ask. bash expands the redirection word or the argument, and the write lands under `x/.claude/`.
- (b) `rm {/home/u/.config/vr-ide/settings.toml,}` or `cp f {/etc/x,}`. The word does not start with `/`, so it is joined to the cwd as `x/{/home…,}`. The fixed folder is `x/`, writable, so the answer is `Silent`. Brace expansion gives the absolute path. The only escape `glob_folder` knows is `..` after a glob character.
- (c) With a start folder that holds `~/.config` (a session started in `$HOME`): `echo x > ~/.config/vr-id?/settings.toml` has fixed folder `~/.config/`. That is writable and not inside the config folder, so the answer is `Silent`.
- Docs: README says "Edits under a `.claude/` folder always ask" and "Writes into vr-ide's config folder are refused, also when it lies in a writable folder". Module doc item 4 only says "a glob stands for its fixed folder".
- Not tested: `a_glob_is_judged_by_the_folder_it_can_match_in` covers only `{a,../y}`.
Fix:
- (1) Expand braces in a write word before anything else. Keep it bounded and count the results against `SHELL_PATHS_MAX`. Each alternative then goes through the existing absolute/relative split, so `{/cfg/x,}` becomes `/cfg/x`.
- (2) For a word that still has glob characters, keep its fixed folder F and also check the first pattern component C after F:
  - `Deny(OWN)` when some config form `o` lies strictly below F and the glob C can match `o`'s next component under F. That is the round-0 `start` prefix test, or a minimal `fnmatch`.
  - `Ask(PROTECTED)` when C (or any later component) starts with `.` and can match `.claude`. Conservative and simple: any later component that starts with `.` or `[` and holds a glob character.
- Add tests for (a), (b) and (c) through `check_shell` and one through the real binary.
- Cost: about 60 lines. False refusals only for globs whose first component could match `.claude` or the config folder's name.
- If not fixed, README and module doc must say that a glob or brace word is judged by its fixed folder only, so `.claude` and the config folder inside a glob are not seen.

[low] crates/vr-ide/src/ai/roots.rs:641-659 (`Sets::write`) + 1249-1268 (`ln`): a hard link turns a write in a writable folder into a write to a config or `.claude` file (CWE-62)
Scenario: `ln ~/.config/vr-ide/settings.toml x/s` (no `-s`). Only the last argument, `x/s`, is checked: `Silent`. Then `Edit x/s` or `echo … >> x/s` writes the config file's inode. No form names the config folder. The same works for `ln x/.claude/settings.json x/s` followed by an Edit with no ask. It needs one filesystem, which holds for `~/.config` against the home-folder roots and the state folder.
Fix: for an `ln` without `-s`/`--symbolic`, treat every source as a write target, so the config gets `Deny(OWN)` and `.claude` gets an ask. Or in `Sets::write`, refuse an existing regular file with `nlink > 1` whose other names cannot be seen. The first is cheaper and exact.

[low] crates/vr-ide/src/ai/roots.rs:1033-1041 and 1432-1446: two common ways to hand a script to a shell are not read, and the docs do not name them
Scenario:
- `bash <<< 'rm ~/.config/vr-ide/settings.toml'`: the here-string word is skipped as `Redir::In`, and `stdin_shell` reads only `<<` bodies.
- `bash -c -- 'rm …'`: the word after `-c` is `--`, so the script read is `--`.
- `echo 'rm …' | sh`: documented only as "from command output".
Fix: when a shell reads stdin, read a `<<<` word as a script, and skip one `--` after `-c`. In module doc item 4 and README, name a pipe into a shell as not seen.

[low] crates/vr-ide/src/ai/roots.rs:524 (`parse`): a roots file written by an older vr-ide that is still running loses its `%` lines, so its sessions cannot write their own auto-clear hand-off file
Scenario: the user installs the new binary while an old vr-ide keeps running. The old process writes `=<state>` plus `%<handoff>`, `%<state>/accounts`, `%<state>/team/snap`. The new hook reads `=<state>` as a no-write folder and drops `%`. An auto-clear hand-off Write gets `Deny(OWN)`, and the hand-off times out ("No hand-off within 15 minutes"). The docs call this "stricter", but it breaks a feature, and the sessions never restart because `sync` restarts only on a broken file.
Fix: read old `%` lines as writable (`b'%' => r.writable.push(path)`). That is exactly what they meant before (parts exempt from the own-folder refusal). It is never wider than the older rules. Add the case to the old-file parse test.

[minor] docs (crates/vr-ide/src/ai/roots.rs:38-52, README.md "Workspace access"): the list of programs whose writes are seen is a closed table, but both texts read as open-ended ("commands that change files (`rm`, …, …)")
Scenario: `gzip/xz/bzip2/zstd <file>` (replaces the file), `patch`, `git rm/mv/checkout/restore/apply`, `split`, `zip`, `7z`, `rename` and `awk -i inplace` are not seen. Neither text says so. README also does not say that the state folder holds each session's own roots and settings files, which is the accepted reason all of this is a guard rail.
Fix: write "only the programs vr-ide knows: …; any other program's writes are not seen". Add one README sentence on the state-folder consequence (D-WS2-37 rev).

[minor] .ai-dev-team/capabilities.md (commit 9f1ca36): the commit carries three other tasks' capability lines for code that is not on master
Scenario: the lines for FU-AUTOSW (`switch::reachable`), BUG-ACCSW (`ai::history::holds`) and BUG-MONIDLE (`orch::mon_run::{Leader…}`) were committed with this task. `git grep` at 9f1ca36 finds no `enum Leader` in mon_run.rs and no `reachable` in switch.rs, so the index names functions that do not exist (BASE-1, BASE-16).
Fix: drop those three hunks from this task's commit, or let the leader confirm they land in the same batch.

Compile by reading (D-WS2-41, no cargo). roots.rs was read in full; no error was found.
- `Decision` (no longer `Copy`) is moved only in `return refused`, and the tests compare with `*want` inside `assert_eq!` (borrowed) or `.clone()`.
- `w == "-"` with `w: &String` goes through `&A == &B`.
- The `&String` → `as_str()` calls are fine.
- `here_body`'s `if strip { &str } else { &line }` is coerced by `CoerceMany`.
- The `&mut out.writes` borrow ends before `read_command(.., out)` on every path (NLL).
- Constant array lengths match (11/12/20/36/9/6/10).
- `Option::is_none_or` needs Rust 1.82; edition 2024 already needs 1.85.
- hook_roots `granted()` has four arguments at all three call sites, and the imports are used.
- roots_tests.rs was spot-checked (imports used, helpers), not read line by line. Still to run at the gate.

Checked with no finding:
- Every form of an edit path must lie in a recorded writable folder (`..`, links, a link-then-`..`), and the config folder is resolved on every call.
- Edit and shell calls fail closed: missing or linked roots file, a link loop, a relative write with no cwd, the path cap.
- Reads are `Silent` even with no roots file (D-WS2-38).
- Redirection forms (`>`, `>>`, `>|`, `&>`, `&>>`, `<>`, `>&file`, fd digits, glued `x>/p`).
- `$(…)` and backquotes split into their own simple commands.
- Keywords, wrappers, `\rm` and `/bin/rm` are handled.
- `cd`, `pushd`, `-C` and `--directory` add bases.
- `sync` restarts only on a broken file. The i18n texts match it.
- New-format files are refused by an older hook (`>` → `BROKEN`: fail closed).

### Files read (round 2)
- crates/vr-ide/src/ai/roots.rs — read (whole file at 9f1ca36)
- crates/vr-ide/src/ai/mod.rs, ai/restart.rs, i18n/en.toml, i18n/vi.toml, vr-config/src/settings.rs, vr-config/defaults/settings.toml, README.md — read (diff)
- .ai-dev-team/capabilities.md — read (diff)
- crates/vr-ide/src/ai/roots_tests.rs — read in part (head, helpers, imports; greps for removed items)
- crates/vr-ide/tests/hook_roots.rs — read in part (imports, `granted`, `Grant` literals, the glob test)
- crates/vr-ide/src/ai/usage.rs — callee read (`prepare_channel` roots file part)
- .ai-dev-team/workspace/04_dev_BUG-ROOTCWD.md `## Round 2`, decisions D-WS2-35/37 rev/38/41 — read

### Rule check BUG-ROOTCWD (round 2)
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | no taken-back state: `-` ignored, `outdated`/`granted`/revoked removed, `sync` restarts only on a broken file |
| AC-2 | pass | `writable_of` = start folder + current roots (recorded forms); `Sets::write` requires every form under one |
| AC-3 | fail | file tools: pass (`Outside` names the state folder, reads `Silent`). Shell: a brace word with an absolute alternative is judged by the cwd (finding 1b), and this is not in the documented limits |
| AC-4 | fail | a glob or brace word reaches `.claude/` without an ask and, with a start folder holding it, the config folder without a refusal (finding 1a/1c); hard link (finding 2) |
| AC-5 | pass (written, not run) | hook_roots drives the real binary through the settings' hook command for writes, state, config and globs; no brace/`.claude`-glob case |
| BASE-3 | n-o | red is planned by mutation at the gate (D-WS2-41); nothing run |
| BASE-13 | pass | no file deleted outside the task's own rewritten code |
| BASE-16 | pass | take-back code removed, harnesses reused. Capabilities line updated, but it carries three other tasks' lines (minor finding) |
| BASE-20 | pass | module doc, settings doc, defaults comment, README and restart doc updated; honesty gaps filed as findings 1, 3 and 5 |
| USER-13 | pass | the write table and start folder come from code; no model input |
| USER-21 | pass | added lines hold only synthetic paths; grep for user/host names: none |

CHANGES_REQUESTED

## Round 3

Scope: `git show e687800` (round-2 fixes). Read only; no cargo (D-WS2-41). The first append was refused by this session's installed hook, which is the old code and read the text as a glob into a taken-back root. This file was then written with the Write tool, not through another shell route.

### Round-2 findings
- 1 (glob/brace into `.claude` / config / outside): fixed. `braces` runs before `~` and the absolute/relative split, so `{/cfg/x,}` becomes `/cfg/x`. `glob_split` plus `Sets::glob_write` refuse a pattern that can reach a config form below the fixed folder and ask for one that can match `.claude`. The dot rule and `dotglob` in the command text are handled. All the cases I gave are in `every_path_a_shell_word_can_expand_to_is_judged` and the real-binary test.
- 2 (hard link): fixed for `ln` / `link`. Not covered: `cp -l` (see below).
- 3 (`<<<`, `-c --`): fixed. Similar forms still missed (see below).
- 4 (old `%` lines): fixed. `%` parts are writable, and an own folder holding one is dropped from `own`, so the old state `=` goes and the config `=` stays. The test covers hand-off Silent, another hand-off Outside, config `Deny(OWN)`.
- 5 (docs): fixed. Module doc item 4 and README now name the closed table, braces/globs, hard links, here-strings, the pipe-into-shell limit and the guard-rail consequence.
- 6: left to the leader, as agreed.

### Findings

[major] crates/vr-ide/src/ai/roots.rs:805-810 + 883 (`glob_split` on the joined path): glob or brace characters in the session's own folder name make every relative shell write be refused (AC-2)
Scenario: the start folder (or a root, or a `cd` target) is `/w/app[v2]` (any of `[ * ? {` in a folder name). `echo x > out.txt`, `mkdir d`, `rm f`, `git commit` and `git checkout -- f` (both write `.`) are all affected. Each path is `/w/app[v2]/…`, and `glob_split` cuts at the `[` of the folder name, so the fixed folder is `/w/`. That folder is not writable, so the answer is `Outside`, and the model is told to write in the state folder instead. Bash never globs the working folder, and a quoted absolute path (`> "/w/app[v2]/f"`) is not globbed either. So in such a folder the session cannot write through the shell at all, and the Edit tools still can. Introduced in round 2 (`glob_folder` had the same cut; I missed it then).
Fix:
- (1) Split the word before joining. Run `glob_split` on the word text `t` itself. For a relative `t`, join each base with `t`'s fixed part and keep `t`'s pattern parts, so the base's characters stay literal.
- (2) Recommended: let the lexer record which bytes were quoted or escaped. Glob or brace characters that were quoted are then literal: no `braces`, no `glob_split`. That makes `"/w/app[v2]/f"` plain.
- Add a test: a writable folder named `p[1]` plus `{a}`, with `echo x > f`, `git commit`, and a quoted absolute path, all expected `Silent`.

[low, uncertain] crates/vr-ide/src/ai/roots.rs:791, 1211, 883-906: shell options that are not written in the command are not seen
Scenario: whether this is reachable depends on whether claude's Bash tool runs with the user's shell options (its shell snapshot) or with zsh. I have not seen that.
- `dotglob` set in the user's shell: `rm -rf *` reaches `.claude` with no ask.
- `extglob` `rm -rf .cl@(aude)` or `.!(x)`: the lexer ends the word at `(`, so the hook sees the plain word `.cl@` and gives no ask.
- `globstar` `x/**/settings.toml`: `**` is matched against one component only, so a config folder two levels below a writable folder is not reached.
- zsh `.(claude|x)`: the same `(` split.
Fix:
- In `tokens`, keep `(` … `)` in the word when it directly follows a word character or one of `@ ! + ? *` (bash would otherwise reject the line, except for `f()`). Let a component holding such a group match anything.
- Make a `**` component span any number of components.
- Optionally, assume `dotglob` whenever a `.claude` entry or a config form actually exists right below the fixed folder (one `symlink_metadata` call). That avoids asking on every `rm build/*`.

[low] crates/vr-ide/src/ai/roots.rs:1488 (COPIES_TO arm): `cp -l` / `cp --link` / `cp -al` makes a hard link, but its sources are not counted as written
Scenario: `cp -l ~/.config/vr-ide/settings.toml x/s` followed by `echo … >> x/s` reproduces round-2 finding 2. The same works for a `.claude` file with no ask.
Fix: treat `cp` with `--link` or a cluster holding `l` like a non-symbolic `ln`, and add one test row.

[low] crates/vr-ide/src/ai/roots.rs:1709-1721: a few more ways to hand a script to a shell
Scenario:
- `bash -c -e 'rm …'` and `bash -c -o pipefail 'rm …'`: bash takes the first non-option word as the script, but the hook reads `-e` or `-o`.
- `bash /dev/stdin <<< 'rm …'`, `bash - <<< …`, `. /dev/stdin <<< …`: `plain(args)` is not empty, so the here-string is not read.
Fix:
- Script = the first word after the `-c` cluster that is not an option. Skip the values of `-o` and `+o`, and one `--`.
- Treat `-`, `/dev/stdin`, `/dev/fd/0` and `/proc/self/fd/0` as "reads stdin", and add `.` and `source` with those operands.

[minor] README.md "Workspace access" + roots.rs module doc item 4: the remaining limit named in the notes (a plain write to a folder that holds the config folder, such as `rm -rf ~/.config` or `mv ~/.config ~/x`, then write, then move back) is not in either text
Judgement: acceptable as a guard-rail limit, given D-WS2-37 rev. It is reachable only when a writable folder holds the config folder, which means a start folder of `$HOME` or `~/.config` (roots that hold it are not grantable). The same session can rewrite its own roots file anyway.
A narrower rule is cheap, about 15 lines and one test, and worth adding:
- Return `Deny(OWN)` when a config form lies strictly below the target of a removing, moving or permission program. That covers `rm`, `rmdir`, `shred`, `rename`, `mv` (sources and target), `chmod`/`chown`/`chgrp`/`chattr`/`setfacl` and `remove-item`/`move-item`/`rename-item`.
- Keep creates (`cp f ~/`, `touch`, `mkdir`) and recursive copy or extract into an ancestor as documented limits, because refusing them would also refuse `cp f ~/`.
Either way, name the limit in both texts.

Checked with no finding:
- `braces` behaves like bash: nesting, an unclosed `{`, `${…}` and `\{` skipped, a group with no top-level comma left literal (`{{a,b}}` becomes `{a} {b}`), sequences turned into `*`. Quoting differences only make the hook stricter, because the lexer removes quotes and the hook then expands or globs text that bash would keep literal.
- The cap returns `Deny(BROKEN)` past 20 000 words. A pathological word (deep nesting or 1 MB of `{`) can only run into the 5 s watchdog or overflow the stack, and both refuse (`onFailure: "block"`, enforced by the version gate).
- The glob matcher's dot rule (`[.]`, `?`, `*` do not match a leading `.`; `.`, `\.` and `.[c]` do), `!`/`^`, ranges, `[]x]`, named classes and the linear star backtrack are all correct.
- `~` and `$HOME` are expanded after braces (`~{/.config,}`). A glob in the middle of a path is handled: a literal `.claude` after a glob asks. `..` after a glob gives `/`, which is outside.
- `ln -s`/`-sf`/`--symbolic` are told apart from `ln`/`ln -f`. `--sym` is taken as a hard link, which only makes the hook stricter.
- Old files: `%` is read only from vr-ide's own file, and `=<config>` is kept.

Compile by reading (no cargo): no error found in the changed code.
- In `glob_write`, the `_ if …` guard arm moves nothing; `d` is moved only in returning arms. `fits`/`reaches` have annotated slice parameters (higher-ranked); `OsStr::as_bytes` resolves through `OsStrExt`; `is_none_or` needs 1.82.
- `braces` slices only at ASCII `{ , }`.
- `*c != b"."` and `w == b".."` compile as `&[u8]` against `&[u8; N]`. `end == "--"` compiles as `&String == &str`.
- `CHANGES_ARGS` length is 44.
- `Redir::Str` is never matched exhaustively.
- The new tests' imports (`braces`, `glob_match`) and expectations match the code. I traced the four `[]x]`, named-class, `{a,b}`×15 and old-`%` cases by hand.

### Files read (round 3)
- crates/vr-ide/src/ai/roots.rs — read (the whole diff of e687800)
- crates/vr-ide/src/ai/roots_tests.rs — read (diff)
- crates/vr-ide/tests/hook_roots.rs — read (diff)
- README.md — read (diff)
- .ai-dev-team/capabilities.md — read (diff)
- .ai-dev-team/workspace/04_dev_BUG-ROOTCWD.md `## Round 2 fixes` — read

### Rule check BUG-ROOTCWD (round 3)
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | unchanged since round 2 (no taken-back state) |
| AC-2 | fail | relative shell writes inside a writable folder whose path holds `[ * ? {` are refused (major finding) |
| AC-3 | pass | braces made absolute, hard links, here-strings and `-c --` are refused; reads stay `Silent`; remaining shell limits are documented |
| AC-4 | pass | config via brace or glob gets `Deny(OWN)`; `.claude` via glob, brace or hard link gets `Ask`. Low gaps: shell options not in the text (uncertain), `cp -l` |
| AC-5 | pass (written, not run) | hook_roots `a_glob_is_judged_by_every_path_it_can_match` drives the real binary |
| BASE-3 | n-o | red by mutations M6–M10 at the gate (D-WS2-41) |
| BASE-13 | pass | nothing deleted outside the task's code |
| BASE-16 | pass | changes stay in `roots.rs` / `Sets`; no parallel checker |
| BASE-20 | pass | module doc and README updated; the ancestor-of-config limit is still to be named (minor) |
| USER-13 | pass | every decision is made in code (tables, matcher); no model input |
| USER-21 | pass | added lines hold only synthetic paths |

CHANGES_REQUESTED

## Round 4 (fresh reviewer)

Scope: `git diff 6001fbf 60cbb6d -- crates README.md` (9f1ca36, e687800, 60cbb6d); roots.rs read in full at 60cbb6d, tests read in the 60cbb6d diff plus helpers. Read only; no cargo (D-WS2-41). Tools: Read, Bash (git / grep / cp to scratch), Write, Skill. Severity bar from the leader: only a blocker or major blocks.

### Round-3 findings
- 1 (glob characters in the folder's own name, AC-2): fixed. Quoted and escaped `SPECIAL` characters become stand-ins, the working folder and `$HOME` are marked before joining, `glob_split` unmarks the folder plain and the pattern escaped; a command carrying a stand-in is refused.
- 2 (shell options): fixed (dotglob always for the config folder, `**` via `reach`, extglob groups, `claude_below`). 3 (`cp -l`): fixed. 4 (`-c` options, stdin operands): fixed. 5 + D-WS2-46: fixed (`REMOVES`, Plain `removing` check, README bullets).

### Findings (none blocks)

[low] crates/vr-ide/src/ai/roots.rs:1297-1316 (`tokens`, `(` group arm): a subshell glued to a keyword is swallowed into one word. Regression of 60cbb6d (e687800 always split at `(`).
Scenario: `if(rm -rf ~/.config/vr-ide);then :;fi` (also `while(…)`, `then(…)`, `do(…)`, `else(…)`, `time(…)`; `!(…)` uncertain, it depends on extglob) → word `if(rm -rf …)`, program `vr-ide)` → Silent; bash runs the `rm` in the subshell → AC-4 config refusal bypassed.
Fix: keep the group only when `lx.cur` is not one of `KEYWORDS` and a non-keyword word already precedes it in the same simple command (an extglob group is never the command word). Add the `if(` and `then(` rows as `Deny(OWN)`.

[low] roots.rs:823 + 1163-1183 (`literal_path`, `unmark`, `has_marks`): stand-ins in folder names are not handled, and the command check is wider than needed.
- `has_marks` guards the command only. A working folder (or `$HOME`, `TMPDIR`) holding U+E000–U+E07F is unmarked into ASCII: a folder named with two U+E02E is checked as `..`, so the checked path differs from the real one. A wider grant needs an unseen writer to make that folder first, so the gain is nil.
- `has_marks(cmd)` refuses any shell command with such a character, reads included (D-WS2-38), e.g. Nerd Font Pomicons U+E000–U+E00A.
- A non-UTF-8 working folder refuses every shell write (`BROKEN`).
Fix: move the stand-ins to plane-16 private use (U+10FF00 + c) and refuse a working folder or home that holds one (`BROKEN`); or let `unmark` turn back only `MARK + c` for `c` in `SPECIAL`.

[low] roots.rs:915-918 (`expand`): `~user/…` (and any `~` word when `HOME` is unset or not UTF-8) stays relative and is judged under the working folder.
Scenario: `echo x > ~<me>/.config/vr-ide/settings.toml` → `cwd/~<me>/…` → Silent; bash writes the config file. The Edit tools refuse `~user` (`absolute` → `None`). Present since round 2, not in the docs.
Fix: a write word that still starts with `~` after `expand` → `Deny(BROKEN)`.

[low] roots.rs:1267-1285 (`"` arm): `$(…)` and backquotes inside double quotes are not read as commands.
Scenario: `x="$(rm -rf ~/.config/vr-ide)"` → one assignment word → Silent. Present before this task. Module doc and README name "command output" but not this.
Fix: in the `"` arm, read an unescaped `$(` … `)` or a backquote pair as a nested script (`read_command`, depth + 1); or name it under "Not seen".

[low] roots.rs:1891-1921 (SHELLS arm): `bash -c -O extglob 'rm …'` takes `extglob` as the script (`-O`/`+O` values are not skipped there, while the stdin branch skips them). `bash +x <<< 'rm …'` does not count as reading stdin, because `plain` treats `+x` as an operand.
Fix: skip `-O`/`+O` with their value like `-o`; in the stdin branch, treat words starting with `+` as options.

[low] roots.rs:1844-1848, 1859-1864 (`find`): D-WS2-46 misses `find ~ -delete`, `find ~ -name .config -exec rm -rf {} +` (`inner.removes` is dropped, the starts go to `writes`) and `rsync --delete … ~/`. Reachable only when a start folder holds the config folder.
Fix: put the starts into `removes` for `-delete` or an inner `REMOVES` program, and carry `inner.removes`.

[low, leader decision] roots.rs:1659-1661 (`REMOVES` takes every `mv` word): `mv ~/Downloads/f.pdf .` or `mv f ~/` in a session started in `$HOME` is refused with the "own settings folder" text. `mv` cannot replace a non-empty folder, so its destination adds no protection.
Fix: for `mv` / `move-item`, put only the sources into `removes` (not the last plain word, the `-t` value or `-Destination`). The test row `mv x .config` would then move to Silent.

[low] roots.rs:1050 (`glob_match`): `pat.contains(&b'(')` also counts an escaped (quoted) `\(`.
Scenario: `rm "report (1)"*` asks in any folder, with or without a `.claude` folder. With the config folder below, it is refused.
Fix: look for an unescaped `(` (skip `\x` pairs).

[minor] README.md "Workspace access" + roots.rs module doc item 4: the notes' "Remaining limits (README and module doc)" are not in either text: an unquoted absolute path through a folder whose name holds glob characters is judged as a glob (refused as outside), and a `cd` target with a glob followed by `..` is judged as `/`.
Fix: one sentence in each.

[minor] crates/vr-ide/tests/hook_roots.rs:871-917: the folder-name rows run with home writable (`+home`). Under M12 (cwd not marked), `home/app[v2]…/out.txt` splits at `[` to the writable `home/`, so the rows stay green. The real-binary test does not prove AC-2 for such folders, contrary to the notes' M12 line. The lib test does.
Fix: run the folder-name rows with a roots file listing only `w`, or put `w` under a parent that is not writable.

Compile by reading: no error found.
- `Decision` is moved only in returning arms (`glob_write` Plain arm, `shell` `Some(refused)`); tests compare `*want` inside `assert_eq!`.
- `parts: Option<&Vec<Vec<u8>>>` is Copy inside `reaches`/`claude`; `p == b"**"` and `ps[i] == b"**"` have impls.
- `reads_stdin(f)` with `f: &&String` derefs; the SHELLS closure returns `Option<&String>` on every path.
- `out.removes` beside `w = &mut out.writes` is a disjoint field borrow.
- The `'('` guard arm precedes the separator arm.
- Array lengths match (REMOVES 21, CHANGES_ARGS 44, KEYWORDS 11, WRAPPERS 12, WRAPPER_VALUES 20).
- `granted()` has four arguments at all call sites; `Some(&config)` coerces to `Option<&Path>`.
- Test imports match the `super` items; every roots.rs fn is used.
- Counts: roots_tests 36, hook_roots 12, as the notes say.

Checked with no finding:
- `braces`: bash rules; the cap returns `false` → `BROKEN`; a stand-in before `{` is never `$`/`\`.
- `glob_split` slices only at ASCII `/`; stand-ins have no ASCII bytes.
- `reach` DP is correct for `**` and for "at, in or holding".
- The `REMOVES` table is a subset of `CHANGES_ARGS`.
- Nested scripts (`-c`, `eval`, here-strings) and here-doc delimiters are unmarked before re-lexing; here-doc bodies come raw from the command, which has no stand-ins.
- Old files: `@` and `%` are writable, `-` is ignored, an own folder holding a `%` part is dropped, the config `=` is kept.
- M11, M13, M14, M15 and M16 turn the named rows red as claimed; M12 turns only the lib test red (finding above).

### Files read (round 4)
- crates/vr-ide/src/ai/roots.rs — read (whole file at 60cbb6d)
- crates/vr-ide/src/ai/roots_tests.rs — read (60cbb6d diff, helpers, imports)
- crates/vr-ide/tests/hook_roots.rs — read (60cbb6d diff, `hook`, `granted`)
- README.md — read (Workspace access section diff)
- crates/vr-ide/src/ai/mod.rs, ai/restart.rs, i18n en/vi, vr-config settings.rs / defaults — skipped (unchanged since round 3 review, which read them)
- 04_dev_BUG-ROOTCWD.md, earlier rounds of this file, decisions D-WS2-35/37/37 rev/38/46 — read

### Rule check BUG-ROOTCWD (round 4)
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | no taken-back state: `-` ignored in `parse`, `sync` restarts only on a broken file |
| AC-2 | pass | start folder + current roots recorded (`writable_of`); working folder marked (`literal_path`), so `app[v2]{x,y}*` writes Silent (`a_folder_with_glob_characters…`); real-binary proof weak (minor) |
| AC-3 | pass | outside writes `Outside(state)`; reads Silent; remaining shell gaps are low and documented as a guard rail (README last bullets, D-WS2-38) |
| AC-4 | pass | config `Deny(OWN)` via path, glob, brace, hard link, D-WS2-46 parents; `.claude` asks; low gaps: `if(`, `~user`, `"$(…)"`, `find -delete` |
| AC-5 | pass (written, not run) | hook_roots drives the real binary for config parents, globs, start folder |
| BASE-3 | n-o | red by mutations M1–M16 at the gate; by reading M11, M13–M16 redden the named tests, M12 only the lib test |
| BASE-13 | pass | `git diff --diff-filter=DR 6001fbf 60cbb6d`: no file deleted or renamed |
| BASE-16 | pass | one checker in `roots.rs` (`Sets`, `writes_of`), harnesses reused |
| BASE-20 | pass | module doc item 4 and README name quoting, shell options, D-WS2-46 and its limit; two stricter limits missing (minor) |
| USER-13 | pass | every decision in code (tables, matcher, lexer); no model input |
| USER-21 | pass | added lines hold no user or host names (grep: 0) |

APPROVED
