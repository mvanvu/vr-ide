# Review P2-7 — orch MCP tools for board, heavy and ask (round 1)

Branch team/p2-7 (HEAD dd903d2 = 5a04c0a + merge of master 04f38f0). Diff `master...HEAD`: orch/tools.rs, orch/store.rs, place_audit_tests.rs.

## Verdict: CHANGES_REQUESTED

Blocker: the merged branch does not compile. Apart from that, the security design is sound. Role scoping, argv without a shell, the ID and param patterns, the escaped board re-render, the ask limits, revision conflicts and bounded waits are all in place.

## Merge check / test

`CARGO_TARGET_DIR=<wt>/target-rev run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit` → **EXIT 101, compile error**:

```
error[E0061]: this function takes 4 arguments but 3 arguments were supplied
    --> crates/vr-ide/src/orch/store.rs:1200:11
1200 |     match open_workspace(&team, repo, false) {
```

target-rev deleted afterwards. The developer's "21 passed" was run before master merged in ff726ff (D110, "Read the board from .vr-team, falling back to .ai-dev-team"). That change gave `open_workspace` a `team_name: &str` parameter. The merge applied cleanly as text but leaves a semantic conflict.

## Findings

1. **BLOCKER**: crates/vr-ide/src/orch/store.rs:1200. `read_team_file` calls `open_workspace(&team, repo, false)`, but the signature is now `(team, repo, team_name, create)` (store.rs:1144). Fix: `open_workspace(&team, repo, TEAM_DIR, false)`. `open_team_dir` already opens TEAM_DIR, so it matches. Keep owner semantics: no legacy `.ai-dev-team` fallback for profile, local.md or the threat model (D110: only a read-only viewer falls back). Re-run `orch:: place_audit` and the guard after the fix.

2. **MINOR**: tools.rs:608-626 (`CommandBook::parse`, local.md override). The doc (tools.rs:461-462, notes) says a local.md `cmd_<key>` "wins over a profile row of the same name". Profile keys are `norm_key(Purpose)`, for example `test (one crate)` or `lint changed crate`. local.md keys are restricted to `[a-z0-9_-]{1,32}`, so only one-word purposes (`build`, `guard`) can ever be overridden. Fix, either:
   - map `_` to a space when matching (`cmd_lint_changed_crate` overrides `lint changed crate`) and document it, or
   - drop the override claim and state that the two namespaces are separate.

   Add one test for whichever rule you choose.

3. **MINOR**: tools.rs:944-948 and 225-226 (result size). `display` (the full argv, up to 64 × 4096 chars) goes into every run result. A done run whose JSON exceeds MAX_RESULT is replaced by "result too large; narrow it (board_list ids or status)". That loses the exit code and log path, the hint names the wrong tool, and `heavy_status` repeats the same error forever. Control characters in a leader argv expand about 6× in JSON. The frame layer (mcp_proto.rs:87) would turn a reply over 1 MiB into an internal error for the handle path. Leader-only and self-inflicted, but it breaks "a result carries at most a 16 KiB tail plus the log path". Fix:
   - clip `display` (for example `mcp_proto::clip`, or 512 chars) when building the `Run`;
   - give `json_result` a per-tool hint, or never refuse a run result: the tail is already capped.

4. **MINOR**: tools.rs:1110-1124 (asks) and 262-267 (`session_of`). The session key is `worker:<task_id>`. A developer and a verifier on the same task (P2-12) would share the one-open-question slot, the 10/hour budget and the heavy handles/cap. That is acceptable for this row, since `Role::Worker` has no agent field yet. Leave a `// P2-12:` note, or a test asserting the current keying, so the agent-tools row adds the agent role to the key.

5. **MINOR**: tools.rs:1074-1088 (`AskBook::answer`). Answering does not check the target. A later leader tool built on `answer(id, …)` could then answer an `ask_user` question meant for the user. That would break the SEC-O12 intent ("answers go only to the right party"). Fix: `answer(id, to: AskTarget, text)` and refuse when `a.to != to`. The UI passes `User`, the leader's agent tool passes `Leader`.

