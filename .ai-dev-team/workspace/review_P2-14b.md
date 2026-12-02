# Review P2-14b: team account switch wired into the runtime

Reviewer: dev-team reviewer (read-only, code + security). Branch team/p2-14b (c9f0da4, master merged), `git diff master...team/p2-14b`, run from the worktree: ai/spawn.rs, orch/accounts.rs, orch/runtime.rs, orch/tools.rs, orch/worker.rs. place_audit_tests.rs is in 3de4de6, but it is identical to master after the merge.

## Verdict

**CHANGES_REQUESTED** (small): 0 Critical, 0 High, 1 Medium, 2 Low, 4 Info/Nit.
- N1 is a one-line fix plus a test. The production path this row turns on (the team starts on "claude's own config") makes the issue live.
- N2 closes the rest of review_P2-14 F4.
- Everything else is sound.

Tests: not re-run. The leader runs orch::, ai_switch, team_start, ai::spawn and place_audit in target-p214b, and the developer reports 372 passed, 0 failed. No target-rev was created.

## review_P2-14 F1–F5

- **F1, fixed.**
  - `new()` runs `link()` (`history::ensure`) before the hold and records `current_shared` (accounts.rs:216-239).
  - `take(None)` requires `shared_history` (accounts.rs:708-713).
  - Each run records `Spawn.shared`. `move_workers` keeps a stopped, unshared worker paused when `m.account != to` (accounts.rs:482-491).
  - `to_shared` is right for both arms: a named target has passed `link()`, and None requires `shared_history`.
  - Test: `a_worker_on_an_unshared_account_is_never_resumed_elsewhere`.
  - Caveat: N1. The `None` account is only "shared" if it really is claude's own config.
- **F2, fixed.**
  - `spawn_env()` returns `Spawn { account, shared, env }`, and `started(handle, &Spawn)` records the run on the account it was built for. It re-takes a dropped hold (accounts.rs:271-296).
  - spawn_agent does pause check → `spawn_env` → `start_entry` → `started` under one TeamAccounts guard (tools.rs:2617-2639). So `release()` can never run between the spawn and the record.
  - Test: `a_run_started_across_a_switch_keeps_the_account_it_was_built_for`.
- **F3, fixed.**
  - An unknown handle returns `Outcome::Paused`. It pauses only that run and never resolves to `current` (accounts.rs:362-376).
  - `prune()` keeps every live run and caps only ended ones. It is called from `tick` and `release` (accounts.rs:313-328).
  - Test: `an_unknown_run_is_paused_alone_and_a_long_lived_run_is_never_forgotten`.
- **F4, mostly fixed.** `Kept { board, task_id, reason }` comes back in `Switched` and `Paused`, and the loop calls `ToolEnv::park_row` for each one (runtime.rs ~640). The env-failure branch still drops them: see N2.
- **F5, fixed.**
  - `Wait.workers: Vec<Moving>` carries each worker's own account.
  - `tick(again)` considers every own account first (accounts.rs:455-461).
  - `wait_for` computes the reset over all of them (accounts.rs:588-598).
  - Test: `a_merged_wait_keeps_every_account_it_came_from`.
- F6 not done (disclosed, out of row). F7 done: the notice adds RESET_MARGIN (accounts.rs:603-604).

## Findings

### N1. Medium: a "claude's own config" worker inherits a stray `CLAUDE_CONFIG_DIR` that points into an account folder. The switch then misattributes it and holds nothing (SEC-38, SEC-O10)

Where: runtime.rs:129 (`base_env: std::env::vars_os()`), worker.rs:420 (`child_env` strips only `internal_vars`), runtime.rs:283-288 (the team starts on `None`), accounts.rs:84-92 (`worker_env_on` leaves the base env untouched for `None`).

- Ordinary AI sessions remove `history::stray_vars` (ai/mod.rs:1085-1090, SEC-38: "a child started without an account must not run on one of them"). Workers do not.
- `history::dirs` (runtime.rs `shared_history`) does filter such a value out, so the switch believes `None` means `~/.claude` (shared).
- When vr-ide is started from a vr-ide terminal or AI tab, its env carries `CLAUDE_CONFIG_DIR=<state>/accounts/<name>`. That is the normal dev workflow on this machine. Every worker on `None` then really runs on `<name>`:
  - No team hold covers `<name>`.
  - Its limit is recorded under `claude`, not `claude/<name>` (`record(None)`).
  - `choose()` can pick `<name>` itself as the "next" account and resume the worker on the account that just hit the limit. That costs one wasted switch and a cap slot.
  - Whether the transcript is in the shared history depends on that account's link, which nobody checked.
