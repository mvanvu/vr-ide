# Review R34: guard foundation (code + security)

Scope: `git -C .claude/worktrees/r34 show HEAD` (274ccfc). Ran `cargo test -p vr-ide --test remote_guard`: 5 passed, 0 failed (1.49 s).

## Files read
- crates/vr-ide/src/place_audit_tests.rs: read
- crates/vr-ide/tests/remote_guard.rs: read
- crates/vr-ide/src/lib.rs: read (+2 lines, declared deviation)
- Followed: vr-core/src/fence.rs (panic text), place.rs (`fence_allowed`), vr-config/src/paths.rs, commands/registry.rs (`all_commands`), commands/file.rs (`open`), commands/terminal.rs (`spawn`, fallback `/bin/sh`)

## Findings

[major] crates/vr-ide/tests/remote_guard.rs:402-404, 449 — late effects of a step are thrown away or never read
Scenario: a command starts a worker (git refresh, index, search, AI spawn) that reaches the fence or writes the decoy after the step's single `tick`. Its violation goes into `VIOLATIONS` after `take_violations()` at 435. The next step clears it unread at 402 (`let _ = take_violations();`). A decoy write or spy line that lands between two steps goes into the next step's fresh `before` snapshot (403) and spy cursor (404), so it is never reported. Anything after the last step is never checked at all. Today the window has no folder, so few commands start workers. Once R35 adds the folder this becomes a silent false pass.
Fix: report leftovers, never clear them (e.g. "after <previous step>: …"). Take the decoy snapshot once per test and compare every step with that pristine copy. Keep one spy-log cursor across steps. Add a settle (tick until idle or a short bounded wait) and a final check after the loop.

[major] crates/vr-ide/tests/remote_guard.rs:65-97, 269-271 — the spy cannot see a local program it does not know
Scenario: in a remote window, code spawns by name a program that is not in `SPIED` (`rsync`, `update-desktop-database`, `xdg-mime`, a new tool from R24-R27). The real PATH is gone, so the spawn fails with ENOENT. The spy logs nothing, `/proc` has no child, and the sweep passes. In production the same program would run locally. The comment at 65 ("cannot run either") explains why nothing ran in the test, but that does not detect anything. SEC-R8's "no local spawn (spy)" is only true for 30 listed names.
Fix: before replacing PATH, list every executable name in the original PATH directories and link each one to the spy. Then any spawn by name is recorded. Keep `SPIED` only as a fallback when PATH is empty.

[major] crates/vr-ide/tests/remote_guard.rs:191-195, 581-629 — two alarms have no self-test, and one fails open
Scenario: `children()` returns an empty list when `/proc/self/task` or `.../children` cannot be read (`let Ok … else return/continue`). On a kernel without CONFIG_PROC_CHILDREN, the check for an absolute-path child (for example the `/bin/sh` fallback at commands/terminal.rs:968) silently disappears. The self-test has no step for the `/proc` check, and none for a fence violation raised on a non-main thread, which the brief and the module doc (line 8) both claim.
Fix: add self-test steps for (a) `Command::new("/bin/sleep").arg("5").spawn()`, kept alive during the step, so the alarm must report "a local child process", and (b) `std::thread::spawn(|| vr_fs::ops::create_file(decoy/x)).join()`, so the violation must be recorded. Make `children()` panic when `/proc/self/task/*/children` is missing, so the check fails closed.

[minor] crates/vr-ide/tests/remote_guard.rs:53-54 — `file.open` is skipped with no argument too
Scenario: R23 owns only `file.open <path>`. `file.open` with no argument only opens a prompt (commands/file.rs:574-583), and that path is never swept. The skip list is wider than needed.
Fix: skip only `(id, CmdArgs::Path)` for `file.open`, for example with a `PENDING` row that names the argument kind.

[minor] crates/vr-ide/src/place_audit_tests.rs:266 — markers are matched on the raw line and are not counted
Scenario: `notice("… // place: fenced …"); std::fs::write(p, b)` is exempt because the marker sits inside a string literal. Also, any number of new marked lines pass without a baseline change. Code review is the only control, and in R35 strict mode the marker is the only way out.
Fix: test for the marker on the comment part only (the text after the `//` that `code_of` cut). Keep a per-file count of marked lines as a second ratchet, or a test that lists every marked line.

