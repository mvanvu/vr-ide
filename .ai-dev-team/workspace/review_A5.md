# Review A5 (code + security) — commit d4a396a (worktree a5)

## Files read
- crates/vr-ide/src/ai/spawn.rs — read
- crates/vr-ide/src/ai/mod.rs — read (diff + start_program, open_picker, open_tool)
- crates/vr-ide/src/ai/picker.rs — read
- crates/vr-ide/src/ai/restore.rs — read
- crates/vr-ide/src/ai_path_tests.rs — read
- crates/vr-ide/src/main.rs — read (whole file)
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/place_audit_tests.rs — read (MARKERS, LOCAL_STATE, BASELINE, MARKED)
- Followed: commands/terminal.rs `spawn_sized` (remote refusal), place_table.rs (ai rows), W1 e12738d main.rs + detach.rs, 02_threat-model-remote.md SEC-R8/R9/R18/R19

## Findings

[major] crates/vr-ide/src/ai/spawn.rs:369 (`LoginPath::for_launch`) — with W1 merged, every window started from a terminal runs the probe and the login PATH overrides the terminal's PATH
Scenario: W1 (e12738d) re-execs the window as `--detached-window` with `cmd.stdin(Stdio::null())` + setsid (detach.rs `launch`), before main.rs reaches A5's `for_launch()` line. The launcher parent exits before the probe (so no double run), but the detached child has stdin = /dev/null → `is_terminal()` false → the probe runs on every terminal launch. `tool_path` then puts login entries first, ahead of the terminal's own PATH the child inherited. User in a terminal with `nvm use 18`, an activated venv, direnv or a project `bin/` on PATH → runs `vr-ide` → agent resolves `claude`/`node` from the login shell's default instead of what that terminal finds. The notes' contract "a terminal launch probes nothing (its PATH already is the shell's)" no longer holds, and the user's rc files run once more per launch.
Fix (at the merge of master into a5, W1 merging first): decide "launched from a terminal" as `detach::is_child() || detach::on_terminal()` (W1 only detaches when `on_terminal()` was true, and `on_terminal` checks stdin/stdout/stderr — use the same test, not stdin alone). Make `for_launch(from_terminal: bool)` take it as a parameter so a unit test covers both: from_terminal → `ready(None)`, no process started.

[minor] crates/vr-ide/src/ai/spawn.rs:267 — the place-audit exception is labelled "guarded" but no command guard protects it
Scenario: MARKERS define `// place: guarded` as "the command guard keeps a remote window from reaching it". Here nothing guards the call; the real reason is "started once from main before any window has a place". `login_shell_path` and `LoginPath::probe` are `pub`, and their callers are not audited (only the `Command::new` line is), so a future call from a RemoteOk command (e.g. the picker) would pass the audit unnoticed.
Judgment: the exception does not weaken SEC-R8/R9/R18/R19 today — the probe only reads the local login PATH, the value is used only by local agent spawns, and `spawn_sized` refuses any local spawn when `app.is_remote()` (terminal.rs:1099), so a remote window's agent can never start with the local login PATH or a local binary; nothing of it crosses the wire (SEC-R19). It is justified but mis-scoped.
Fix (either): move `login_shell_path` into `ai/login.rs` (already on LOCAL_STATE, already holds a `Command::new` for the login launcher) and drop the MARKED row; or keep the marker but make `login_shell_path`/`probe` `pub(crate)` and reword the comment to the true reason. Preferred: the move, so no new exception exists.

[minor] crates/vr-ide/src/ai/spawn.rs:318 (`parse_probe`) — a banner printed without a trailing newline hides the start marker
Scenario: an rc file runs `printf 'Welcome'` or `echo -n …` → the line reads `Welcome__VR_IDE_PATH_START__` → no exact match → `None` → the desktop launch silently falls back to the session PATH (the original bug, no notice).
Fix: script `printf '\n%s\n' START; printenv PATH; echo END` (leading newline), or accept a line that `ends_with(PATH_START)`.

[minor] crates/vr-ide/src/ai/spawn.rs:383 (`LoginPath::get`) — a timed-out or failed probe is cached as `None` for the whole run with no notice; the first picker open in the first 3 s blocks the UI thread up to 3 s
Scenario: slow rc (conda + nvm + prompt framework) > 3 s → for this whole run the picker says "No AI tool found on PATH", exactly the reported symptom, with nothing pointing to the cause.
Fix: on `None` from a started probe, one warning ("login shell PATH not read: timeout/no output; agents use vr-ide's own PATH").

Checked, no finding: `$SHELL` is the user's own env (same trust as the user; non-absolute refused); stdin /dev/null + setsid (no ctty, no stop on `/dev/tty`, no prompt can block); bash/zsh/fish/dash accept `-l -i -c`; csh/tcsh reject the combination → no markers → `None` (safe); a shell ignoring `-i` just misses `.bashrc` additions; group kill happens before reaping so the pgid cannot be reused; reaper thread prevents zombies; output capped 256 KiB; `VR_IDE_*` removed; relative/empty entries dropped and `absolute_path` reapplied before the agent env (SEC-8); `--tui` from a terminal → no probe; probe started once (main only; restore uses OnceCell, `get` uses OnceLock). Tests: no test runs the real `$SHELL` or `for_launch`; fake shells write only under their tempdir; state dirs are tempdirs; `~/args` and `~/cwd` are absent from the real home.