- Fix: remove `history::stray_vars(&paths.state_dir, …)` from the worker base env, either in `runtime::worker_env` or in `worker::child_env`/`worker_command` with `env.state_dir`. Add a test: a base env with `CLAUDE_CONFIG_DIR=<state>/accounts/x` does not reach a `None` worker, and does not reach a `None` resume.

### N2. Low: the env-failure branch of `move_workers` drops `kept_out` (rest of F4)

Where: accounts.rs:508-515.

- When `acc::env(to)` fails after the pause loop, the branch returns `self.wait_for(Vec::new(), ended, from, now)`.
- The workers already put in `kept_out` are not in `ended` and not in the `Waiting` outcome. They are workers that did not stop, unshared ones, and capped ones. So their rows are never parked, and nothing tracks them again. That is exactly the "env-failure path" case of the original F4.
- Fix: return them. For example, give `Outcome::Waiting` a `kept` field, or park them through the notices path. Extend the env-error test.

### N3. Low: spawn_agent can block for a whole switch, despite the "refused, never waited for" contract

Where: tools.rs:2617-2618, accounts.rs:347-378, runtime.rs:632.

- The thread takes the TeamAccounts lock first, and `handle_limit` sets the pause flag only after that.
- A spawn_agent that read the flag as false just before can then block on `lock(g)` for the whole pause loop. That is up to (grace + 10 s) per worker, done in sequence.
- The unknown-run branch never sets the flag at all, yet it calls `team.pause()` (up to grace + 10 s) under the lock.
- The result is still correct: after the wait it re-checks `scheduling_paused()` and spawns on the new current account. But the leader's MCP call stalls.
- Fix: set the flag from the loop before it locks, when the event is a Limit (`AgentEventKind::Limit` → `flag.store(true)`, then lock). Or release the lock around `team.pause` in the unknown-run branch. Otherwise, document the bounded wait.

### Info / Nits

- **I1.** A shutdown during a `Waiting` wait leaves the paused workers' rows at "in progress" with no process and no pid stamp, and `store::reconcile` does not pause an InProgress row without a stamp (store.rs:631). Suggestion: in `AccountsLoop::drop`, or in a `TeamAccounts::shutdown`, park the waiting workers' rows ("paused (account switch: vr-ide closed while waiting)").
- **I2.** `resume_agent` finds the spec in the AgentBook (tools.rs:2531-2538). A long wait during which more than KEEP_FINISHED_AGENTS runs finish would evict it ("its run is no longer known"). That is unlikely, because scheduling is paused. Carrying the `WorkerSpec` in `Live`/`Moving` would remove the dependency.
- **I3.** `Orchestrator::set_team_accounts` (runtime.rs:300) is `pub` and not `#[cfg(test)]`. Replacing the TeamAccounts drops its holds while runs may still be live. Gate it on `cfg(test)` or document it as test-only.
- **I4.** `the_leader_launch_never_carries_the_worker_marker` (spawn.rs:542) only re-asserts `internal_vars(...)` and argv. It never exercises the real launch path in ai/mod.rs:1085, which does use `internal_vars`, so the behaviour is right. A team_native test that checks the leader's `env_remove` contains `AI_DEV_TEAM_WORKER` would prove it. Plain shell terminals do not strip vr-ide's internal vars either (pre-existing, out of row).
- **Nit.** `accounts_loop` runs `tick` only after ACCOUNTS_TICK of channel silence (`Ok(_) => continue`, runtime.rs:620). With today's event rates this is harmless.

## Checked and OK