[minor] crates/vr-ide/src/place_audit_tests.rs:242-257 — a `#[cfg(test)]` that never closes can hide the next impl
Scenario: `#[cfg(test)]` on a last struct field without a trailing comma leaves `pending_test` on. The closing `}` neither opens a block nor ends in `;` or `,`. The next `impl X {` is then taken as the test item and its whole body is skipped. rustfmt adds the comma today, so this is not reachable yet.
Fix: turn `pending_test` off when a line's closes exceed its opens, or skip only the attribute's own item.

[minor] crates/vr-ide/src/place_audit_tests.rs:15-34, 359 — known scanner limits (worth noting for R35)
- Imports of single names: after `use std::fs::write;` (or `use std::process::Command as C;`), each call `write(p, b)` or `C::new(..)` is not a hit. Only the import line counts once. No audited file does this today. Flag `use std::fs::<fn>` and `use std::process … as` as their own hits.
- The ratchet allows counts up to the original baseline (`>`), not up to the current count. Lowering a count and then adding a new unmarked line passes. This is declared and R35 makes it strict.

[minor] crates/vr-ide/tests/remote_guard.rs:136-166 — the snapshot sees writes only
Scenario: AC-R17 says "read or written". A raw `std::fs`/`is_dir`/`canonicalize` read of a decoy path in vr-ide leaves the snapshot unchanged, and the plan sends such reads to the audit only ("Limit, stated plainly"). A cheap run-time read check for R35: give decoy files and names that exist only locally a marker (`LOCAL-ONLY`), and fail when the rendered buffer or the notices contain it.

