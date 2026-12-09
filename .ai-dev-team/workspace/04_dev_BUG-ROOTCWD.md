# BUG-ROOTCWD the workspace-grant hook refuses a path under the session's own start folder

## Progress
- read: crates/vr-ide/src/ai/roots.rs, roots_tests.rs, tests/hook_roots.rs, ai/mod.rs start_run, app_workspace.rs (nested-root rule), decisions D130–D143, D-WS2-34.
- red: lib test a_session_keeps_its_start_folder… FAILED (Read wt/f.txt: Deny(REVOKED) vs Silent); see qa-artifacts/BUG-ROOTCWD/red-lib.log
- red: hook_roots a_glob_in_a_live_root… FAILED (`ls .worktrees/*` with x current: exit 2 REVOKED); see qa-artifacts/BUG-ROOTCWD/red-int.log. (This session's own hook refused an `echo` of that same text while writing this line: live repro.)
- code: roots.rs (start folder in Grant/Roots/RootsFile/roots file `@` line, Sets::kept, glob branch, pieces), ai/mod.rs (for_session gets the start folder), settings.rs doc.
- tests added; green: lib `roots` 62 passed, hook_roots 11 passed.
- red proof by mutation (copy → mutate → run → cp back → cmp): mut1 (start folder dropped from Sets::kept) and mut2 (slash-split piece expandable again) both red; restored, cmp clean.
- guard: fmt --check + clippy -D warnings exit 0.
- remote_guard + related set: see Commands.

## Root cause
Why this session's agents were refused under their own start folder (`/home/vu-dev/DEV/vr-ide`):
1. The hook had no notion of the session's start folder. It knew only the window's root list as code last wrote it into the roots file (`+` current, `-` taken back). The workspace refuses nested roots (D-WS2-2, `App::finish_add` / `add_root`): a worktree `X/.worktrees/w` can be a root only while `X` is not. So once the user swapped the project folder for its worktree in the explorer (or took `X` back), the roots file had `X` and/or the worktree as taken back with `X` not current, and `Sets::revoked` denied every path under them although the session runs in `X` (its argv still says `--add-dir=/home/vu-dev/DEV/vr-ide`: `ps` of this session's claude). Reproduced at App level by `a_session_keeps_its_start_folder_after_roots_under_it_are_taken_back` (red on master: `Read <a>/.worktrees/w/f.txt` → Deny(REVOKED)).
2. Even with `X` current again, the shell branch refused: `shell_path`'s glob step denied any glob whose fixed folder holds a taken-back root without checking whether that root lies inside a current root; and `pieces` also turns every relative word with a slash into "the text after its first `/`" (`docs/*.md` → `/*.md`, fixed folder `/`), so any relative glob in any command was refused as soon as any root had been taken back. Live in this session: `grep … .ai-dev-team/workspace/*.md` and an `echo` holding `.worktrees/*` were both refused with the REVOKED text. Reproduced by `a_glob_in_a_live_root_is_not_refused_for_a_taken_back_folder_below_it` (red on master: exit 2).
The roots file itself was not read (brief: never touch a running session's roots file); the explanation above is from code, the session's argv and the live refusals.

## Fix (decided in code, USER-13)
- `start_run` passes the folder it spawns claude in (`root`, the process cwd) to `roots::for_session(app, tool, start_dir)`; `Grant.start_dir` → `RootsFile.start_dir` → roots file line `@<path>` (rendered on create and on every `sync` rewrite; a restart passes `s.root` again). The hook reads it only from the roots file, never from the hook input's `cwd`, so a later `cd` cannot widen it. Header stays `vr-ide-roots 1`: a file without `@` (written before) parses as no start folder; two `@` lines or a relative one do not parse (fail closed).
- `Sets::kept(f)` = in a current root or in the start folder (each as written, `..` folded and resolved); `revoked(f)` = not kept and in a taken-back root. Every form of a path is checked, so a link or `..` from the start folder into a taken-back root outside it stays denied (AC-3).
- Own folders (AC-2): the `OWN` check is independent of `kept`, so writes into vr-ide's state/config folder stay refused inside the start folder.
- Shell glob step: considers only taken-back roots that are not kept; and the text after a word's first `/` is checked as a fixed path only, not expanded as a glob (no shell expands it on its own; the whole word is still checked as a glob from every base). `-C/y/b/*` still names `/y/b` and is denied.

## Files changed
- crates/vr-ide/src/ai/roots.rs — module doc (D-WS2-34 paragraph, items 2–3), `Roots.start_dir`, `Grant.start_dir`, `for_session(app, tool, start_dir)`, `RootsFile.start_dir`, `render`/`parse` `@` line, `Sets::{start_dir, kept}`, `shell`/`shell_path` glob flag, `pieces` → `(text, expandable)`.
- crates/vr-ide/src/ai/mod.rs — `start_run` passes `root` to `for_session` (+ comment).
- crates/vr-config/src/settings.rs — `ai_edit_all_workspaces` doc names the start-folder exception.
- crates/vr-ide/src/ai/roots_tests.rs — `session_roots` helper takes the start folder; round-trip/damaged-file cases for `@`; restart keeps the start folder; new tests `a_session_keeps_its_start_folder_after_roots_under_it_are_taken_back`, `the_start_folder_is_never_taken_back_but_its_own_folders_and_the_rest_are`.
- crates/vr-ide/tests/hook_roots.rs — `Grant` literals get `start_dir: None`; new tests `a_glob_in_a_live_root_is_not_refused_for_a_taken_back_folder_below_it`, `the_real_hook_keeps_the_start_folder_after_a_worktree_below_it_is_taken_back`.
- .ai-dev-team/capabilities.md — workspace-grant line: new `for_session` signature and `start_dir`.

## Tests added (what each proves)
- `roots::tests::a_session_keeps_its_start_folder_after_roots_under_it_are_taken_back` (App level, the real sequence): start in `a`, take `a` back, add `a/.worktrees/w`, take it back, add+remove `c` → every file tool and Bash/PowerShell/Monitor on `w/f.txt`, `a/f.txt`, a new file and `w` itself Silent; relative glob and `cd` inside `a` Silent; `c` refused by path, by `cd`, as cwd and through a link `a/to_c` (AC-1, AC-3, AC-4).
- `roots::tests::the_start_folder_is_never_taken_back_but_its_own_folders_and_the_rest_are` (decision level, 6 variants: start folder current / no root / beside another root, each with and without the start folder itself taken back): AC-1 file + shell tools; AC-2 vr-ide state folder inside the start folder → Deny(OWN) for every edit tool and `echo >`; AC-3 `y/b` via path, link, `..`, glob, `cd`, cwd, relative Read with cwd `y/b` → Deny(REVOKED); a file without a start folder keeps today's refusal.
- `hook_roots::the_real_hook_keeps_the_start_folder_after_a_worktree_below_it_is_taken_back` (real binary through the settings' own hook command, files made by `prepare_claude_granted`, two sequences: start folder a root then taken back; worktree a root then taken back): AC-4 Edit + Bash on `x/.worktrees/a/f.txt` exit 0; `y/b` Edit/rm/cwd exit 2 REVOKED; Write into `x/state` exit 2 "own state".
- `hook_roots::a_glob_in_a_live_root_is_not_refused_for_a_taken_back_folder_below_it`: relative and absolute globs in a live root exit 0; `rm -rf y/*` reaching taken-back `y/b` exit 2.

## Commands run + result (trimmed; full logs in $TEAM_WS/qa-artifacts/BUG-ROOTCWD/)
All from the main tree via `( cd /home/vu-dev/DEV/vr-ide && $TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-ROOTCWD/target … )`.
- red (master code, new test): `cargo test -p vr-ide --lib -- roots::tests::a_session_keeps_its_start_folder` → `test result: FAILED. 0 passed; 1 failed` — `left: Deny("vr-ide: this folder was removed from the workspace…") right: Silent` (red-lib.log)
- red (master code, new test): `cargo test -p vr-ide --test hook_roots -- a_glob_in_a_live_root` → `FAILED. 0 passed; 1 failed` — `ls .worktrees/*: … status 512 … stderr: "vr-ide: this folder was removed from the workspace…"` (red-int.log)
- green: `cargo test -p vr-ide --lib -- roots` → `test result: ok. 62 passed; 0 failed; 0 ignored; 0 measured; 3192 filtered out; finished in 2.55s` (green-lib.log)
- green: `cargo test -p vr-ide --test hook_roots` → `test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 5.01s` (green-int.log)
- mutation 1 (`Sets::kept` without the start folder): lib `-- start_folder` → `FAILED. 1 passed; 2 failed` (both new lib tests); hook_roots `-- start_folder` → `FAILED. 0 passed; 1 failed` (`left: (2, "", "vr-ide: this folder was removed…")`). Restored: `cp roots.rs.orig` + `cmp` → `restored` (mut1.log, mut1b.log)
- mutation 2 (slash-split piece expandable again): `--no-fail-fast … -- start_folder a_glob_in_a_live_root` → lib `FAILED. 1 passed; 2 failed`, hook_roots `FAILED. 1 passed; 1 failed` (`a_glob_in_a_live_root…`). Restored, `cmp` clean (mut2.log)
- guard (as written): `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → exit 0, `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 9.74s`, 0 warning/error lines (guard.log)
- formatter: `rustfmt --edition 2024` on the five changed .rs files only.
- guard map: `cargo test -p vr-ide --test remote_guard` → `test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 688.70s` (remote_guard.log)
- related set (test files naming roots / for_session, COST-10): `cargo test -p vr-ide --lib -- place_audit a_switch_carries_the_workspace_grant team_start_native_leader_gets_config_allow_and_env remote_ai_sessions_get_no_workspace_grant` → `test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 3229 filtered out; finished in 1.44s` (related.log)

## Self-review (COST-31)
Checked the diff against `ai-dev-team:code-review-checklist` / security checklist item 2 (access control):
- Every form of a path is checked separately, so `kept` cannot be reached through a link or `..` out of the start folder (tests: `x/to_b/f.txt`, `x/../y/b/f.txt`, `rm to_b/f.txt`).
- The start folder comes only from the 0600 roots file vr-ide writes (in vr-ide's state folder, itself write-protected by the OWN rule); the hook input's `cwd` never feeds it (test: cwd `y/b` still refused).
- Old roots files (no `@`) keep today's behaviour; malformed `@` lines fail closed (`a_damaged_roots_file_is_not_read`).
- Own-folder writes are checked before/independently of `kept` (AC-2 tests in both layers).
- Open: a start folder of `$HOME` or `/` keeps every taken-back root below it (see Deviations); a gate there is a product decision.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| where the hook learns the start folder | capabilities.md (workspace grant line), roots.rs | extended the existing roots file (`@` line), `Grant`, `RootsFile`, `Sets` — no parallel mechanism (BASE-16) |
| App-level session harness | roots_tests.rs `Env`, `hook_file`, `hook` | reused |
| real-binary harness | tests/hook_roots.rs `Session`, `call`, `sh`, `silent`, `denied` | reused |

(Round 0 rule table: replaced by the one at the end of Round 2.)

## Deviations from the plan (with reason)
- The glob narrowing in `pieces` (text after a word's first `/` is no longer expanded as a glob) goes beyond "start folder" but is needed for AC-1 "shell commands alike": without it any relative glob in the start folder (`ls docs/*.md`) is refused whenever any root outside it was ever taken back (the `/*.md` piece's fixed folder `/` holds every taken-back root). The fixed part of that piece is still checked (`-C/y/b/*` denied); only "a wildcard after a flag prefix reaching a taken-back root below its fixed folder" is no longer refused, which no shell expands. Reviewer: please judge this narrowing explicitly.
- The start folder is not filtered by `grantable` (D143: `$HOME` / a folder holding vr-ide's folders). D-WS2-34 says "always"; the start folder is no grant (no `--add-dir`, no allow rule), it only keeps the hook from refusing as taken back, and the OWN rule still applies inside it. A session started in `$HOME` therefore keeps every taken-back root under `$HOME` — flagged as an open question for the leader (confirm-on-return with D-WS2-34's own-folder part).

## Out-of-scope issues noticed
- `/proc/<pid>/cmdline` of this session's claude shows `--add-dir=/home/vu-dev/DEV/vr-ide` (with `=`), while master's `start_args` writes two words; the installed binary (`~/.cargo/bin/vr-ide`, built 09:41) or claude itself rewrites it. Not investigated.
- The running session keeps refusing until vr-ide is rebuilt/reinstalled and the session restarted: the installed hook binary is the old code.

## Round 1 (stopped: scope change)
Started on top of 6001fbf for review findings 1–3 (review_BUG-ROOTCWD.md). The leader stopped the round after the red run. The user dropped the taken-back/revoke concept: the start folder and every listed workspace root get full write. Nothing was reverted.

Changed since 6001fbf (`git diff --stat -- crates/`: 1 file, +92):
- crates/vr-ide/src/ai/roots_tests.rs, tests only, no product code changed:
  - helper `start_folder_taken_back()`: start folder `x`, with `x` and `y/b` taken back and no current root.
  - `dot_claude_in_a_taken_back_start_folder_asks_before_an_edit` (finding 1)
  - `a_glob_glued_to_a_prefix_still_reaches_a_taken_back_root` (finding 2: `cc -I<y>/*` and Python `glob('<y>/*/f.txt')` denied; `ls docs/*.md`, `ls sub/*` and `grep --include=docs/*.md` silent)
  - `a_start_folder_swapped_for_a_link_does_not_carry_its_target_along` (finding 3)
- Compiled and run, red as intended (`$TEAM_WS/qa-artifacts/BUG-ROOTCWD/r1-red.log`): `cargo test -p vr-ide --lib -- dot_claude_in_a_taken_back a_glob_glued_to_a_prefix a_start_folder_swapped` gave `test result: FAILED. 0 passed; 3 failed`:
  - dot_claude: `left: Silent right: Ask(PROTECTED)` at roots_tests.rs:1851
  - glued glob: `left: Silent right: Deny(REVOKED)` at :1874
  - link swap: `left: Silent right: Deny(REVOKED)` at :1902
- Not done: no fix in roots.rs. Under the new scope these three tests encode the old revoke model. The next task should delete them or rewrite them: finding 1's `.claude` ask may still matter.
- Fix ideas I had planned, for reference only: (1) compute `ask` over `current` chained with `start_dir`; (2) keep the slash-split piece expandable unless the text between the last `=`/`:` and the first `/` is a plain name (alphanumeric or `._-+`, no leading `-`); (3) record the start folder at start as both its folded and its canonical form (up to two `@` lines), and use them lexically only in `Sets::of`.
- Nothing left running: the background run blwo14v88 finished.

Round 1 ended: scope change (D-WS2-35).

## Round 2 (rescoped, D-WS2-35)
### Progress
- read: notes, review, QC, D130–D143, D-WS2-34/35, coordinator update D-WS2-37 (outside place = `<state>/scratch/`, not ~/vr-ide/); roots.rs, roots_tests.rs, tests/hook_roots.rs, restart.rs, README grant section, settings.rs doc, capabilities line.
- code: roots.rs rewritten for D-WS2-35 + D-WS2-37 rev/D-WS2-38 (writable = start folder + listed roots + state folder, recorded forms; config refused; reads never refused; shell write detection); mod.rs exempt block removed; restart.rs doc. D-WS2-41: no cargo from here on; rustfmt --check parses roots.rs.
- checkpoint (COST-16): decisions applied: D-WS2-35 (no taken-back state; start folder + every listed root writable), D-WS2-37 rev + D-WS2-38 (whole state folder writable incl. roots/settings/accounts files, no scratch/; every read allowed, shell reads included; config folder writes refused; .claude edits ask), D-WS2-41 (no cargo; tests marked "to run at the gate").
  Done: roots.rs (new model), ai/mod.rs (exempt block removed, comment), restart.rs doc, i18n en/vi restart texts, README grant section, settings.rs doc, defaults/settings.toml comment, roots_tests.rs rewritten. Left: tests/hook_roots.rs rewrite, capabilities line, rustfmt on changed .rs, final notes + rule table.
- tests: roots_tests.rs and tests/hook_roots.rs rewritten for the final model; capabilities line updated; `rustfmt --edition 2024` on the six changed .rs files (no cargo, D-WS2-41).
- note: this session's installed hook (old code) refused the Bash heredoc that appended these notes (its text held a relative glob with a slash: the live bug); the notes were then written with the Edit tool, not by another shell route (BASE-34).

### Decisions applied (user, via leader)
- D-WS2-35: no taken-back state; the start folder (recorded by vr-ide at start) and every root the window's workspace lists at that moment are writable.
- D-WS2-37 rev + D-WS2-38 (replace the ~/vr-ide/ and `<state>/scratch/` readings): outside those, the whole vr-ide state folder is writable (roots, settings and account files included: user accepted); every other write is refused with a message naming the state folder; every read is allowed (file tools and shell, accounts/state/config included); writes into vr-ide's CONFIG folder are refused, also inside a writable folder; `.claude/` edits ask.
- D-WS2-41: no cargo command from this agent; red proof, related tests, guard and remote_guard run at the batch gate (below).

### What changed (round 2)
- crates/vr-ide/src/ai/roots.rs:
  - Model: `Roots {writable, state, own}`; roots file `+` writable folder, `>` state folder, `=` config folder (no writes). Older files still parse: `@` (start folder) is writable, `-`/`%` are ignored. Header unchanged (`vr-ide-roots 1`) so sessions started by an older vr-ide are not locked out when the binary is replaced; their old `=<state>` line keeps the state folder unwritable for them until restart (stricter, never wider).
  - `RootsFile` records the start folder and the state folder as written and canonical at start, and each root as written and canonical when first seen (`seen` map); the hook compares writable folders only lexically, never resolving them again (review finding 3). `granted`/`outdated`/revoked set removed; `sync` restarts a session only when its file could not be rewritten (BASE-16: no dead take-back code).
  - `Grant {roots, start_dir, state, config}`; `own_folders` returns the two folders (used only by `grantable`, D143 unchanged); exempt parts removed (the state folder is writable as a whole), and with them the hand-off exemption in ai/mod.rs and `state_of_file` in the hook.
  - Hook: read tools always `Silent` (also without a roots file); edit tools: every form (as written, `..` folded, resolved) must lie in a writable folder (else `Decision::Outside(state)`, text `outside_text`), none in the config folder (`Deny(OWN)`); `.claude` below a writable folder asks.
  - Shell (decided in code, USER-13; limits in module doc item 4 and README): tokenizer with redirections, here-documents and comments (`tokens`); simple commands with keywords, wrappers and assignments skipped (`simple`); per-program write targets (`writes_of`); nested `sh -c` / `eval` / here-doc fed to a shell / `find -exec` up to depth 4; relative targets from the working folder and every `cd` / `-C` folder; a glob stands for its fixed folder, or `/` when `..` follows a glob character (review finding 2, glob part); null devices and std streams are no files. Only write targets are checked: shell reads are never refused (D-WS2-38), which also drops the old "a command naming vr-ide's folders is refused, reads included".
- crates/vr-ide/src/ai/mod.rs: hand-off exemption block removed; start-folder comment.
- crates/vr-ide/src/ai/restart.rs: module and `plan_roots_restart` docs (restart only for a broken roots file).
- crates/vr-ide/src/i18n/en.toml, vi.toml: `ai_roots.restart_stuck` / `restart_failed` no longer speak of a removed folder.
- README.md (workspace access section), crates/vr-config/src/settings.rs (`ai_edit_all_workspaces` doc), crates/vr-config/defaults/settings.toml (comment; stale `--permission-mode acceptEdits` mention dropped), .ai-dev-team/capabilities.md (workspace-grant line).
- Tests: crates/vr-ide/src/ai/roots_tests.rs, crates/vr-ide/tests/hook_roots.rs (round-1 take-back tests deleted; their `.claude` idea kept in `dot_claude_in_a_writable_folder_asks_before_an_edit`).

### Tests for the gate (to run at the gate; none run by this agent, D-WS2-41)
Red proof: the new tests do not compile against master 6001fbf (`Roots`, `Grant`, `own_folders`, `Decision::Outside`, `outside_text` changed), so red is proven by mutation of the final code (BASE-51: copy roots.rs to qa-artifacts/BUG-ROOTCWD/roots.rs.orig, mutate, run, `cp` back, `cmp`):
- M1 (AC-1/AC-3, writes unchecked): `decide` returns `Decision::Silent` for edit tools → red: `a_write_lands_only_in_the_writable_folders_and_the_state_folder`, `dot_dot_and_links_out_of_a_writable_folder_are_refused`, `a_root_leaving_the_workspace_stays_readable_and_is_no_longer_writable`, `a_session_writes_its_start_folder_and_every_listed_root_and_nothing_else`; hook_roots `the_hook_refuses_a_write_outside_and_leaves_the_rest_to_claude`, `the_real_hook_follows_a_running_session`.
- M2 (AC-2, start folder dropped): in `RootsFile::create`, `let start_dir = Vec::new();` → red: `a_session_writes_its_start_folder_and_every_listed_root_and_nothing_else`, `a_new_claude_tab_gets_every_local_root`; hook_roots `the_real_hook_lets_a_session_write_its_start_folder_whatever_the_workspace_lists`.
- M3 (review finding 3): `Sets::of` resolves writable folders again (`forms_of(&r.writable)`) → red: `a_writable_folder_swapped_for_a_link_later_does_not_carry_its_target`.
- M4 (shell writes): `read_command` skips `simple(...)` → red: `a_shell_write_outside_the_writable_folders_is_refused`; hook_roots `the_real_hook_guards_shell_writes`.
- M5 (AC-4): `Sets::write` without the `Deny(OWN)` branch → red: `vr_ides_config_folder_is_never_written_and_its_state_folder_is`, hook_roots `the_hook_lets_a_session_write_the_state_folder_but_not_the_config_folder`; without the `Ask` branch → red: `dot_claude_in_a_writable_folder_asks_before_an_edit`.
- Master semantics: `reads_are_never_refused` and `a_root_leaving_the_workspace_stays_readable_and_is_no_longer_writable` contradict master by construction (master: `Deny(REVOKED)` for a read in a removed root, `Deny(OWN)` for `cat <config>`).
Green after, commands (each via `( cd /home/vu-dev/DEV/vr-ide && $TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-ROOTCWD/target … )`):
1. `cargo test -p vr-ide --lib -- roots` (roots_tests: 27 tests)
2. `cargo test -p vr-ide --test hook_roots` (11 tests)
3. related (COST-10: files naming roots, `plan_roots_restart`, the changed i18n keys): `cargo test -p vr-ide --lib -- place_audit a_switch_carries_the_workspace_grant team_start_native_leader_gets_config_allow_and_env remote_ai_sessions_get_no_workspace_grant claude_screen auto_clear`; `cargo test -p vr-config`
4. guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
5. mapped guard: `cargo test -p vr-ide --test remote_guard`
Watch points (written without a compiler): closure calls with `&String` made explicit (`as_str()`); `Decision` is no longer `Copy`; hook_roots `granted()` takes four arguments.

### Self-review (COST-31; security checklist item 2, access control)
- Fail closed kept for edit and shell calls: unreadable input, missing/linked/oversized roots file, link loops, too many paths, a relative write without a working folder → refused.
- Writable folders are never resolved by the hook; every form of the written path must be inside one, so links and `..` out of a writable folder are refused (tests: folder/file/chain/dangling/relative link, `..`, link-then-`..`, folded `..` past a link).
- Residual risk accepted by the user (D-WS2-38): the state folder holds the roots file and claude's account settings; a session can rewrite its own roots file (e.g. add `+/`) and lift the limit for itself. Recorded, not mitigated in code, by instruction.
- Shell detection is a heuristic (limits in module doc item 4 and README); claude's own permission rules still apply to every shell command.
- Mixed versions: an older vr-ide's roots file is still read (no lock-out) and is never wider than the new rules.

## Reuse (round 2)
| Needed | Looked in | Result |
|---|---|---|
| write check for file tools and shell | roots.rs `path_forms`/`lexical`/`resolve`/`protected`/`absolute` | reused; `Sets` rewritten in place (BASE-16) |
| roots file I/O, atomic rewrite, broken-file restart | roots.rs `render`/`parse`/`read_roots`, `usage::rewrite_roots`, `restart::plan_roots_restart` | reused; format extended in place |
| App and real-binary harnesses | roots_tests `Env`/`hook_file`/`hook`; hook_roots `Session`/`call`/`silent`/`denied`/`asked`/`bounded` | reused; new helpers `check_tools`, `check_shell`, `Env::expected` |

## Rule compliance
unverified: tree not compiled since the round-2 rewrite (D-WS2-41: build only at the batch gate); every `pass` naming a test means "written, to run at the gate".

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to roots.rs, roots_tests.rs, hook_roots.rs, ai/mod.rs (grant comment + exemption removal), restart.rs (docs), i18n restart texts, README / settings.rs / defaults docs, capabilities line; no account-switch, orch or monitor file |
| BASE-2 | pass | roots-file header unchanged; older files still parse (`the_roots_file_reads_back_what_was_written`, old-file case) |
| BASE-3 | pass | red plan by mutations M1–M5 and master semantics under "Tests for the gate" (run at the gate, D-WS2-41) |
| BASE-4 | pass | no pass claimed for any run: all runs marked to run at the gate |
| BASE-5 | pass | no heavy command run; the gate runs them via run-heavy.sh |
| BASE-6 | pass | comments English, "why" only, no bug history |
| BASE-9 | pass | fail closed for writes; writable folders never re-resolved; every path form checked (Self-review) |
| BASE-11 | pass | no checkout/restore/stash/reset; files rebuilt only from my own copies in qa-artifacts |
| BASE-16 | pass | roots.rs changed in place; take-back code (`revoked`, `granted`, `outdated`, exempt parts, `state_of_file`, old word/piece checks, Glob/Grep path parsing) removed; `## Reuse (round 2)` |
| BASE-19 | pass | Round 2 progress lines |
| BASE-20 | pass | module doc, settings.rs doc, defaults/settings.toml, README, restart.rs docs, i18n texts, capabilities line; docs/ has no grant text |
| BASE-22 | pass | test names in the files' sentence style; helpers beside `each_tool` / `sh` |
| BASE-23 | pass | every entry path: Read/Glob/Grep/Edit/Write/MultiEdit/NotebookEdit (`check_tools`), Bash/PowerShell/Monitor (`check_shell`), real binary through the settings' hook command |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard written exactly as given (gate item 4) |
| BASE-32 | pass | D130/D131/D141–D143 kept where not replaced (SSH none, leader none, version gate, `.claude` ask, grantable); D-WS2-35 / 37 rev / 38 applied |
| BASE-34 | pass | the installed hook's refusal of a notes heredoc was not worked around in the shell; notes written with the Edit tool |
| BASE-38 | pass | `rustfmt --edition 2024` on the six changed .rs files only |
| BASE-43 | pass | applies to every local claude session (start/restart/switch go through `start_run` → `for_session`, plus `sync`) |
| BASE-51 | pass | originals copied to qa-artifacts/BUG-ROOTCWD/*.r2base before rewriting; mutation protocol written for the gate |
| BASE-54 | pass | scratch only in qa-artifacts/BUG-ROOTCWD |
| COST-1 | pass | no heavy command run here |
| COST-3 | pass | no sleep/pgrep polling |
| COST-8 | pass | files written whole or spliced from copies; perl for bulk edits; no python heredocs |
| COST-9 | pass | nothing started, nothing left running |
| COST-10 | pass | related set listed (gate item 3) |
| COST-13 | pass | throwaway files only in qa-artifacts/BUG-ROOTCWD |
| COST-16 | pass | checkpoint written on request; this notes section |
| COST-26 | pass | gate list holds related tests and the mapped guard only |
| COST-31 | pass | `### Self-review` above |
| COST-37 | pass | gate commands use CARGO_TARGET_DIR=qa-artifacts/BUG-ROOTCWD/target |
| AC-1 | pass | no taken-back state in roots file, sync, hook, restart, docs; `a_root_leaving_the_workspace_stays_readable_and_is_no_longer_writable`, `every_running_session_follows_the_workspace`, hook_roots `the_real_hook_follows_a_running_session` (reason without "removed") |
| AC-2 | pass | `a_session_writes_its_start_folder_and_every_listed_root_and_nothing_else`, `a_write_lands_only_in_the_writable_folders_and_the_state_folder`, `a_shell_write_inside_the_writable_folders_is_left_to_claude`, hook_roots `the_real_hook_lets_a_session_write_its_start_folder_whatever_the_workspace_lists` |
| AC-3 | pass | outside place = state folder (D-WS2-37 rev / 38), message names it (`outside_text`, `the_answer_is_what_claude_reads`); `a_shell_write_outside_the_writable_folders_is_refused`, `reads_are_never_refused`, hook_roots `the_hook_refuses_a_write_outside_and_leaves_the_rest_to_claude`, `the_real_hook_guards_shell_writes`, `a_glob_is_judged_by_the_folder_it_can_match_in`; shell-write limits documented (module doc item 4, README) |
| AC-4 | pass | `.claude` ask: `dot_claude_in_a_writable_folder_asks_before_an_edit`, start-folder and real-binary cases; config refused: `vr_ides_config_folder_is_never_written_and_its_state_folder_is`, hook_roots `the_hook_lets_a_session_write_the_state_folder_but_not_the_config_folder` (state part replaced by D-WS2-38) |
| AC-5 | pass | real-binary tests in tests/hook_roots.rs for AC-1..AC-4 plus decision-level tests in roots_tests.rs (run at the gate) |
| USER-4 "no writes to the user's config outside vr-ide's own state" | pass | tests use temp folders and synthetic HOMEs only |
| USER-13 "decisions are made in code" | pass | shell writes from a code table (`writes_of`); start folder from `start_run`; restarts decided by `sync` |
| USER-20 "one queued compile" | pass | no compile started (D-WS2-41) |
| USER-21 "no names of the user's other projects/hosts" | pass | synthetic names only (`a`, `b`, `x`, `y/b`, `host`) |
n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-10, BASE-14, BASE-15 (no test, background task or process run, D-WS2-41) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted) · BASE-18 (no sub-agents) · BASE-21 (no secrets in output) · BASE-26 (no history rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no outside system or browser) · BASE-31 (no container) · BASE-33 (no other system's state relied on) · BASE-35 (USER rows above) · BASE-36 (no app-scope change) · BASE-37 (no running-app replay without a build; gate) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-44 (no fake adapter) · BASE-45 (AC text from the brief and leader messages) · BASE-46, BASE-48 (no runtime evidence claimed) · BASE-47 (no computed/displayed value) · BASE-49 (no installed program probed) · BASE-50 (developer, not verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value) · BASE-55 (no screens) · COST-2, COST-21, COST-24 (qc roles) · COST-4, COST-18 (no full suite) · COST-5 (no browser/server) · COST-6 (no audit/screens) · COST-7 (no API/DOM reads) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI/deploy) · COST-15, COST-17 (no goldens) · COST-19, COST-20 (no qc check set) · COST-23 (no long verification run) · COST-25 (no load) · COST-28 (no flake seen) · COST-30 (reviewer rule) · COST-38 (build_mode per-task; batch gate by D-WS2-41, tests listed above) · COST-39 (wrapper not run)

DONE
