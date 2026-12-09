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

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: roots.rs, ai/mod.rs (one argument + comment), settings.rs (doc), roots_tests.rs, hook_roots.rs, capabilities.md line; glob narrowing kept to what AC-1 needs (Deviations) |
| BASE-2 | pass | roots file format stays `vr-ide-roots 1`, old files parse unchanged (`the_roots_file_reads_back_what_was_written`, `a_damaged_roots_file_is_not_read`) |
| BASE-3 | pass | red on master: red-lib.log (`Deny(REVOKED)` vs `Silent`), red-int.log (exit 2); tests added after code proven by mutations mut1/mut1b/mut2 |
| BASE-4 | pass | Commands section quotes real `test result:` lines and guard exit |
| BASE-5 | pass | every cargo command through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | comments English, explain why; no bug history in code comments |
| BASE-9 | pass | access rule: start folder read only from vr-ide's own 0600 file, every path form checked, fail closed on malformed `@` |
| BASE-10 | pass | only `roots` lib tests, hook_roots, related set and mapped guard remote_guard ran |
| BASE-11 | pass | no git checkout/restore/stash/reset; mutations undone by `cp` + `cmp` |
| BASE-14 | pass | guard and remote_guard ran as background tasks; no sleep loop |
| BASE-15 | pass | no process stopped; own background tasks ended by themselves |
| BASE-16 | pass | `## Reuse`: extended roots.rs (Roots/Grant/RootsFile/Sets) and existing harnesses; capabilities.md line updated |
| BASE-19 | pass | notes created before the first change, progress lines per step |
| BASE-20 | pass | module doc (roots.rs `//!` items 2–3 + D-WS2-34 paragraph), `for_session` doc, `ai_edit_all_workspaces` doc updated |
| BASE-22 | pass | new names follow neighbours (`start_dir` like `state_dir`; tests in the files' sentence style) |
| BASE-23 | pass | entry paths: file tools (Read/Glob/Grep/Edit/Write/MultiEdit/NotebookEdit via `each_tool`), Bash, PowerShell, Monitor in `the_start_folder_is_never_taken_back…`; real binary in hook_roots |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → exit 0 (guard.log) |
| BASE-32 | pass | D130–D143 kept (OWN rule, `.claude` ask, SSH none, leader none: `team_start_native_leader_gets_config_allow_and_env`, `remote_ai_sessions_get_no_workspace_grant` green); D-WS2-34 implemented |
| BASE-34 | pass | the live hook refusals of this session's own commands were not worked around by another route; text written with the Edit/Write tools instead, as normal file edits in the main tree |
| BASE-38 | pass | rustfmt on the five changed .rs files only |
| BASE-43 | pass | the fix applies to every local claude session's roots file (all windows, start/restart/switch paths go through `start_run`) |
| BASE-51 | pass | roots.rs copied to qa-artifacts/BUG-ROOTCWD/roots.rs.orig before mutations; `cp` back + `cmp` → `restored` each time |
| BASE-54 | pass | build output only in qa-artifacts/BUG-ROOTCWD/target |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-3 | pass | no sleep/pgrep polling |
| COST-8 | pass | batched reads/edits; edits via Edit tool and perl -pi only |
| COST-9 | pass | nothing left running (both background tasks completed, exit 0) |
| COST-10 | pass | related set includes test files naming roots/for_session (related.log) |
| COST-13 | pass | scratch logs only in qa-artifacts/BUG-ROOTCWD |
| COST-16 | pass | full outputs in qa-artifacts/BUG-ROOTCWD/*.log, trimmed here |
| COST-26 | pass | related tests + mapped guard only |
| COST-31 | pass | `## Self-review` above |
| COST-37 | pass | every compile used CARGO_TARGET_DIR=qa-artifacts/BUG-ROOTCWD/target, one queued at a time |
| AC-1 | pass | `a_session_keeps_its_start_folder_after_roots_under_it_are_taken_back`, `the_start_folder_is_never_taken_back…` (start folder itself taken back variants), hook_roots `the_real_hook_keeps_the_start_folder…` |
| AC-2 | pass | Deny(OWN) for every edit tool and `echo >` into `x/state` (lib); Write → exit 2 "own state" (real binary) |
| AC-3 | pass | `y/b` refused by path, link, `..`, glob, `cd`, cwd (lib + real binary); `a_glob_in_a_live_root…` `rm -rf y/*` exit 2 |
| AC-4 | pass | hook_roots `the_real_hook_keeps_the_start_folder_after_a_worktree_below_it_is_taken_back` (x a root or not; Edit + Bash on `x/.worktrees/a/f.txt` exit 0; `y/b` exit 2) |
| USER-4 "no writes to the user's config outside vr-ide's own state" | pass | only temp folders in tests; nothing written to user config |
| USER-13 "decisions are made in code" | pass | start folder chosen by `start_run` (process cwd) and written by vr-ide; no model input |
| USER-20 "one queued compile" | pass | one run-heavy cargo command at a time, sequentially |
| USER-21 "no names of the user's other projects/hosts in product files" | pass | tests use synthetic temp paths (`x`, `y/b`, `.worktrees/a`) |
n-a: BASE-7 (no commit) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted) · BASE-18 (no sub-agents started) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no outside system or browser) · BASE-31 (no container) · BASE-33 (no other system's state relied on) · BASE-35 (USER rows above cover the user rules of this area) · BASE-36 (no app-scope change) · BASE-37 (defect replayed live in this session's own hook refusals, recorded in Root cause; the installed binary cannot be replaced by a developer) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-44 (no fake adapter) · BASE-45 (AC text from the brief; spec file owned by leader) · BASE-46 (no runtime walk; test evidence on the final code) · BASE-47 (no computed/displayed value) · BASE-48 (no machine state reported) · BASE-49 (no installed program's usage probed) · BASE-50 (developer, not verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value) · BASE-55 (no screens) · COST-2, COST-21, COST-24 (qc roles) · COST-4 (no full suite) · COST-5 (no browser or server started) · COST-6 (no audit, no screens) · COST-7 (no API/DOM reads) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI or deploy) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20 (no qc check set) · COST-23 (no long verification run) · COST-25 (no load) · COST-28 (no flake seen) · COST-30 (reviewer rule) · COST-38 (build_mode per-task) · COST-39 (wrapper reported no leftover processes)

DONE

## Deviations from the plan (with reason)
- The glob narrowing in `pieces` (text after a word's first `/` is no longer expanded as a glob) goes beyond "start folder" but is needed for AC-1 "shell commands alike": without it any relative glob in the start folder (`ls docs/*.md`) is refused whenever any root outside it was ever taken back (the `/*.md` piece's fixed folder `/` holds every taken-back root). The fixed part of that piece is still checked (`-C/y/b/*` denied); only "a wildcard after a flag prefix reaching a taken-back root below its fixed folder" is no longer refused, which no shell expands. Reviewer: please judge this narrowing explicitly.
- The start folder is not filtered by `grantable` (D143: `$HOME` / a folder holding vr-ide's folders). D-WS2-34 says "always"; the start folder is no grant (no `--add-dir`, no allow rule), it only keeps the hook from refusing as taken back, and the OWN rule still applies inside it. A session started in `$HOME` therefore keeps every taken-back root under `$HOME` — flagged as an open question for the leader (confirm-on-return with D-WS2-34's own-folder part).

## Out-of-scope issues noticed
- `/proc/<pid>/cmdline` of this session's claude shows `--add-dir=/home/vu-dev/DEV/vr-ide` (with `=`), while master's `start_args` writes two words; the installed binary (`~/.cargo/bin/vr-ide`, built 09:41) or claude itself rewrites it. Not investigated.
- The running session keeps refusing until vr-ide is rebuilt/reinstalled and the session restarted: the installed hook binary is the old code.