## Item 1-4 answers
- Audit: all 18 plan patterns are present and each has a scanner test. Comments, literals and raw strings are blanked correctly. A call inside a `macro_rules!` body or a macro argument is code and gets counted. LOCAL_STATE matches the plan list (with `theme.rs` and `theme/` and `ssh/` as a folder). It is enforced to exist, and a baseline row cannot name a LOCAL_STATE file. I checked the baselines by hand against grep on 19 files (e.g. explorer.rs 15, slash.rs 10, app.rs 3, changes.rs 105) and they are the real counts. A new file with hits fails at baseline 0.
- Sweep enumeration: `registry::all_commands()` (the same `GROUPS` that `find`/`run_command` use) and `SLASH_COMMANDS`. Both come from the registries, not from a hand-written list. The skip rows name R23/R24 as the brief says (file.open wider than needed: see above).
- Isolation: HOME, XDG_*, VR_IDE_CONFIG_DIR/STATE_DIR, PATH and SHELL point into a tempdir, set under `LOCK` before any window. `fence_allowed()` resolves into the temp HOME, and the server lives in a temp prefix. I found no path to the real `~/.local/state` or to user files. (Nit: the SAFETY note says earlier windows' threads are ended, but `close` does not join workers.)
- False passes from "no folder": real. With `Workspace::empty()`, every command that works on the roots (explorer, search, git, workspace save) does nothing, and explorer actions are not swept. This does not weaken the foundation itself: the harness carries over. But R35's row does not say that the window must hold the server folder in its `Workspace`. The leader should add that to R35 (after R28/R22). Until then, AC-R17 is verified at skeleton scope only. The first finding becomes real at that point.

## Rule check R34
| Rule | Status | Evidence |
|---|---|---|
| AC-R17 | pass (skeleton) | sweeps over registry and slash table, decoy unchanged, file ops reach the server copy; 5 passed in my run. Full scope R35 (folder in window, explorer actions) |
| SEC-R8 | fail | the spy misses unknown names; late violations and writes are dropped; the /proc and cross-thread alarms have no self-test (3 majors above). Audit part passes |
| BASE-1 | pass | row files + 2-line `mod` in lib.rs, declared |
| BASE-2 | pass | patterns, LOCAL_STATE and markers match plan layer 4 verbatim |
| BASE-3 | pass | red proofs listed in notes (empty baseline, guard2 sweep red, place.rs mutation) |
| BASE-4 | pass | outputs in notes; my run matches |
| BASE-16 | pass | reuse table; testkit/fence/place reused |
| BASE-50 | pass | review read-only; one allowed test command run |

CHANGES_REQUESTED

## Fix round 1 re-check
Scope: `git -C .claude/worktrees/r34 diff HEAD` (remote_guard.rs, place_audit_tests.rs); notes "## Fix round 1". Ran `cargo test -p vr-ide --test remote_guard`: 7 passed, 0 failed, 31.45 s.

### Files read
- crates/vr-ide/tests/remote_guard.rs (round diff): read
- crates/vr-ide/src/place_audit_tests.rs (round diff): read

### Earlier findings
- Major 1 (late effects): fixed. There is one pristine snapshot and one spy cursor per test. Leftovers are reported "after <step>" and never cleared within a test. `finish()` runs in all three sweeps. remote_guard_reports_late_effects_of_a_step proves the decoy, spy and fence channels.
- Major 2 (spy blind to names it does not know): fixed. `programs_on(ORIGINAL_PATH)` links every executable name to the spy, and the script sits outside the spy folder. A self-test step uses a name on PATH that `SPIED` does not list.
- Major 3 (alarms without self-tests, /proc failing open): fixed. `children_at` panics when it cannot read (the race with an ending thread is handled). A should_panic test covers that. There are self-test steps for a fenced call on another thread and for a live `/bin/sleep` child.
- Minors: `file.open` is skipped only with a path. Markers count only in the `//` comment (`code_of` returns it) and against the new `MARKED` ratchet. The rows test checks both tables. The cfg(test) "closes > opens" exit is correct and tested. Minors 7 and 8 are deferred to R35 by the leader, which is acceptable.

### Point 1: is a 60 ms settle enough?
Per step, 60 ms only decides which step a late effect is reported against. Because leftovers carry forward, a worker from any step except the last few is still checked by the next steps, which add up to seconds. The window that stays open is the tail of each test:
- `finish()` waits only 60 ms. An effect from the last step's worker that lands after that is not seen by this test.
- The next test's `Machine::new` (`let _ = take_violations();`) then drops any late fence violation unread. A late decoy write or spy line lands in a temp dir that is already deleted.

On a loaded machine, a git or index worker can take longer than 60 ms. So the per-step settle is fine, but the final wait is a bound on time, not on quiescence.

[minor] crates/vr-ide/tests/remote_guard.rs `Sweep::finish` and `Machine::new` (`let _ = take_violations()`) — the last step's worker can outlive the final check
Scenario: the last step of a sweep starts a worker that hits the fence after 60 ms (a loaded CI runner). `finish()` has already returned, and the next test's `Machine::new` clears the violation, so nobody sees it. Today the window has no folder, so the last commands (`terminal.*` / workspace commands) start no such worker. This becomes reachable in R35.
Fix (cheap, once per test): in `finish()`, wait until the thread count in `/proc/self/task` is back to its value from `Sweep::new` (bounded, e.g. 5 s), then check. In `Machine::new`, panic with the leftover violations instead of clearing them. Add this to R35's row together with "the window holds the server folder".

[minor] crates/vr-ide/tests/remote_guard.rs alarm self-test, `.expect("a program on PATH that the fallback list does not name")` — on a minimal CI PATH where every program is in `SPIED`, the self-test fails for a reason unrelated to the guard. Fix: fall back to a temp dir added to the original PATH that holds one dummy executable (`vr-guard-probe`).

### Point 2: renamed round-0 table heading
Fine. The round-0 table stays as history under a heading that says it is superseded. The current `## Rule compliance` table covers every rule ID (AC-R17, SEC-R8, BASE, COST), and the checker passes on it (`fix1-notes-check.log`). Checking a superseded table would only report stale rows.

### Rule check R34 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-R17 | pass (skeleton) | the sweeps include `file.open` with no argument; file ops reach the server copy; 7 passed in my run. Folder-in-window scope is R35 |
| SEC-R8 | pass | late effects reported; every PATH name goes to the spy; /proc fails closed and is self-tested; off-thread violation self-tested; marker and MARKED ratchet. The tail window above is minor, for R35 |
| BASE-1 | pass | only the two files the findings name |
| BASE-3 | pass | red proofs fix1-red.log, fix1-audit-red2.log, mutations M1-M3c listed |
| BASE-4 | pass | outputs in notes; my run matches (7 passed) |
| BASE-50 | pass | review read-only; one allowed test run |

APPROVED