6. **NIT**: tools.rs:359-371 (`SETTABLE`). The leader can set `done` directly, which bypasses the gated `merge_task` that P2-8b adds. It can also move a `running`/`merging` row to any status. This is consistent with the P1 prose and the plan does not forbid it. Record it for P2-8b to decide: `done` only through merge_task, or allowed with a notice.

7. **NIT** (test gap): store.rs `read_team_file` has no test of its own. Add one: a symlinked `.vr-team/local.md`, a symlinked `workspace/`, and a symlinked `.vr-team` are each refused (NotARegularFile / None), and a name with `/` or a leading `.` is refused. It is a new pub entry point on the no-follow boundary.

## Checked and fine

- Role scoping:
  - `allowed()` is checked in the registry and again in `call` (tools.rs:1487-1493, 1605).
  - A worker gets only run_heavy, heavy_status and ask_leader. The socket test confirms merge_task, spawn_agent and board_set_status are refused (-32602).
- Worker run_heavy:
  - Named commands only (tools.rs:919).
  - The command book is always read from `cfg.repo` through no-follow reads, never from the worker's worktree.
  - cwd is fixed to the Role's worktree; any other string, `..` or a subdir is refused. The check is lexical, against a trusted path.
  - Param values match `[A-Za-z0-9_][A-Za-z0-9_.:/+@-]*` with no `..` segment, so they cannot be an option, an absolute path or a toolchain override, and each becomes exactly one argv element.
  - Placeholders cannot be the program (tools.rs:534-539).
- Leader free argv:
  - Passed straight to the heavy runner, with no shell and NUL refused (heavy.rs:315).
  - cwd is the repo root or `.claude/worktrees/<valid id|_integration>`.
  - It can run anything the leader's own Bash could. SEC-O7 allows that for the leader only.
