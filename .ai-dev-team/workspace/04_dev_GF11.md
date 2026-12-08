# GF11 Gate fix C: ssh-agent leak (escalation round 3)

Tree: `.claude/worktrees/ws2b-int`, branch team/ws2b, base e078eca. Mode: bug fix, root cause. Nothing staged, nothing committed.

## Progress
- start: reading inputs (SSHA, GF5, GF8 notes, review, gate report)
- read: SSHA / GF5 / GF8 notes, review_SSHA, gate sections (52 then 48 `ssh-agent -s`)
- located (git grep, no test run): root cause is `App::place_up` -> `add_ssh_main_tab` -> `spawn_remote` -> `Program::Shell` on the in-process testkit server: every lib test that puts an SSH place in a window (`app_tests::ssh_place`, `App::add_server_place`, the connect flow) starts the account's login shell (`-bash`, from /etc/passwd) with the test process's real HOME. Not only remote_terminal_tests.
- BLOCKED-STEP: one `git grep` whose pattern alternation held the word `setsid` — denied by the BASE-14 guard (pattern text taken for a command). Step dropped; the search ran without that word (openpt / forkpty / ptsname / grantpt found the two PTY spawn sites).
- BLOCKED-STEP: a read-only `for ... sed -n` loop over one file — denied by the COST-8 guard; the same lines were read with one `grep -n -B -A`.
- BLOCKED-STEP: one combined read command that also grepped `$TEAM_STATE/capabilities.md` — denied by the permission classifier; the code part was rerun alone and the index was read with the Read tool (the role's reuse check, BASE-16).
- design: testkit-only `ServeOptions.shell_home` in vr-server; `vr_remote::testkit` gives every in-process server an empty home of its own for its login shells; `remote_at_in_process_home` is the one explicit opt-out (remote_guard, which gives the whole process a HOME and reads its `.profile`).
- code: vr-server (ServeOptions.shell_home, Ctx, pty::in_home), vr-remote testkit (ShellHome, remote_at_in_process_home), vr-ide (spawn_here drops ENV/BASH_ENV in unit tests, remote_guard opt-out, 1 lib test), vr-remote tests/pty.rs (1 test); rustfmt --check on the 8 files: exit 0
- check: the one queued `cargo check --workspace --all-targets` ran as a background task (2026-12-08 09:32): Finished, exit 0, no warning; target dir deleted
- notes, capability index line, self-review, rule table (2026-12-08 09:40)

## Root cause
The leak is not in the tests that open a terminal on purpose. It is in what every SSH place does when it gets its connection:

`App::add_ssh` / `App::refill_ssh` -> `App::place_up` (crates/vr-ide/src/places.rs:419) -> `terminal::add_ssh_main_tab` -> `add_server_tab` -> `spawn_remote` (crates/vr-ide/src/commands/terminal.rs:1408, `Program::Shell`) -> vr-server `pty::launch` (crates/vr-server/src/pty.rs:335).

`launch` takes the shell from `/etc/passwd` (`hello::host_info`: the passwd entry wins over `$SHELL`), starts it with `argv[0] = -bash` (a login shell) and gives it the helper's own environment. In a lib test the helper is `vr_remote::testkit`'s in-process server, so that environment is the test process's: `HOME` is the real account home. The login bash runs `~/.profile` -> `~/.bashrc` -> `eval $(ssh-agent -s)`, and the agent leaves the shell's session, so the server's kill of the PTY group never reaches it.

So the `SSH: <target>` tab of every place started one real login shell: `app_tests::ssh_place` (13 call sites in 9 test files), `App::add_server_place` (3 direct callers in lib tests) and the connect flow (`remote::add_place`). SSHA fixed the local panel shell (`$SHELL`), GF5 + GF8 wrapped 18 tests of one file; the other files that add a place were never covered, and no per-test wrapper could cover a helper that every remote test calls.

## Fix: one central guarantee per spawn seam
There are exactly two PTY spawn sites in the workspace (`git grep` for the PTY calls): vr-term `Terminal::spawn_with` (local) and vr-server `pty::spawn` (server). Each now has one seam.

1. **Server shells (the leak).** `vr_remote::testkit` — the only way a lib test gets a server — starts every in-process server with `ServeOptions.shell_home` (new, vr-server feature `testkit`, beside `fs_prefix`): an empty folder made for that server (`ShellHome`, mode 0700, under the temp dir) and removed when its `ServerHandle` is dropped. `pty::launch` gives a login shell `HOME = that folder` and drops `ENV`, `BASH_ENV` and `ZDOTDIR` (`pty::in_home`). A login shell then finds no profile file of the account, whatever shell the account has (bash, zsh, sh). Agents (`Program::Agent`) keep the helper's home: they are not shells and read no profile file.
   - A new test cannot reintroduce the leak: it has no way to start a testkit server without the empty home except by calling the opt-out by name.
   - Opt-out: `testkit::remote_at_in_process_home`, used only by `tests/remote_guard.rs` (`Host::serving_at`). That harness sets `HOME` for the whole process to a temp folder and depends on the shells reading it (`mark_shells_ready` writes `home/.profile`, `HISTFILE`). The opt-out is checked by code: it panics while `HOME` is unset or equal to the account's home from `/etc/passwd`, so it cannot be used to run the real profile.
   - Release behaviour: `shell_home` exists only under the `testkit` feature and is `None` by default; without it `Ctx::shell_home()` is always `None` and the shell gets the helper's own `HOME` as before.
2. **Local terminal children.** `spawn_here` (crates/vr-ide/src/commands/terminal.rs, the one function every local terminal child passes: shell, ssh, `/run`, agent) removes inherited `ENV` and `BASH_ENV` under `cfg!(test)`. With SSHA's default shell `/bin/sh` (not a login shell: reads no file from `HOME`, only `$ENV` when interactive) a unit test's local terminal now reads no start-up file at all, also on a machine that has `ENV` set. A test's own `terminal.env` entry is applied after the removal and still wins. `cfg!(test)` is false in the binary and in the integration tests (`remote_guard` links the non-test lib).

## Every path checked (reading and git grep only)
| Path | Can it run the account's rc files? | Covered by |
|---|---|---|
| Server login shell of a place's `SSH: <target>` tab (`place_up`), of `terminal.new` / `terminal.toggle` / `/run` in an SSH place, of Enter on an exited server tab, of a refill after reconnect | YES — the leak | testkit `shell_home` (all go through `spawn_remote` -> the testkit server) |
| Server agent (`Program::Agent`, fake `claude` / `codex` on PATH) | no: not a shell, `#!/bin/sh` fakes, non-interactive | — |
| Local panel shell (`terminal::spawn`) | no: `/bin/sh` by default in tests (SSHA), never `$SHELL`; no test sets bash (`git grep 'terminal.shell'`: only `/bin/sh`, `/bin/true`) | SSHA + `ENV` / `BASH_ENV` removed in `spawn_here` |
| Local `/run`, AI sessions, account login (`spawn_program*`, `spawn_sized`) | no: a program with argv, no shell | `spawn_here` |
| ssh login tab (`spawn_link_login`), `ssh` command tab | no: `/bin/sh -c 'sleep 30'` stand-in and `#!/bin/sh` shims | `spawn_here` |
| `ai/login.rs` PATH probe (`shell -i -c`, `-l -i -c`) | would, but only `main.rs` gives it `$SHELL`; `AiState` default is `LoginPath::ready`; ai_path_tests pass `#!/bin/sh` scripts | — |
| `Command::new("sh" / "bash" / "/bin/sh")` (orch heavy / watchdog, usage tests, git tests, vr-server procs, vr-remote builds / scripts) | no: all `-c` or a script file, non-interactive, no `-l` / `-i`; `BASH_ENV` unset | — |
| `BASH_ENV` / `ENV` in the environment | unset on this machine; would reach a local `/bin/sh` | removed in `spawn_here` (local) and `in_home` (server shell) |
| remote_guard (integration test) | no: sets `HOME` for the process before any server | unchanged behaviour (opt-out) |
| Servers started without the testkit | none in vr-ide (`git grep 'vr_server::' crates/vr-ide`: only a testdata text) | — |

## Count estimate (48 ≈ ?)
Not measured (no test run). By reading: the files that add a place hold about 250 tests (remote_file 47, remote_ai 35, place_tests 33, remote_lifecycle 27, remote_connect 25, remote_explorer 23, remote_forget 17, remote_search 14, plus single tests in slash, session_view, auto_clear, welcome), of which roughly 200 really attach a live place; each started one `-bash` with the real HOME (a reconnect refill starts another). An agent is left only when that shell lives long enough to reach line 119 of `~/.bashrc` before the test drops its window: 48 of ~200 is about one in four, the tests that wait on server I/O. The drop 52 -> 48 after GF8 wrapped 6 more tests fits that: a wrapped test saves at most one agent, and not every shell leaks. Local shells: 0 (dash, no rc file). Expected after this change: 0, from one cause removed, not from more wrappers.

## Files changed
- crates/vr-server/src/conn.rs — `ServeOptions.shell_home` (feature `testkit`), passed to the context
- crates/vr-server/src/dispatch.rs — `Ctx::with_shell_home`, `Ctx::shell_home`
- crates/vr-server/src/pty.rs — `in_home`, `STARTUP_FILE_VARS`, applied to `Program::Shell` in `launch`; 1 unit test
- crates/vr-remote/src/testkit.rs — `ShellHome`, `start`, `remote_at_in_process_home`, `account_home`
- crates/vr-remote/tests/pty.rs — `started_with`; 1 test
- crates/vr-ide/src/commands/terminal.rs — `spawn_here`: `ENV` / `BASH_ENV` removed under `cfg!(test)`
- crates/vr-ide/src/remote_terminal_tests.rs — `started_with`; 1 test
- crates/vr-ide/tests/remote_guard.rs — `Host::serving_at` uses the opt-out (one call)
- (team file) `.ai-dev-team/capabilities.md` — one line under "vr-remote core"

No manifest or lock change. No file of GF9 (welcome_*) or GF10 (file_index.rs, explorer_*) touched.

## Tests for the gate
Not run here (USER-20, batch mode); compiled by the check.
| Test | Proves | Red without the fix? |
|---|---|---|
| vr-ide lib `remote_terminal_tests::remote_terminal_server_shell_starts_in_a_home_of_its_test_server` | a server shell of a lib test (no `in_clean_home`) was started with a `HOME` that is not the test process's, an existing folder, and without `ENV` / `BASH_ENV` / `ZDOTDIR` (read from `/proc/<pid>/environ`) | yes, deterministic: `HOME` equals the process's |
| vr-server lib `pty::tests::pty_shell_home_replaces_home_and_drops_start_up_file_variables` | `in_home`: one `HOME`, the three variables gone, the rest kept | yes (function absent) |
| vr-remote `tests/pty.rs` `a_testkit_shell_starts_in_a_home_of_its_server_that_the_handle_removes` | the same at the testkit level, and the folder is gone once the `ServerHandle` is dropped (no leftover in the temp dir) | yes |
| vr-ide `--test remote_guard` (existing, 25 tests) | the opt-out keeps the process's `HOME`: `wait_shells_ready` only passes when the shells read `home/.profile` | regression guard for the opt-out |
| existing 18 `in_clean_home` tests | still valid: the child run's shells get the testkit home instead of the child's empty `HOME` (both empty) | — |
Acceptance stays the gate's own measure: `cargo test -p vr-ide --lib` -> run-heavy reports 0 `ssh-agent -s` left.

## Commands run
- `rustfmt --edition 2024 --check <the 8 changed files>` (final code): no output, exit 0 (`qa-artifacts/GF11/fmt.log`, empty).
- `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/GF11/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (once, background task, log `qa-artifacts/GF11/check.log`):
  ```
      Checking vr-ide v0.1.0 (.../.claude/worktrees/ws2b-int/crates/vr-ide)
      Finished `dev` profile [unoptimized] target(s) in 42.37s
  check exit=0
  ```
  `grep -E '^(warning|error)' check.log`: no line. No leftover process reported by run-heavy. `qa-artifacts/GF11/target` deleted after the run.
- No cargo build / test / clippy (USER-20).

## New states (round 3)
The fix adds one resource: the shell home folder of a testkit server.
| Case | Behaviour |
|---|---|
| handle dropped / `end()` / test panics (unwind) | folder removed (`ShellHome::drop`, `remove_dir_all`); test `..._that_the_handle_removes` |
| shell still starting when the folder is removed | it finds no profile file there either; nothing is recreated |
| test process killed before the drop | an empty 0700 folder `vr-testkit-home-<pid>-<n>` stays in the temp dir; a later process with the same pid skips the name (`AlreadyExists` -> next number), never reuses it |
| temp dir not writable | panic with the path: the test fails loudly, no shell starts with the real home |
| opt-out with the real `HOME` | panic before the server starts |

## Deviations / out-of-scope notes
- Not removed: the 18 `in_clean_home` wrappers in remote_terminal_tests.rs. They are redundant now (each reruns its test in a child process) but removing them changes 18 tests I cannot run; proposed as a follow-up once gate rerun 3 shows 0.
- vr-remote's own tests (`tests/pty.rs`, ~25 real shells, `reconnect.rs`, `session.rs` through the testkit) had the same leak under `cargo test -p vr-remote`; the testkit default fixes those too. `vr-server/tests/pty.rs` (its `Program::Shell` opens) and `vr-remote/tests/reconnect.rs:249` build `ServeOptions` themselves, without the testkit, and still start a login shell with the real HOME — outside the lib-test gate and outside this task's files; one line each (`shell_home: Some(<tempdir>)`) would close them.
- Red proof not seen (BASE-3): batch mode and USER-20 forbid the test run; the new lib test is deterministic (it compares the shell's start environment, no timing).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a clean home for server shells in tests | capabilities.md (testkit line), `git grep in_clean_home`, `git grep fs_prefix` | `in_clean_home` is per test and per file (the pattern that failed twice); extended the existing testkit-only `ServeOptions` seam (`fs_prefix` precedent) instead |
| account home from the user database | `vr_server::hello::parse_passwd` | reused in `testkit::account_home` |
| temp folder with cleanup in non-dev code of vr-remote | `tempfile` is a dev-dependency only | 20 lines of std (`ShellHome`) instead of a manifest change |
| read a variable a server program started with | `git grep environ crates` | none; `started_with` added in the two test files (two crates' test code, 10 lines each) |

## Self-review
- Correctness: traced `ssh_place` -> `place_up` -> `spawn_remote` -> `PtyOpen` -> `launch` -> `in_home`: a `-bash` started by a lib test gets `HOME=<temp>/vr-testkit-home-<pid>-<n>`; `~/.profile` is not found; no `ssh-agent`. Agents and release builds unchanged (`shell_home` is `None`).
- Edge cases: see `## New states`; `HOME` present twice is impossible (`retain` then `push`, unit test counts 1); account without a passwd entry: the opt-out guard only needs `HOME` set; default path needs no account lookup.
- Contract conformance: no wire or API contract changed; `ServeOptions` literals all use `..default()` (checked every literal: main.rs, the testkit and the test harnesses), `Ctx::new` signature kept.
- Error handling: folder creation errors panic in test code with the path; removal errors are ignored on purpose (drop).
- Tests: three added, behaviour-level (the started program's environment), listed above; opt-out covered by remote_guard.
- Maintainability: follows the `fs_prefix` testkit pattern and the existing `cfg!(test)` convention of terminal.rs; `started_with` duplicated across two crates' tests (noted in Reuse).
- Performance: one `mkdir` + `rmdir` per testkit server.
- Security: the folder is created with `create` (fails on an existing path or link) and mode 0700; test-only code; no secret in notes or logs.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only the 8 files listed above changed by this task (plus the .snap files of GF9's run); no welcome_* / explorer_* / file_index.rs edit |
| BASE-2 | pass | no protocol or public contract changed; `ServeOptions` gained a `testkit`-only field with a `None` default; all literals use `..default()` |
| BASE-3 | pass | tests written with the code, listed under `## Tests for the gate`; red not seen because USER-20 / batch mode forbid test runs — the lib test is deterministic and the gate is the proof |
| BASE-4 | pass | `## Commands run`: rustfmt check exit 0, cargo check `Finished ... exit=0` (`qa-artifacts/GF11/check.log`) |
| BASE-5 | pass | the cargo check ran through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | comments and notes in English, comments say why (e.g. pty.rs `// Only a shell reads profile files`), none tells bug history |
| BASE-9 | pass | temp folder made with `DirBuilder::mode(0o700).create` (no reuse of an existing path); opt-out refused on the real HOME; nothing secret logged |
| BASE-10 | pass | no test run at all; one compile check |
| BASE-11 | pass | no stash / checkout / reset / file move on the shared tree |
| BASE-14 | pass | the check ran as background task `bwlz70ch1`; the turn ended; no sleep or polling |
| BASE-16 | pass | `## Reuse` table; capability index line added |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | notes created before the first change, `## Progress` lines per step, time from `date` |
| BASE-22 | pass | `shell_home` beside `fs_prefix` (same struct, same `Testkit only:` doc form); `remote_at_in_process_home` beside `remote_at`; test names follow `remote_terminal_*` / `pty_*` |
| BASE-23 | pass | entry paths to a server shell listed in `## Every path checked` (place tab, `terminal.new`, `/run`, restart, refill): all one seam; the lib test goes through `terminal.new`, the vr-remote test through `spawn_pty` |
| BASE-24 | pass | no `git add` / commit / reset; `git diff --cached --stat`: empty |
| BASE-34 | pass | three denied steps recorded as `BLOCKED-STEP` in `## Progress`; none was a write, none retried in another form for the denied effect |
| BASE-35 | pass | USER-4 and USER-20 rows below |
| BASE-38 | pass | rustfmt `--check` only, on the 8 changed files |
| BASE-48 | pass | state claims quote a read: `check exit=0` from the log, `rustfmt exit=0`, `ls qa-artifacts/GF11` after the delete shows only check.log and fmt.log |
| BASE-51 | pass | no temporary mutation or debug line was made (no red-proof mutation: test runs are forbidden) |
| BASE-54 | pass | build output only in `$TEAM_WS/qa-artifacts/GF11/target`, deleted after the check; logs in `qa-artifacts/GF11/` |
| COST-1 | pass | `run-heavy.sh cargo check ...` (the only heavy command) |
| COST-3 | pass | no sleep / pgrep loop; background task with notification |
| COST-8 | pass | reads batched per command, each file edited in one pass, edits with the Edit tool |
| COST-9 | pass | nothing left running: the one background task ended (exit 0); no server, watcher or browser started |
| COST-13 | pass | scratch only in `$TEAM_WS/qa-artifacts/GF11/` (check.log, fmt.log); the draft patch file was removed |
| COST-16 | pass | check output written to `check.log`; only its tail and a grep for warnings / errors were read |
| COST-26 | pass | no test run; related tests are listed for the gate |
| COST-31 | pass | `## Self-review` above |
| COST-37 | pass | the one compiler command went through the wrapper with the target dir the brief names |
| COST-38 | pass | batch mode: code + tests + one queued check; `## Tests for the gate` lists every added test |
| COST-39 | pass | this task removes the leak the wrapper reported (48 `ssh-agent -s`); the check itself left no process (no run-heavy leftover line in check.log) |
| USER-4 "never change the user's own files or settings (~/.bashrc, ~/.claude, ssh config) to make the product or tests work; the fix is in this repo" | pass | diff is inside the repo (8 files) plus team files; `~/.bashrc` neither edited nor read |
| USER-20 "no cargo build/test/clippy per task; at most ONE queued cargo check --workspace --all-targets via run-heavy with CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/GF11/target (delete after)" | pass | exactly one `cargo check` (check.log), target dir deleted; no build / test / clippy |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17 (no dependency, SDK or tool change; std only) · BASE-12 (nothing written outside this repository) · BASE-13 (no untracked file deleted except this task's own scratch: `qa-artifacts/GF11/target`, `testkit.patch`) · BASE-15 (no process stopped; the background task ended by itself) · BASE-20 (nothing removed) · BASE-21 (no secret in any output) · BASE-25 (brief: the gate runs the guard; only rustfmt on the changed files here) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-39 (no shared database, demo data or schema) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser session, outward write or credential) · BASE-31 (no container) · BASE-32 (brief: no decision specific to this task) · BASE-33 (no other system's state relied on) · BASE-36 (single app) · BASE-37 (the replay of the gate's command is gate rerun 3; test runs are forbidden here by USER-20) · BASE-42 (no test parallelism or timeout setting changed) · BASE-43 (no access rule) · BASE-44 (no client flow on a fake adapter) · BASE-45 (no AC-n in the brief) · BASE-46 (no runtime evidence produced here; the gate produces it) · BASE-47 (no computed or shown value changed) · BASE-49 (no program probed with --help) · BASE-50 (developer, not a verifier) · BASE-52 (no user request closed) · BASE-53 (no stored value with a reset time) · BASE-55 (no screen changed) · COST-2 (no test or UI check run) · COST-4, COST-18 (no suite run) · COST-5, COST-7 (no browser, server or page read) · COST-6, COST-19, COST-20 (no screen) · COST-10 (no related run in batch mode; changed files' tests are named for the gate) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI or deploy wait) · COST-15, COST-17 (no snapshot regenerated) · COST-21, COST-24 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flaky test seen) · COST-30 (reviewer rule)
