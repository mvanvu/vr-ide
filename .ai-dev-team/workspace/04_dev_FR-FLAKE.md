# FR-FLAKE vr-git flaky test under load (ETXTBSY at worker.rs:78)

Progress:
- 1. Read CI log (`qa-artifacts/REL-FIX/ci.log` l.647-670), `crates/vr-git/tests/worker.rs`, `crates/vr-git/tests/common/mod.rs`, every write-then-exec site in vr-git.
- 2. Forced interleaving + stress test written; red 10/10 on the old pattern (and 5/5 on a temp-file + rename variant).
- 3. Shared helper `common::write_executable` fixed; green 10/10 (300 rounds each); five call sites moved onto it.
- 4. Related run, clippy, guard, CI-like workspace run: see Commands.

## Root cause
- Symptom: `crates/vr-git/tests/worker.rs:78` is the `.unwrap()` of `Repo::discover_with(...)` in `slow_for`; discovery is the first exec of the freshly written `shim/git` script, and it failed with `Io("Text file busy (os error 26)")`.
- `slow_for` wrote the shim with `std::fs::write` (open O_WRONLY|O_CLOEXEC, write, close) and then executed it. While that write descriptor is open, any other thread of the same test process that spawns a child (other tests in `worker.rs` spawn git constantly) copies the descriptor table into the child. The copy stays open in the child until the child execs (O_CLOEXEC only closes it at exec). Linux refuses `execve` of an inode whose write count is non-zero (`deny_write_access` -> ETXTBSY), including a `#!` script. So if a sibling fork lands inside the few microseconds the shim is open, the shim's exec fails until that child reaches its own exec. Isolated reruns (9/9 x3) pass because the window needs many concurrent forks; the full CI run gives that load.
- Evidence (forced interleaving, scratch test, removed afterwards): open the file for writing, let another thread fork a child that waits 1 s before exec (`pre_exec` sleep), close the file, chmod, exec it -> `Err(Os { code: 26, kind: ExecutableFileBusy, message: "Text file busy" })`; the same exec after the child has exec'd -> `Ok(exit 0)`. Deterministic, 1/1.
- Why the brief's alternatives do not work: O_CLOEXEC is already set by Rust std and cannot cover the fork-to-exec window; writing to a temp name and renaming keeps the same inode, so the inherited descriptor still blocks exec — measured red 5/5 with that variant (`qa-artifacts/FR-FLAKE/rename_variant5.log`). Linux 6.8 has no O_CLOFORK.
- Product code is unaffected: vr-git `src/` never writes a file it later executes. It spawns only the resolved system git (`src/cmd.rs`); the only executable written in `src/` is the unit test `cmd.rs::find_git_skips_relative_and_empty_path_entries`, whose shim is never executed (the test asserts `find_git` does not return it). The race needs a writable fd of the exec'd file in the spawning process, which only the test harness creates.