- **Lock order.**
  - Everywhere it is: TeamAccounts → ToolEnv internals (`workers`, `agents.state`, `boards`, `e.worker`, `e.run`, `notices`).
  - The accounts thread holds TeamAccounts across `pause_agent`, `resume_agent`/`start_entry` and `team_live`.
  - spawn_agent holds it across `start_entry` (record_worker → boards, agents.insert).
  - No path holds a ToolEnv lock and then takes TeamAccounts:
    - `accounts_gate` clones out of `self.accounts` and only `try_lock`s.
    - `Reservation` is not a guard.
    - `with_store` closures never reach the gate.
    - The pump never takes TeamAccounts.
  - `pause_agent` waits on `e.finished()`, which the pump sets with only `e.worker` (bounded `wait(PUMP_POLL)`) and `e.run`. No deadlock.
- **The UI tick never takes the accounts lock.** `Orchestrator::tick` only drains `ToolEnv::take_notices`, and the loop pushes notices after it drops the guard. `team_accounts()`/`set_team_accounts()` have no non-test callers.
- **Shutdown.**
  - `Orchestrator::drop` runs server = None → `dog.shutdown` → `accounts = None`, which joins the thread (stop flag checked per iteration and after each recv; `Disconnected` returns; the `Weak<ToolEnv>` does not keep the sender alive).
  - A switch in flight during shutdown: the children are killed, so `pause` returns. The resume spawn is refused by the shut-down watchdog (`nothing_is_spawned_after_shutdown`), or the run is tracked and killed by it, and the worker's MCP session cannot be issued once the server is dropped. No orphan; the row is parked with "its resume failed".
  - A remote window or repo change goes through `step()` → `stop()` → the same Drop.
- **Holds.**
  - Never doubled: `take()` returns `None` for an account already held, `holds.entry().or_insert`, and `started()` re-holds only when the account is missing.
  - Never dropped while a process runs: `release()` keeps current plus the accounts of every live run in `runs`, `prune` never forgets a live run, and a worker that did not stop stays live, mapped and held.
  - The e2e asserts `held == [b]`, an exclusive probe on b fails, and a is free once the leader drops its own hold.
- **Resume by stored id only.**
  - `resume_agent` resumes the book's spec for that session and task with `Start::Resume`, so the argv is `--resume <spec.session>` and stdin is RESUME_PROMPT.
  - The e2e asserts `--resume <id>`, no `--session-id`, stdin = RESUME_PROMPT only, and no brief text.
  - The worker-side single-run guard (`WorkerEnv.live`, a shared Arc that `worker_env_on` clones) still prevents two runs.
  - `forget_worker` is pid-checked, so the old run's late cleanup does not erase the new pid stamp.
- **Leader tab untouched.** accounts.rs/runtime.rs have no App access, and the holds are shared flocks. The e2e keeps the leader's own hold on a and its MCP session answering `board_list`.
- **Env strip (review_P2-10 F1).**
  - `internal_vars` matches `AI_DEV_TEAM_WORKER` exactly (`AI_DEV_TEAM_WORKERS` is kept).
  - Callers: the AI session/leader/team_start launch (ai/mod.rs:1085), the account-login session (ai/mod.rs:1804), login.rs:127, remote/connect.rs:227, and the worker's `child_env` with `worker_command` env_remove of all inherited vars.
  - A worker gets the marker only from `settings_json(.., agent)` `env`, and the value is the role (developer/reviewer/qc). Resumed runs use the same spec, so they get the same marker. Tests cover the exact settings, every role, and a stale inherited marker that is absent from both `child_env` and the command env.
- **Gate.** spawn_agent checks the gate before the reservation and worktree, and again under the lock. It refuses with "scheduling is paused: …" and gives the wait's reset when one is known. `resume_agent` bypasses the gate on purpose. There are only two spawn paths in tools.rs (start_entry with New or Resume).
- **SEC-O13.**
  - The switch lives only inside the owner `Orchestrator`. `RuntimeHost::step` stops it in a remote window before any local call (runtime.rs:716), which joins the thread through Drop.
  - accounts.rs is in place_audit MARKED, and its account-folder `symlink_metadata` carries `// place: local-state`.
  - No new remote-reachable entry point.
- **AC-O7 proof.**
  - Unit tests: pause-all-then-resume, broken link refuses, every account limited waits, a worker that did not stop is not resumed, the cap, plus the four new F1/F2/F3/F5 tests.
  - Real-worker recorded-limit test.
  - The new runtime e2e over the real bridge and a fake `sh` claude: scheduling paused and spawn_agent refused, resume on b by id, exactly 2 runs, one hold per account, a recorded as limited, the leader untouched, the row stays "in progress", the notice, and scheduling resumes with T2 on b.
  - What the tests do not cover: N1 (inherited stray account var) and N2.