## Rule check A5
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to ai/{mod,picker,restore,spawn}.rs, main.rs, lib.rs, place_audit_tests.rs, new test file; each needed |
| BASE-3 | pass | red-proof-picker.out (picker.rs at bf4a009 fails ai_path_tests.rs:147) |
| BASE-4 | pass | test-ai-path.out, test-ai.out, test-place-audit.out, guard.out present |
| BASE-9 | pass | fixed argv, no workspace input, cwd HOME, own session, timeout + group kill, output cap, internal vars removed |
| BASE-12 | pass (incident) | earlier version wrote ~/args, ~/cwd; both now absent; current test writes only under tempdir (ai_path_tests.rs:236-262) |
| BASE-16 | pass | reuses spawn::resolve, absolute_path, internal_vars, session::home_dir, vr-git setsid pattern |
| BASE-22 | fail (minor) | marker category does not match its definition — finding 2 |
| BASE-23 | pass | picker, session start, account login, restore each tested |
| BASE-25 | pass | guard.out exit 0 |
| BASE-35 / USER-4 | pass | no rc, .desktop or session PATH changed; vr-ide reads the login PATH itself |
| USER-7 / BASE-37 | pass | repro-before/after.out on real debug builds, desktop-env rows 0 → 2 accounts |
| D79 | pass | accounts store and per-account env unchanged; rows/starts proven |
| SEC-8 | pass | `tool_path` drops non-absolute entries; test `tool_path_puts_the_login_shell_first_and_drops_relative_entries` |
| SEC-R8 | pass | local agent spawn refused in a remote window (terminal.rs:1099); probe only at launch |
| SEC-R9 | pass | no remote state read or used by the probe |
| SEC-R18 / SEC-R19 | pass | login PATH never reaches the helper; remote agents use server PATH (vr-server) |
| W1 interaction | fail (major) | finding 1 |

## Verdict
CHANGES_REQUESTED — finding 1 (major) must be fixed when a5 merges master after W1; findings 2–4 are minor (2 preferably by moving the probe into ai/login.rs so no new audit exception exists).

## Round 1 re-check (uncommitted diff on 5406a70 = master + W1)

Files read: ai/login.rs, ai/spawn.rs, ai/mod.rs, ai/picker.rs, event_loop.rs, main.rs, place_audit_tests.rs, ai_path_tests.rs (all read). Targeted run: `cargo test -p vr-ide --lib -- ai_path place_audit` → 21 passed, 0 failed, 1.11 s.

1. W1 interaction — fixed. main.rs:119 passes `detach::is_child() || detach::on_terminal()`; `become_child` runs at main.rs:60, before this line, so the detached window process counts as a terminal launch. `for_launch(true, …)` returns `ready(None)` without starting a process. Test `for_launch_probes_only_without_a_terminal` uses a recording shell to show no shell ran. A launch with stdin from /dev/null but a tty on stdout counts as a terminal launch (r1-repro row 4), which is consistent with W1's own test.
2. Place-audit exception — fixed. The probe now lives in `ai/login.rs` (on LOCAL_STATE) as `pub(crate)`; `LoginPath::probe` is `pub(crate)`. The `// place: guarded` line and the MARKED row are gone (`[("git.rs", 2)]`). Audit 11/11 green.
3. Banner without a trailing newline — fixed both ways: the script prints `printf '\n%s\n' START` and `parse_probe` accepts a line ending with the marker. Covered by its test.
4. Failure notice and waits — fixed. `login_shell_path` returns `Err(reason)`; `login_path_notice` warns once (flag `login_path_noticed`) and is cheap on every pass (`try_get` → `try_lock`). The picker builds with `agent_path_now` and never joins. While the probe still runs it gets `path_pending`, and `sync` reads the rows again once the probe has ended (within STORE_CHECK). Session start, account login and restore go through `get()`, which waits at most the 3 s timeout and only while a probe runs.

Locking and the hang:
- `get()` checks the value, takes the probe mutex, checks again, then joins or sets `Err("")` when there is no probe. A default `LoginPath` now gets an answer at once, so the old wait on a OnceLock nobody owned is gone.
- The joined thread (`login_shell_path`) never touches the `LoginPath`, so there is no deadlock. The join is bounded by `recv_timeout`, followed by the group kill.
- `try_get()` uses `try_lock`. Its guard is dropped at the end of the `let finished` statement, before it calls `get()`. It calls `get()` only once the probe thread has finished (or when there is no handle), so that join returns at once. When another thread holds the lock, it returns `None` (pending) without waiting.
- So the UI thread never waits behind a join from the picker, sync or notice path. The only waits are the bounded, intended ones in start, login and restore.

`bounded()` (60 s): it runs the body on a worker thread. A panic is re-raised through `resume_unwind` and a timeout fails the test. On a timeout the worker is leaked until the test process exits; that is acceptable for a test guard and it changes no parallelism or CI setting (BASE-42 n-o).

Overlap: event_loop.rs gains one 4-line block next to `picker::sync`. A4a's +4 lines in `background_pass` are a textual conflict only, with no semantic overlap.

New findings: none.

| Rule | Result | Evidence |
|---|---|---|
| W1 interaction | pass | main.rs:119, for_launch test, r1-repro.out |
| BASE-22 | pass | no place-audit exception; probe in LOCAL_STATE ai/login.rs |
| BASE-3 | pass | r1-red-proof.out (for_launch, banner) |
| BASE-14 | pass | the hang was found and fixed; tests bounded |
| BASE-25 | pass | r1-guard.out exit 0 |
| SEC-8 / SEC-R8 / SEC-R19 | pass | unchanged from round 0 |
| USER-7 | pass | r1-repro.out on the merged build |

APPROVED