## Change
- `crates/vr-git/tests/common/mod.rs`: new `pub fn write_executable(path, text)` — writes the text to a sibling `<path>.src`, has a `cp` child process create `path` (so the write descriptor of the executable exists only in that child, which has exited before the function returns), removes the sibling, chmods 0755 by path (no fd). `Fixture::marker_script` uses it.
- Call sites moved onto the helper (all write-then-exec sites in vr-git tests):
  - `crates/vr-git/tests/worker.rs` `slow_for` (the failing test's shim)
  - `crates/vr-git/tests/place.rs` `twin()` shim
  - `crates/vr-git/tests/security.rs` `shim_dir()` shim and `git_in_the_repo_is_never_run_from_a_relative_path_entry` planted script (a must-never-run script: ETXTBSY could have hidden a regression there, so it gets the helper too)
  - `crates/vr-git/tests/exec.rs` `the_driver_list_read_honours_the_call_timeout` fake git
  - `common::Fixture::marker_script` (used by `exec.rs`, `security.rs` x4)
- Not changed: `crates/vr-git/src/cmd.rs:793` (unit-test shim that is never executed).
- New test binary `crates/vr-git/tests/shim.rs::executables_written_while_other_threads_fork_always_run`: 16 threads fork children that hold all inherited descriptors for 5 ms before exec, while the test writes 300 scripts with `common::write_executable` and runs each. Separate binary so the fork load does not disturb the timing tests of other binaries. Runs in ~0.5 s.

## Red -> green proof (BASE-3)
- Red (old helper body `std::fs::write` + `set_permissions`, same as the old call sites): 10/10 runs fail, at rounds 9, 50, 20, 8, 10, 18, 19, 0, 53, 17 of 300, each `Err(Os { code: 26, kind: ExecutableFileBusy, message: "Text file busy" })` — `qa-artifacts/FR-FLAKE/red_stress10.log`, first full run `red_first.log`.
- Rename variant: 5/5 red (rounds 2, 7, 2, 36, 68) — `rename_variant5.log`.
- Green (cp child): 10/10 runs pass, 300 rounds each, 0.51-0.55 s — `green_stress10.log`.
- Scratch forced-interleaving test added to `shim.rs` from a copy (`qa-artifacts/FR-FLAKE/shim.rs.keep`) and removed with `cp` back + `cmp` (printed `shim-restored`); the red helper body was restored the same way (`common_red.rs`, `common-restored`) before the fix.

## Same pattern elsewhere (listed, not fixed — other crates)
Files that write a script and chmod it executable with `std::fs::write` (+ `set_permissions`) in-process, then run it — same exposure when other threads of the test process spawn children:
- vr-remote: `tests/common/mod.rs:202`, `:932` (`set_mode(..., 0o755)` helper), `tests/install.rs` (`set_mode` helper, l.63/901), `tests/e2e_install.rs:256`, `tests/reconnect.rs:1276` (fake ssh), `tests/fetch.rs:39` (fake curl), `src/builds.rs:1472`, `:1545` (unit tests)
- vr-server: `tests/pty.rs:84` `write_exec`, `src/hello.rs:365`, `tests/git.rs:172`, `:442`, `:631`, `tests/drop.rs:73`
- vr-ide: `src/desktop_tests.rs:58` `fake_exe` / `:276` `write_executable`, `src/git_tests.rs:739` `shim_git`, `src/reload_tests.rs:67`, `src/remote_git_tests.rs:1748`, `src/links_tests.rs:417`, `:699`, `src/cleanup/cat/projects_tests.rs:950`, `src/cleanup/cat/qc_tools_tests.rs:42`, `src/remote_lifecycle_tests.rs:797`, `src/cleanup/cat/tools.rs:1107`, `src/cleanup/cat/mod.rs:962`, `src/cleanup/cat/docker.rs:918`, `tests/remote_guard.rs:842`, `:845`
- vr-core: `src/document.rs:1459`, `:1491` (may be directories; not checked)
(Found by grep for files holding a `#!` script and a `from_mode(0o7..)`/`set_mode(.., 0o755)`; each site not individually confirmed to be exec'd.)

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a write-executable helper safe against fork inheritance | `$TEAM_STATE/capabilities.md` (grep ETXTBSY / write-then), `grep -rn "fn write_exec\|fn set_mode\|fn shim" crates` | none safe; vr-ide `desktop_tests.rs::write_executable` and vr-server `pty.rs::write_exec` have the same race; new `crates/vr-git/tests/common/mod.rs::write_executable` |

## Failure cases
- ETXTBSY from exec of a file whose write fd is still open in a child forked by another test thread: test `crates/vr-git/tests/shim.rs::executables_written_while_other_threads_fork_always_run`
- Product code spawning a file it wrote while another thread forks: n-a: vr-git `src/` never writes a file it executes (see Root cause).
- Crash halfway through writing the executable: n-a: test fixture in a temp dir; `cp` either fails (assert) or the file is complete before it is chmod'ed and run.

## Self-review
- Oracles unchanged: no retry, no sleep as fix, no `#[ignore]`; the failing test's assertions are untouched.
- The `.src` sibling is removed before return, so no directory listing or PATH lookup sees it; `security.rs` planted file lives in the work tree only between write and remove (before git runs).
- `cp --` with a `.src` path built from `path`: no option injection.
- `unsafe` in `shim.rs` only wraps `pre_exec` with a nanosleep closure (async-signal-safe), as `src/cmd.rs` does for `setsid`.

## Commands run + result (logs in `.ai-dev-team/workspace/qa-artifacts/FR-FLAKE/`)
- Red: `cargo test -p vr-git --locked --test shim -- --exact executables_written_while_other_threads_fork_always_run` x10 on the old helper -> 10/10 `FAILED`, `Text file busy` (red_stress10.log)
- Green: `cargo test -q -p vr-git --locked --test shim` x10 -> 10/10 `ok. 1 passed` (green_stress10.log)
- Related `run-heavy.sh cargo test -p vr-git --locked` -> rc=0: lib 30 passed; bench 0 passed 1 ignored; exec 10; place 3; read 14; security 29; shim 1; worker 9 passed; 0 failed (related.log)
- `run-heavy.sh cargo clippy -p vr-git --all-targets -- -D warnings` -> rc=0 (clippy.log)
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (as written, via run-heavy.sh) -> rc=0 (guard.log)
- `rustfmt --edition 2024` only on the six changed/new test files
- CI-like `run-heavy.sh cargo test --workspace --locked --no-fail-fast -- --skip remote_guard_` -> rc=0; 87 test binaries, 3713 passed, 0 failed, 25 ignored; no `Text file busy` (ci.log)
- Nothing left running: all commands foreground or finished background tasks; the stress test joins its forker threads.

## Files changed
- `crates/vr-git/tests/common/mod.rs` (helper + `marker_script`)
- `crates/vr-git/tests/worker.rs`, `crates/vr-git/tests/place.rs`, `crates/vr-git/tests/security.rs`, `crates/vr-git/tests/exec.rs` (call sites, unused `PermissionsExt` imports dropped)
- `crates/vr-git/tests/shim.rs` (new regression test binary)
- Deviations: brief suggested temp-name + rename or O_CLOEXEC; both measured/argued ineffective (see Root cause); used a writer child process instead.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | stress test red 10/10 on old helper, green 10/10 after fix; forced interleaving red 1/1 (scratch) |
| BASE-11 | pass | no checkout/restore/stash/switch/reset used; undo only by `cp` from copies |
| BASE-14 | pass | long runs as background tasks, no polling |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard run exactly as written, rc=0 |
| BASE-38 | pass | rustfmt only on the six vr-git test files changed |
| BASE-51 | pass | scratch test and red helper body restored by `cp` + `cmp` (shim-restored, common-restored) |
| BASE-54 | pass | logs and copies only in `qa-artifacts/FR-FLAKE/` |
| COST-26 | pass | related `cargo test -p vr-git` + one CI-like workspace run at the end |
| COST-31 | pass | `## Failure cases` written before the fix, test named |
DONE FR-FLAKE
