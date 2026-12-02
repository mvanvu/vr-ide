# A5 Bug: saved AI accounts show only when started from the vr-ide repo
- Worktree: .claude/worktrees/a5 (branch a5-task from bf4a009)

## Progress
- read task row, D79, code
- wrote qa-artifacts/A5/repro.py (pty, throwaway HOME/XDG, 5 start cases); debug build running
- before repro on debug build of bf4a009 (qa-artifacts/A5/repro-before.out): accounts show from repo, /tmp-like folder and another git repo in a shell; NOT with the desktop session env (PATH without ~/.local/bin) -> "No AI tool found on PATH"
- real session checked read-only: `systemctl --user show-environment` and gnome-shell's PATH = /usr/local/sbin:...:/snap/bin:/home/rainy/.lmstudio/bin (no ~/.local/bin where claude lives, no nvm where codex lives); the running repo-launched vr-ide has the shell PATH
- root cause: agents (and so the picker's account rows) are looked up only on vr-ide's own PATH; a launch from the desktop icon inherits the session PATH, not the shell's
- fix: spawn::LoginPath probes `$SHELL -l -i -c` for PATH at startup when stdin is not a terminal; ai::agent_path merges it before own PATH; picker, start_program, login_tab, restore use it; agents run with it
- tests: src/ai_path_tests.rs (7 tests); running
- first after-repro still failed in the desktop case: `bash -i` opened /dev/tty and stopped itself outside the foreground group (probe timed out); fixed by starting the probe in its own session (setsid, the vr-git/cmd.rs pattern)
- incident: the first version of test `login_shell_path_is_read_between_markers` wrote `$HOME/args` and `$HOME/cwd` into the real home (the test process HOME); both files checked by content/time (written 14:06 by this test) and removed; the test now writes only into its temp dir
- red proof: picker.rs replaced by the bf4a009 copy -> picker test FAILED at ai_path_tests.rs:147 (qa-artifacts/A5/red-proof-picker.out); restored from copy, `cmp` ok
- crate run: 1 failure place_audit (new `Command::new` in spawn.rs) -> marked `// place: guarded` + MARKED ("ai/spawn.rs", 1); audit 11/11 ok
- done; binaries removed from qa-artifacts (390 MB each)

## Root cause
The AI picker lists a tool, and the saved accounts under it, only when the tool's program is found on vr-ide's own `PATH` (`picker.rs` Picker::build -> `spawn::resolve(command, env PATH)`; a missing tool goes to `missing`, its accounts are never read). Accounts themselves are cwd-independent (`vr_config::state_dir()/accounts`, XDG) and no code filters them by folder or workspace.
vr-ide inherits `PATH` from whatever started it. In the user's terminal `~/.bashrc` puts `~/.local/bin` (where `claude` is) and nvm (where `codex` is) on `PATH`. The desktop icon (`~/.local/share/applications/vr-ide.desktop`, `Exec=... --session`) is started by gnome-shell with the session `PATH`, read back on this machine:
`systemctl --user show-environment` and gnome-shell's `/proc/<pid>/environ`: `PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/usr/games:/usr/local/games:/snap/bin:/snap/bin:/home/rainy/.lmstudio/bin` (no ~/.local/bin, no nvm).
The running vr-ide the user started from the repo terminal (pid 3409833, cwd /home/rainy/DEV/vr-ide, parent bash) has the full shell PATH. So the dependency is on the launcher's environment, not on the folder: from a terminal in any folder accounts show (repro below); from the desktop icon "No AI tool found on PATH" and no accounts. The "other folder" part of the report could not be reproduced: with the same shell PATH, /tmp-like and another git repo show the accounts too.

## Fix (vr-ide adapts, USER-4: no rc/desktop/PATH config touched)
- `ai/spawn.rs`: `LoginPath::for_launch()` — when stdin is not a terminal (desktop launch) it starts `$SHELL -l -i -c 'echo START; printenv PATH; echo END'` in the background at startup (own session, cwd HOME, stdin /dev/null, no VR_IDE_* vars, 3 s timeout, process group killed on timeout, output capped 256 KiB, PATH taken between markers so rc banners are ignored). A terminal launch probes nothing (its PATH already is the shell's). `tool_path(login, own)`: login entries first, then own entries it lacks; relative/empty entries dropped (SEC-8), no duplicates.
- `ai/mod.rs`: `AiPanel.login_path`, `agent_path(app)`; `start_program` and `login_tab` resolve and pass `PATH` from it (agents run with it, so codex finds node).
- `ai/picker.rs`: Picker::build resolves on `agent_path`.
- `ai/restore.rs`: restore resolves on `agent_path`, computed only when there is a saved session (OnceCell), so a launch with nothing to restore never waits for the probe.
- `main.rs`: starts the probe right after the panic hook and hands it to the app after load.
- The probe is waited for only on the first agent lookup (picker open, restore, start); at most 3 s, then vr-ide's own PATH alone (old behaviour).

## Repro before/after (qa-artifacts/A5/repro.py; throwaway HOME + XDG dirs, state at $HOME/.local/state/vr-ide with accounts alpha, beta (claude); fake claude in $HOME/.local/bin; ~/.bashrc of the throwaway home has Ubuntu's interactive guard then adds ~/.local/bin; F12 opens the picker, Enter Enter starts the selected row)
Builds: before = debug build of bf4a009; after = debug build of this worktree (built 14:2x; later edits were a comment and the place-audit marker only).

| Start | cwd | env | stdin | before: accounts / started | after: accounts / started |
|---|---|---|---|---|---|
| shell in repo | worktree a5 | shell PATH | tty | 2 / alpha | 2 / alpha |
| shell elsewhere | <T>/plain | shell PATH | tty | 2 / alpha | 2 / alpha |
| shell in other git repo | <T>/otherrepo | shell PATH | tty | 2 / alpha | 2 / alpha |
| desktop launcher (`--session`) | <T>/home | session PATH (no ~/.local/bin) | /dev/null | 0, "No AI tool found on PATH" | 2 / folder step* |
| desktop env, repo folder | worktree a5 | session PATH | /dev/null | 0, "No AI tool found on PATH" | 2 / alpha |

*`--session` with no saved session has no workspace root, so picking alpha opens the folder step ("Choose a folder") — expected, not part of this bug; the start itself is proven on the row below. Raw: qa-artifacts/A5/repro-before.out, repro-after.out, screens in t-before/, t-after/. No fake agent left running (`pgrep -af qa-artifacts/A5/t-` empty after the runs).

## Files changed (git diff bf4a009 --stat)
crates/vr-ide/src/ai/mod.rs (+15/-?), ai/picker.rs, ai/restore.rs, ai/spawn.rs (+167), lib.rs (+2, test module), main.rs (+4), place_audit_tests.rs (MARKED row) ; new crates/vr-ide/src/ai_path_tests.rs.
Shared files touched: ai/mod.rs (A4a does not list it), lib.rs (one `mod ai_path_tests;` line next to `ai_folder_tests`), place_audit_tests.rs (MARKED). Not touched: limits/usage/switch/tab_menu, ai_tests.rs, ai_account_tests.rs.
Untracked build dir: target-a5/ inside the worktree (CARGO_TARGET_DIR, per brief) — delete after merge (COST-22).

## Tests added (crates/vr-ide/src/ai_path_tests.rs)
Entry paths (BASE-23): picker (`picker_lists_saved_accounts_of_a_tool_on_the_login_shell_path`, also shows the pre-fix state: own PATH only -> missing=[claude], no accounts), session start `/ai claude @alpha` (`session_starts_from_the_login_shell_path_and_gets_it`, checks the agent's PATH starts with the login folder), account login tab (`account_login_runs_from_the_login_shell_path`), restore (`restore_reopens_from_the_login_shell_path`). Probe: `login_shell_path_is_read_between_markers` (args -l -i -c, cwd = home, banner noise ignored, no markers -> None), `a_hung_login_shell_times_out_and_is_killed` (500 ms timeout, the rc file's background child is gone), `tool_path_puts_the_login_shell_first_and_drops_relative_entries`.

## Commands + trimmed output
- `cargo test -p vr-ide --lib ai_path` -> `test result: ok. 7 passed; 0 failed` (final code)
- red proof (picker.rs = bf4a009 copy): `picker_lists_saved_accounts... FAILED ... ai_path_tests.rs:147:5` -> restored, cmp ok
- related `cargo test -p vr-ide ai` -> `test result: ok. 438 passed; 0 failed; 0 ignored ... 1073 filtered out` (before the place-audit marker, comment-only change after)
- `cargo test -p vr-ide --lib place_audit` -> `test result: ok. 11 passed; 0 failed`
- whole crate `run-heavy.sh cargo test -p vr-ide` -> `1503 passed; 1 failed (place_audit_no_file_rises_above_its_baseline: ai/spawn.rs Command::new)`; fixed with the marker, audit rerun 11/11 ok (whole crate not rerun: only a comment/marker and a test table changed)
- guard `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` -> exit 0, `Finished dev profile ... in 17.19s`, 0 warnings (qa-artifacts/A5/guard.out)
- rustfmt only on crates/vr-ide/src/ai_path_tests.rs

## Out-of-scope noticed
- codex lives under nvm (~/.nvm/versions/node/v26.1.0/bin); the fix covers it only as far as the login shell exports it (bash -i runs ~/.bashrc, where nvm is set up) — not verified with the real nvm (throwaway HOME only).
- A desktop launch with `--session` and no saved session has no workspace root; picking a tool opens the folder step.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| pty repro with accounts + fake claude | capabilities.md, qa-artifacts/A1 | reused A1 repro.py screen model + fakebin/claude (copied into A5) |
| PATH lookup on absolute entries | spawn::resolve / ssh::find_in_path / spawn::absolute_path | reused; new `tool_path` merges two PATHs with the same absolute-only rule |
| child in own session + group kill | `grep pre_exec` -> vr-git/src/cmd.rs:467 | same setsid pre_exec pattern |
| env/home | session::home_dir, spawn::internal_vars | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = ai/{mod,picker,restore,spawn}.rs, main.rs, lib.rs, place_audit_tests.rs, new ai_path_tests.rs (all needed by the cause; restore.rs/main.rs beyond the brief's list, reasons above) |
| BASE-3 | pass | tests written with the code; red shown by mutation (picker.rs back to bf4a009 -> FAILED ai_path_tests.rs:147), qa-artifacts/A5/red-proof-picker.out; repro-before.out shows the defect on the real build |
| BASE-4 | pass | outputs above + qa-artifacts/A5/*.out |
| BASE-5 | pass | builds, crate run, guard via run-heavy.sh; single-file test runs direct; nothing left running |
| BASE-6 | pass | English, why-comments (spawn.rs probe comments), no bug history |
| BASE-9 | pass | probe: fixed argv, no workspace input, cwd HOME, VR_IDE_* removed, own session, timeout + group kill, output cap; relative PATH entries dropped (SEC-8) |
| BASE-10 | pass | related `ai` set + place_audit; one crate run at the end as the brief asked |
| BASE-11 | pass | no stash/checkout/restore; experiment by cp from qa-artifacts |
| BASE-12 | pass* | *one accident: the first test version wrote ~/args and ~/cwd into the real home; removed after checking their content; the test now writes only into tempdir. Nothing else outside the repo; the real ~/.local/state/vr-ide was not written |
| BASE-13 | pass | removed only files this task created (~/args, ~/cwd, qa-artifacts/A5 binaries), recorded here |
| BASE-14 | pass | long runs as background tasks, turn ended, no wait loops |
| BASE-15 | pass | no kill by name; no TaskStop needed (all background tasks finished) |
| BASE-16 | pass | Reuse table; capabilities.md line added |
| BASE-17 | pass | nothing installed; nothing in $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start with progress lines |
| BASE-22 | pass | test module `ai_path_tests` next to ai_folder_tests; `// place: guarded` marker as the audit names it |
| BASE-23 | pass | picker, session start, login tab, restore each tested (ai_path_tests.rs) + real-build repro of picker and start |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard exactly as written, exit 0 |
| BASE-32 | pass | D79 accounts untouched (state_dir/accounts, per-account vars); D89 (restore on its own conversation) unchanged — restore only changes how the program is found |
| BASE-35 | pass | USER-4: no rc file, .desktop or session PATH changed — vr-ide reads the login shell's PATH itself; USER-7: proven on a real build (repro table) |
| BASE-37 | pass | reporter's case replayed on before/after builds: start places + desktop env (repro table) |
| BASE-38 | pass | rustfmt only on ai_path_tests.rs |
| BASE-46 | pass | after-repro on the build with all runtime code; later edits were a comment and the audit marker |
| BASE-48 | pass | session PATH quoted from `systemctl --user show-environment` and gnome-shell environ |
| BASE-49 | pass | probe flags from bash semantics/source, no `--help` runs |
| BASE-51 | pass | picker.rs copied to qa-artifacts/A5, restored by cp, `cmp` ok |
| COST-1 | pass | heavy via run-heavy.sh |
| COST-3 | pass | no sleep/pgrep waits (one pgrep after the runs to check leftovers, not a wait) |
| COST-4 | pass | one crate run as asked |
| COST-8 | pass | batched reads/edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: tests naming picker/spawn/restore are in `ai` filter (ai_*_tests, spawn::tests), place_audit reads source |
| COST-13 | pass | scripts in qa-artifacts/A5 |
| COST-16 | pass | full logs in qa-artifacts/A5, summaries read |
| USER-7 | pass | real debug build before/after repro |
| USER-4 | pass | see BASE-35 |
| D79 | pass | accounts store/env unchanged; account rows and account starts proven in tests and repro |

n-a: BASE-2 (no API contract) · BASE-7, BASE-24 commits (none) · BASE-8 (no dependency added; rustix already has `process`) · BASE-20 (nothing removed) · BASE-21 (no secrets in output; PATH values only) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31, BASE-39, BASE-41, BASE-43, BASE-44 (no shared DB/app, container, schema, credentials, access rule, fake adapter) · BASE-28 (own code) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-33 (no remote system) · BASE-34 (no blocked step; one auto-mode denial on reading the real state folder, not needed) · BASE-36 (in app scope) · BASE-42 (no test settings changed) · BASE-45 (no AC named) · BASE-47 (no computed value) · BASE-50 (developer) · COST-2, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17..22 (no browser/e2e/goldens/CI/leader items)

## Fix round 1
- merged tree 5406a70 (master with W1 merged in): related tests first
- merged tree related run (before round-1 edits): `cargo test -p vr-ide --lib -- ai place_audit detach` -> `test result: ok. 463 passed; 0 failed` (qa-artifacts/A5/r1-merged-related.out)
- round-1 edits: probe moved to ai/login.rs (MARKED row and marker removed), for_launch(from_terminal, shell, home), leading-newline marker + ends_with, non-blocking picker (try_get + path_pending + sync), one notice on a failed probe
- HANG (red of round 1): first run hung ~8 min in `picker_lists_saved_accounts...` (watchdog stopped the test binary). Cause: a default `LoginPath` (no probe, no value — the test App's) made `get()` take the "another thread is joining" branch and `OnceLock::wait()` forever. Fix: `get()` joins under the probe lock and sets "nothing" when no probe exists (no wait without an owner); `try_get` uses `try_lock`. Every test in ai_path_tests.rs now runs through `bounded()` (60 s limit). Second failure in that run: for_launch test's fake shell set PATH without /usr/bin, so `printenv` was not found — test fixed.

### Findings (review_A5.md)
1. [major] for_launch with W1 — fixed. `LoginPath::for_launch(from_terminal, shell, home)`; main passes `detach::is_child() || detach::on_terminal()` (the same three-stream test W1 detaches on), `$SHELL`, `session::home_dir()`. A terminal launch, the detached window process included, never probes. Test `for_launch_probes_only_without_a_terminal` (from_terminal -> known at once, no shell ran — recording fake shell; relative/no `$SHELL` -> nothing; no terminal -> probe ran and its PATH read). Red: dropping `!from_terminal` -> FAILED ai_path_tests.rs:383 (r1-red-proof.out).
   Real build (merged tree + round 1, qa-artifacts/A5/r1-repro.out, recording `$SHELL` that leaves a file per start):
   | Start | std streams | login shells run | accounts / started |
   |---|---|---|---|
   | terminal, repo | tty | 0 | 2 / alpha |
   | terminal, plain folder | tty | 0 | 2 / alpha |
   | terminal, other git repo | tty | 0 | 2 / alpha |
   | stdin /dev/null, stdout+stderr tty (`--session`, and from repo) | stdout tty -> counts as a terminal launch | 0 | 0, "No AI tool found" (session PATH, as asked: a terminal launch keeps its PATH) |
   | as the .desktop launcher starts it: no tty on any stream | none | 1 | screen not visible; agent started on alpha (the first account row) |
   The detached window process (`--detached-window`, is_child) needs a display, which this headless session lacks: covered by `main.rs` passing `is_child()` and the unit test, not run live.
2. [minor] place-audit marker — fixed by the move: `login_shell_path`, `parse_probe` and the constants now live in `ai/login.rs` (LOCAL_STATE, `pub(crate)`); the MARKED row and the `// place: guarded` line are gone (place_audit_tests.rs back to `[("git.rs", 2)]`). `LoginPath::probe` is `pub(crate)`.
3. [minor] banner without newline — fixed both ways: the script prints `printf '\n%s\n' START`, and `parse_probe` accepts a line that ends with the marker. Test `a_banner_without_a_newline_does_not_hide_the_path`; red with both reverted -> FAILED ai_path_tests.rs:353.
4. [minor] silent failure + UI freeze — fixed. `login_shell_path` returns `Err(reason)` ("did not start", "printed no PATH", "did not answer within 3 s"); `ai::login_path_notice` (each event-loop pass, next to picker::sync) shows one warning: `AI: the login shell's PATH was not read (<reason>); agents are looked up on vr-ide's own PATH`. Freeze: chosen = none in the picker. `Picker::build` uses `agent_path_now` (`LoginPath::try_get`, `try_lock`, never joins); rows read while the probe runs carry `path_pending` and `picker::sync` reads them again once it ended (within its 1 s check). Still blocking (at most the 3 s timeout, only while a probe runs): a session start, an account login and restore, which must not start an agent on the wrong PATH. Test `picker_does_not_wait_for_the_probe_and_a_failed_probe_is_said_once` (picker opens in < 500 ms with a 1 s probe, pending -> rows after sync; failed probe -> exactly one notice with the reason).

### Hang during round 1 (watchdog)
See progress line above: default `LoginPath` + `OnceLock::wait()` with no owner. Fixed in `get()`; all ai_path tests bounded at 60 s by `bounded()`.

### New states (round 1)
- probe pending while the picker is open: rows from own PATH, re-read on sync; Esc/close: nothing kept; a second picker open: same non-blocking read.
- probe failed/timed out: one notice, own PATH used for the run (no retry: a slow rc would cost each lookup 3 s).
- concurrent get(): joined under the probe mutex, the second caller waits on the lock then reads the value; `try_get` uses `try_lock` so the UI thread never blocks behind a join.
- probe never returns: bounded by the 3 s timeout + group kill (test `a_hung_login_shell_times_out_and_is_killed`).

### Files changed in round 1
crates/vr-ide/src/ai/login.rs (probe moved in), ai/spawn.rs (LoginPath: for_launch args, get/try_get/failure, probe removed), ai/mod.rs (agent_path_now, login_path_notice, login_path_noticed), ai/picker.rs (non-blocking build, path_pending, sync), event_loop.rs (+4: notice call), main.rs (for_launch arguments), place_audit_tests.rs (MARKED row dropped), ai_path_tests.rs (bounded(), 3 new tests, Result API). Shared: event_loop.rs (one block next to picker::sync).

### Commands round 1 (trimmed)
- merged tree before edits: `cargo test -p vr-ide --lib -- ai place_audit detach` -> ok. 463 passed; 0 failed
- red proof: `cargo test ... ai_path_tests::for_launch ai_path_tests::a_banner` with both mutations -> 2 failed (lines 383, 353); files restored by cp, `cmp` ok
- related after: `run-heavy.sh timeout 590 cargo test -p vr-ide --lib -- ai place_audit detach` -> `test result: ok. 466 passed; 0 failed; 0 ignored; 0 measured; 1064 filtered out; finished in 14.53s`
- whole crate: `run-heavy.sh cargo test -p vr-ide` -> `test result: ok. 1523 passed; 0 failed; 7 ignored` (+ integration binaries 3, 4, 7, 4 passed)
- guard: `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` -> exit 0, `Finished dev profile ... in 13.51s`, no warnings (r1-guard.out)
- rustfmt only on ai/login.rs, ai/spawn.rs, ai_path_tests.rs
- debug build r1 removed from qa-artifacts after the repro; nothing left running (`pgrep -af qa-artifacts/A5/t-` empty)

### Rule compliance changes (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red by mutation for findings 1 and 3 (r1-red-proof.out); the picker non-blocking test was written with the code |
| BASE-14 | pass | runs in background; one run hung in my test (watchdog stopped it) — cause fixed, tests now bounded |
| BASE-22 | pass | no new place-audit exception; probe in LOCAL_STATE ai/login.rs |
| BASE-23 | pass | from_terminal both ways (unit), terminal and no-tty launches (real build), picker/start/login/restore tests kept |
| BASE-25 | pass | guard exit 0 (r1-guard.out) |
| BASE-37 / USER-7 | pass | r1-repro.out on the merged build |
| BASE-51 | pass | spawn.rs/login.rs copied to qa-artifacts/A5/r1-fixed-*.rs, restored, cmp ok |
| COST-3 | pass | the repro script waits by time inside its own script; no agent wait loops |
| COST-9 | pass | nothing left running |
