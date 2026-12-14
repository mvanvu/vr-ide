# FR-CI CI red on master: askpass_child::a_child_of_another_process_than_the_master_exits_1_without_output

- Files changed: crates/vr-ide/tests/askpass_child.rs (test only; no product code changed)
- Tests added/changed: crates/vr-ide/tests/askpass_child.rs::a_child_of_another_process_than_the_master_exits_1_without_output (master is now a live sibling `sleep`, not pid 1)
- Deviations from the plan: none.
- Out-of-scope issues noticed: none that need a change. `AskpassServer::register` accepts any master pid, including 1; the product only ever registers the pid of an ssh it spawned (always > 1), so no fix.

## Progress
- Read crates/vr-ide/tests/askpass_child.rs and crates/vr-ide/src/ssh_conn/askpass.rs (`parent_of`, `parent_below`, `runs_below`, `AskpassServer::admit`).
- Product file list that decides whether a peer descends from the master: crates/vr-ide/src/ssh_conn/askpass.rs (only). crates/vr-ide/src/ssh_conn/askpass_child.rs is the client side (it sends the request and makes no ancestry decision).
- CI log of job 152097555916 saved to `$TEAM_WS/qa-artifacts/FR-CI/ci-job.log`: the panic is at tests/askpass_child.rs:96:9, called from line 192. The other 7 tests in the file pass.
- Hypothesis H1 (confirmed below): the test registers pid 1 (init) as the master. `admit` sees that the peer's parent (the test process) is not the master and calls `runs_below(test_pid, 1)`. That function follows stat parents for at most `MAX_HOPS` = 8 levels and returns true when it meets the master. pid 1 is an ancestor of every process. On a shallow process tree (CI: test -> cargo -> step shell -> Runner.Worker -> Runner.Listener -> ... -> systemd) it is met within 8 hops, so the request is reported as `PromptClass::JumpHost` and reaches `poll`. Locally under cargo and run-heavy the tree is deeper than 8 hops, so the walk gives up and the request is closed. The test was green by tree depth, not by design.
- Reproduced (BASE-37), then fixed the test, proved the new oracle red against a product mutation, and ran green in three tree shapes.

## Cause
The test's assumption was wrong, and the product has no defect. The test treated pid 1 as "a process the asking child does not descend from". Every process descends from init. The product reports a peer whose parent runs at most `MAX_HOPS` levels below the registered master as a jump-host prompt (SEC design: reported, never answered, see `a_peer_far_below_the_master_or_outside_it_is_closed` in askpass_tests.rs). So on the CI runner's shallow tree the product classified the request correctly as below the master, and the test's oracle "nothing reaches poll" failed. Locally the refusal held only because the test ran more than 8 processes below init. These hypotheses from the brief were excluded: pid namespace and /proc visibility (the stat walk works; the outcome depends only on depth), reparenting or races (the outcome is deterministic per depth: 0/1 extra layer fails every time, 2 layers passes), yama/ptrace (the stat walk needs no ptrace).

## Evidence
- Shallow tree like CI (`systemd-run --user --pipe --wait`, ancestry test -> systemd --user -> init), old test:
  `panicked at crates/vr-ide/tests/askpass_child.rs:96:9: a refused request reached poll` / `test result: FAILED. 0 passed; 1 failed`
- Depth threshold, old test, the same binary run directly from the tool shell plus N non-exec `sh -c` layers:
  `wrappers=0: FAILED` · `wrappers=1: FAILED` · `wrappers=2: ok` (the flip happens at the 8-hop limit of `runs_below`)
- Under `run-heavy.sh cargo test` (deep tree), old test: `ok. 8 passed` (the local false green).

## Fix
The test registers as master the pid of a live `sleep 30` that the test process spawned. That process is a sibling of the asking child, so it is neither its parent nor any of its ancestors. `runs_below` walks from the test process up to init and never meets it, at any tree depth. The oracle is unchanged (`finish` still asserts that nothing reaches `poll`, and `assert_refused` still checks exit 1 with empty stdout and stderr). It is stronger than before: the refusal no longer depends on tree depth, and the test also asserts that the registered master was still alive when the request was refused, so a "master gone" shortcut cannot make it pass. The `sleep` is killed and reaped in the test.

## Tests / commands (trimmed)
- Red proof of the new oracle (BASE-3/BASE-51): copied crates/vr-ide/src/ssh_conn/askpass.rs to `$TEAM_WS/qa-artifacts/FR-CI/askpass.rs.orig`, then mutated `runs_below` to `if master > 0 { return true; }` (a product that reports a non-descendant):
  `test a_child_of_another_process_than_the_master_exits_1_without_output ... FAILED` / `panicked at crates/vr-ide/tests/askpass_child.rs:96:9: a refused request reached poll` / `FAILED. 7 passed; 1 failed`
  Restored with `cp` back; `cmp` gives identical (`restored-identical`); `git diff --stat` shows no change in askpass.rs.