## P2-14b re-check

Commit cf0289a ("Quick pass"). Read-only diff review; cargo not run (the developer ran the filter green 3 times: 378 passed).

**Verdict: APPROVED_WITH_NITS.** N1, N2, N3 and I3 are fixed. Neither test-steadiness change weakens a real assertion.

- **N1, fixed.**
  - `accounts::worker_env_on` removes `history::stray_vars(env.state_dir, base_env)` before it applies the account variable (accounts.rs:84-95). Every gated new run goes through it: spawn_agent's `account` is `Some(Spawn)` whenever the gate exists, even for `None`. So does every resume.
  - `runtime::worker_env` also filters the strays out of `base_env` (runtime.rs:131-136). That covers ungated spawns.
  - Test `an_inherited_account_variable_never_reaches_a_worker`:
    - The stray path is under `test_env`'s `state_dir` (`root/vrstate`).
    - `None` → the variable is gone (len 1).
    - b → b's own variable is set (len 2).
  - Unchanged from before: plain shell terminals still do not strip it (out of row).
- **N2, fixed.**
  - `Outcome::Waiting { kept }`. The env-failure branch passes `kept_out` to `wait_for`, and the wait keeps only `ended`.
  - The runtime loop parks `Waiting.kept` too (runtime.rs ~664).
  - Test `a_target_lost_after_the_pause_still_returns_the_kept_workers`: b's folder is removed from inside `pause`, so the failure hits after the target was chosen. It asserts exact `kept` = T2 "its run did not stop", wait = [T1], scheduling paused and no resume.
- **N3, fixed.**
  - The loop stores the shared pause flag before it locks, for each Limit event (non-limit events still `continue` before that).
  - `handle_limit` calls `settle_pause()` on the Ignored and unknown-run returns, which clears the flag only when no wait is running. A switch clears it itself, and a wait keeps it.
  - `share_pause_flag` keeps one flag across the test-only `set_team_accounts`. The ToolEnv gate is re-read through `set_accounts`, so it sees the same Arc.
  - Tests: `a_pause_set_before_the_lock_is_cleared_when_no_switch_follows` (unknown run, then a late event), and the e2e assertion that the refused spawn_agent answers in under 1.5 s while the switch lasts at least the 2 s grace.
- **I3, fixed.** `set_team_accounts` is `#[cfg(test)]`, and so is `AccountsLoop.flag`. I1 and I2 are still open (info).

### The two test-steadiness changes

- **ai_switch_tests `freed()`.**
  - Every positive "free" check (16 of them, plus accounts `Fx::free` and the e2e's free-a check) now retries `hold_exclusive` for up to WAIT (10 s). Each probe's lock is dropped at once.
  - Every negative "is held" check stays immediate: `hold_exclusive(..).is_err()`, and the new `Fx::held`.
  - A real leaked hold still fails after 10 s. Only a hold released late by a background step would now pass. The switch paths under test release synchronously in `step()`, so nothing real is masked.
  - The cause (a forked child keeps a copy of the fd until its exec) is plausible and already documented in the runtime tests.
  - Not weakened.
- **team_native_tests `parse()`.**
  - Each line is read from its last `START|`, and a CFG or SET whose JSON is cut off or missing its previous record is skipped instead of panicking.
  - Every assertion on a native run still needs `cfg`/`settings` to be `Some` with exact content, so a dropped record still fails them.
  - `assert_prose`'s `cfg.is_none()` is backed by `!argv.contains("--mcp-config")`, and the fake writes CFG only when that flag is present.
  - The wait loop parses only once the log ends with `END\n`, so the kept run's records are complete.
  - Not materially weakened.

### Nits

- **R1.** The tolerance in `parse` applies to every run, the last one too. A malformed CFG/SET written by vr-ide for the final run would be dropped silently, though `assert_prose` and the native asserts would still catch it. Limiting the skip to records followed by a later `START|` would make that explicit.
- **R2.** The new `elapsed < 1500 ms` assertion in the runtime e2e is itself timing-based. Under heavy load an MCP round trip could exceed it. Consider asserting only that the call returns before the switch ends: no b run yet and the flag still set right after the reply.