- split_command refuses all shell metacharacters (`|;&$`'"(){}*?~!#\[]`) and env-assignment programs. It strips a leading `run-heavy.sh` / `$TEAM_BIN/run-heavy.sh` before the check, so the profile's heavy rows still resolve.
- Schema validation:
  - `additionalProperties: false` on every tool; size caps on every string and array.
  - check_patterns covers id, ids, board, handle, check and params (count ≤ 8, key and value patterns).
- Board text is data:
  - Each changed row is rendered, parsed back and stored as it reads back (`normalized`).
  - The row count and ID must be unchanged, so pipes, newlines and fake rows cannot inject a row or header. ESC and bidi characters are dropped.
  - Output is JSON, so nothing reaches the model raw.
  - Duplicate or unknown IDs are refused before the revision is bumped.
- Revision conflicts:
  - An explicit stale `revision` is refused.
  - Store Stale/Diverged errors are surfaced with the current revision in structuredContent; nothing is applied.
- Bounded call time:
  - `cfg.wait` is clamped to CALL_LIMIT − 5 s (45 s); wait_ms is clamped to that too.
  - Calls return a handle when the run is not done; heavy_status polls it.
  - A worker sees only its own handles. Unfinished runs are capped at 2 per worker and 4 for the leader; finished runs are pruned at 256.
  - Lock order: runs → run.state → heavy, never reversed, so no deadlock.
- Asks:
  - At most one open (unanswered or undelivered) question per session; at most 10 per sliding hour, and `recent` survives drop_session.
  - Plain-text filtering; answers capped at 8000 chars.
  - An answer is collected only by the asking session, delivered once, as JSON data, never as a call.
- keep_copy R1-1:
  - Moves to the next sequence number on EEXIST, up to 64 tries.
  - Other errors break out and leave the temp name, which is the previous behaviour.
  - The test covers taken names across a second boundary and checks that the save survives the next open.
- place_audit MARKED row `("orch/tools.rs", 1)`: the single `HeavyCommand::new` line is local-only (SEC-O13). OK.

## `cmd_<key>:` local.md format

The choice is reasonable:
- local.md is already flat `key: value` lines (`heavy_slots: 2`, `playwright_dir: none   # …`). run-heavy.sh reads it with `sed 's/^heavy_slots:…/'`, and heavy.rs does the same, so a `cmd_` prefix cannot collide with existing keys and the script ignores it.
- Stripping trailing ` #` comments matches the file's existing style. An optional backtick code span is accepted.

Two caveats:
- (a) The namespace mismatch with profile purposes (finding 2).
- (b) A ` #` inside a command is silently cut. split_command refuses `#` anyway, so this is harmless.

Document the format in the profiling skill and local.md template (P2-10 / ai-dev-team plugin). Also note that profile rows whose cell is not exactly one code span are skipped and reported in `skipped`. Currently skipped: `bench (startup/RSS)`, `test prerequisite`, and the provisional rows.

## Round 1

Commit 44e066c on team/p2-7. Master has since moved on to 3906516 (P2-6 bridge fix, in `mcp.rs` only, internal to the bridge auth path). `git merge-tree HEAD master` is textually clean, and tools.rs does not use the changed code.

### Verdict: APPROVED (with riders)

### Test / merge check

I ran `CARGO_TARGET_DIR=<wt>/target-rev run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit` four times:

| Run | Result |
|---|---|
| 1 | 158 passed, **1 failed**: `orch::store::tests::reconcile_runs_once_per_lock_and_status_and_pid_land_in_one_commit` panicked at store.rs:1402 (`OrchestratorLock::try_acquire(..).unwrap().unwrap()` returned None, so the lock was not re-acquired right after the drop) |
| 2 | `ok. 159 passed; 0 failed; 2 ignored` |
| 3 | `ok. 159 passed; 0 failed; 2 ignored` |
| 4 | `ok. 159 passed; 0 failed; 2 ignored` |

target-rev deleted. The tree compiles.

### Round 1 findings

- **F1 (blocker): fixed.** store.rs:1200 now calls `open_workspace(&team, repo, TEAM_DIR, false)`. Owner reads stay on `.vr-team` with no legacy fallback (D110).
- **F2: fixed.** `norm_key` reads `_` as a space. The fix is applied on both sides: profile purposes and local.md keys. It is also applied to the caller's `command`, so `cmd_lint_changed_crate` overrides `lint changed crate`. Covered by a test.
- **F3: fixed.** The command display is plain-filtered and clipped to 512 chars. run_heavy and heavy_status results are no longer refused for size. The worst case is about 512 chars + a 16 KiB tail (≤ about 96 KiB escaped) + the log path, well under the 1 MiB frame. A test with 63 × 4000 control chars keeps the exit code and log path.
- **F4: deferring is acceptable.** Nothing in P2-7 can start two workers on one task. `spawn_agent` and verifier sessions arrive in P2-12, and `Role::Worker { task_id, worktree }` has no agent field to key on yet. Keying by agent now would mean inventing a field that P2-12 owns. The note on `session_of` (tools.rs:264) names the fix. Rider for the leader: put this on the P2-12 row's riders in 02_tasks-p2.md (session key = `worker:<task>:<agent role>` for asks and heavy runs). A code comment alone is not tracked.
- **F5: fixed.** `AskBook::answer(id, to, text)` refuses a question meant for the other party. A test checks that the UI cannot answer an ask_leader question.
- **F6: deferred.** A `TODO(P2-8b)` sits on SETTABLE. Acceptable.
- **F7: fixed.** New test `read_team_file_never_follows_a_link_and_takes_plain_names_only`. A linked `.vr-team/` or `workspace/` reads as None. That fails safe: next_ready treats it as "no threat model", and the command book comes up empty.

### New

- **R1-1 (minor, test flake, not from this diff): store.rs:1402 / store.rs:1969-2008.** The test is P2-2's `reconcile_runs_once_per_lock…`. It drops the lock and re-acquires it at once with `try_acquire().unwrap().unwrap()`. The likely cause is that another test thread forks a child (heavy or MCP tests, which P2-7 adds more of) while the lock is held. The child shares the flock'd open file description until its exec closes the CLOEXEC fd, so the immediate non-blocking re-acquire can lose.
  - Fix (test only): retry `try_acquire` for up to about 1 s in the test helper `lock()`, or serialise the store lock tests.
  - Production code reopens the lock at startup, not in a tight loop, so only the test is affected.
  - Route it as a rider to whichever row next touches store.rs, or as a one-line leader fix. It should not block P2-7.