- Green, `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide --test askpass_child --locked`: `test result: ok. 8 passed; 0 failed`
- Green, the same binary from the plain tool shell, run 20 times (the depth that failed before): `20 x test result: ok. 8 passed; 0 failed`
- Green, the same binary in a shallow systemd --user service (the CI-like depth), run 10 times: `10 x test result: ok. 8 passed; 0 failed`
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib askpass --locked`: `test result: ok. 57 passed; 0 failed; 2142 filtered out`
- `$TEAM_BIN/run-heavy.sh cargo clippy -p vr-ide --all-targets --locked -- -D warnings`: `Finished` with no warnings
- `cargo fmt -- crates/vr-ide/tests/askpass_child.rs`; `cargo fmt --check` on it: ok
- not-run: test binary as pid 1 of a new pid namespace (`unshare -r -p -f --mount-proc`): `write failed /proc/self/uid_map: Operation not permitted` (unprivileged user namespaces are restricted on this host). The fix does not depend on it, because the registered master is a child of the test whatever pid the test has.
- Build dir: `$TEAM_WS/qa-artifacts/FR-CI/target` (removed at hand-back); the CI log is kept at `$TEAM_WS/qa-artifacts/FR-CI/ci-job.log`.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a live unrelated process to register as master | `grep -rn 'Command::new("sleep")' crates/vr-ide` | reused the `sleep 30` sibling pattern of crates/vr-ide/src/ssh_conn/askpass_tests.rs:424 (spawn, kill, wait) |
| test rig / finish / assert_refused | crates/vr-ide/tests/askpass_child.rs | reused `rig`, `spawn`, `finish`, `assert_refused` unchanged |

## Failure cases
- race on short-lived peers: n-a for the cause. The failure is deterministic per tree depth (FAILED at 0 and 1 extra layers on every run, ok at 2), so it is not a race. The fixed test was rerun 20 + 10 times with no failure. A master that exits early is caught by the `master_ran` assertion instead of passing silently.
- env-specific /proc behavior: test crates/vr-ide/tests/askpass_child.rs::a_child_of_another_process_than_the_master_exits_1_without_output. The check no longer depends on how many ancestors /proc shows; it was proven in the deep (cargo), medium (shell) and shallow (systemd service, CI-like) trees.
- Server: refusal fails closed. Unchanged: the product code is untouched, the new oracle is red against a product that reports a non-descendant (mutation above), and askpass_tests.rs keeps the fake-/proc cases (outside the tree, beyond 8 hops, parent changed, hidepid): 57 lib tests pass.

## Self-review
- SEC: the askpass server still refuses a non-descendant of the registered master. Product code is byte-identical to master (`git diff --stat` lists only the test file and the leader's own workspace files). The oracle was not weakened: the same `finish` and `assert_refused`, plus an extra liveness assertion on the master.
- The removed "Jump-host shape" comment was wrong: with pid 1 as master the request really is the jump-host shape (it runs below the master), and that is what CI showed. The real jump-host path is covered by the fake-/proc tests in askpass_tests.rs.
- No other test in the file uses pid 1 (`rig(own_pid())` everywhere else), so no sibling test has the same depth dependence.

## Rule compliance
| Rule | Result | Evidence |
|---|---|---|
| BASE-3 | pass | old test red in the CI-like shallow tree; new test red against the `runs_below` mutation, green after restore |
| BASE-37 | pass | reproduced the CI panic (same line 96:9, same message) under `systemd-run --user` with a CI-like shallow ancestry, plus the depth flip at 8 hops |
| BASE-11 | pass | no checkout/restore/stash/reset; the mutation was undone with `cp` from the copy and checked with `cmp` |
| BASE-16 | pass | reused the `sleep` sibling pattern and the existing rig helpers (Reuse table) |
| COST-26 | pass | only the askpass_child test target and `--lib askpass` ran; heavy cargo commands went through `$TEAM_BIN/run-heavy.sh` |
| BASE-54 | pass | CARGO_TARGET_DIR=`$TEAM_WS/qa-artifacts/FR-CI/target`, removed at hand-back; log and copy are in `$TEAM_WS/qa-artifacts/FR-CI/` |
| BASE-51 | pass | askpass.rs copied to `qa-artifacts/FR-CI/askpass.rs.orig` before the mutation, `cp` back, `cmp` identical |
| BASE-38 | pass | `cargo fmt` ran only on crates/vr-ide/tests/askpass_child.rs |
| BASE-25 | n-a | the brief names no guard command for this task; the commands of brief item 8 were run as written |
| BASE-34 | pass | no denied step was routed around; `unshare` refused by the host was recorded as not-run |
| DESIGN-9 | n-a | no outward HTTP besides the read-only `gh api` log fetch the brief named; no User-Agent set |
| BASE-6 | pass | the new comment says what the test sets up and why, with no history |
| BASE-24 | pass | nothing staged or committed |
| COST-5 | pass | no process left running: the test kills and reaps its `sleep`; background cargo jobs ended |
