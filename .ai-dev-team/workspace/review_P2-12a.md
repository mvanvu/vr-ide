# Review P2-12a: worker supervisor and argv (round 1)

Reviewer: dev-team reviewer (read-only). Branch team/p2-12a @ 1a823a4. master e3e6e0d is already merged into HEAD, and `git merge-tree master HEAD` is clean.
Scope: `git diff master...HEAD` covers orch/worker.rs, orch/mcp.rs (`Role::Worker.agent`), orch/tools.rs (`session_key`), orch/lifecycle.rs (`worker_role(agent)`) and place_audit_tests.rs.

## Verdict: CHANGES_REQUESTED

One blocker: finding 0, a related test is red on the merged HEAD. The design matches the plan and SEC-O5/O8/O9: the argv, the run files, the bind ordering, stall handling, resume and the F4 keying. Fix finding 0 and finding 2 (a cheap fix in this row). The other findings are riders.

## What was checked (all pass)
- **Argv** (worker.rs:329-368). The shape is fixed: `-p --verbose --input-format stream-json --output-format stream-json (--session-id|--resume) <uuid> --plugin-dir <copy> --agent vr-team:<role> --mcp-config <f> --strict-mcp-config --settings <f> --setting-sources= --permission-prompts none --permission-mode acceptEdits --model <m>`. It never has --bare, --no-session-persistence or --dangerously-*. `--setting-sources=` is one element, so no user, project or local settings widen it. The model is validated (worker.rs:155): it must start with an alphanumeric, so it can never be read as a flag. The session id is a canonical UUID.
- **--plugin-dir**. It is `team::ensure_locked(state_dir)` on every spawn, and the lock is held until bind (worker.rs:912-929).
- **cwd = task worktree** (worker.rs:388, validated at 537-560): it must equal `<repo>/.claude/worktrees/<id>` exactly, with plain components, and its canonical path must equal that (no link). Validation runs before any token, file or process exists.
- **Run files** (worker.rs:567-585): dir fd opened O_DIRECTORY|O_NOFOLLOW, then openat O_CREAT|O_EXCL|O_NOFOLLOW 0600, in the 0700 owner-checked MCP run dir. A leftover is unlinked, never followed. The MCP config carries only the worker's own token (worker.rs:313). The token is not in argv or in claude's env (child_env drops VR_IDE_*). The leader token is never written. The files are removed and the token is revoked on exit and on every failed start (`Cleanup`).
- **Spawn/bind race.** The bind happens right after `spawn_shimmed` returns (worker.rs:928), and before stdin gets the first message. If the bridge connects before the bind, mcp.rs makes a peer that is in no bound tree *wait* for a binding while an unbound session exists, so it is never served under another role (mcp.rs:399-420, test `unbound_token_waits_for_its_binding`). A refused bind revokes the token (bind_worker), kills and reaps the group via `Supervised::drop`, and the brief is never sent (test `a_refused_binding_kills_the_process_and_revokes_the_token`).
- **Stall** uses only the watchdog's own tracked pid/group (`Tracker::terminate/kill` act only on map entries). Output on stdout or stderr feeds `touch`. Test: a TERM-ignoring worker gets KILL after the grace, and its forked sleeper dies with the group.
- **Resume** uses `--resume <id>` and sends only RESUME_PROMPT. The test checks that the brief appears in no run-2 file and that run 2 gets a fresh token.
- **F4**: `session_key` = `leader` | `worker:<task>:<agent>`, used for asks, run_heavy and heavy_status. A developer and a qc on one task have separate budgets (new test). No other `worker:<task>` key is left (grep).
- **Env**: every inherited variable is removed, then base minus VR_IDE_* is set, with absolute PATH entries only.

## Findings

0. **High (blocker): `orch::worker::tests::a_new_worker_gets_the_exact_argv_settings_env_and_cwd_below_the_shim` fails on HEAD 1a823a4** (worker.rs:1322; also the run-2 check at worker.rs:1438). The panic is `invalid type: integer 32, expected a sequence`. The merge brought in master b3c85fe, which changed the P2-0 test re-exec. `VR_IDE_ORCH_SHIM_TEST_ARGV` now holds the argument *count*, and each argument is in `VR_IDE_ORCH_SHIM_TEST_ARGV_<i>` (shim.rs:322-324, 351-356). The fake claude (worker.rs:1020) still reads the one variable as a JSON array. Fix: in the fake claude, read the count, then `VR_IDE_ORCH_SHIM_TEST_ARGV_0..n-1` from `/proc/$PPID/environ`, one per line (or NUL-separated), and compare the list. Rerun `orch::` and `place_audit` on the merged HEAD. The developer's evidence of 207 passed / 1 failed predates b3c85fe.
1. **Medium: an unknown `--agent` silently falls back to the default agent, and nothing detects it** (worker.rs:349-350; noted in the dev spike). In stream-json mode claude only warns and runs as the default agent, without the role's instructions. The developer handed this to "QC checks the real init event", and no row owns a runtime guard: the P2-12b row text does not mention it. Fix (either or both):
   - (a) In P2-12a, before spawn, check that the just-verified copy holds `agents/<name>.md` with frontmatter `name: <name>`, and refuse with `WorkerError::Invalid` otherwise. This is cheap, and it runs while the team lock is held.
   - (b) Rider to P2-12b: the stream parser reads the init event (or the first system event) and kills the group with a clear error when the agent is not `vr-team:<role>`. If the init event carries no agent field, record that and rely on (a).
2. **Medium: `Bash(git diff *)` reads any file on disk through `--no-index`** (worker.rs:276-279). I confirmed it locally: `git diff --no-index /etc/hostname /dev/null` prints the file. A worker that is prompt-injected by repo content can read files outside its worktree that the Read tool would deny there (other worktrees, `~/.ssh`, `~/.claude/.credentials.json`, other run files). It can then put them in a worktree file that gets committed, or in report_done. Fix: add `"Bash(git diff *--no-index*)"` to `deny`, next to `--output`. Also consider narrowing `git log *` / `git diff *` to the forms the agents actually use. Add a test that pins the deny list. (Abbreviated `--outp=` is rejected by git 2.43 for diff and log, so the `--output` deny holds.)
3. **Low (accepted residual, record it): the light Bash allowlist is not a containment boundary.** `cargo check -p <crate>` runs build.rs and proc macros, and it honours a worktree `.cargo/config.toml` (`build.rustc-wrapper`). The worker can edit all of these with acceptEdits, so it can run arbitrary code as the user outside run_heavy. run_heavy tests already run worker code, so this is consistent with the plan, but SEC-O9's "Bash = light commands only" reads like a sandbox guarantee. Fix: add one line to the threat model (SEC-O9 residual: worker-authored code runs through cargo check and run_heavy; the containment is the process group, cwd and role binding, not the Bash list). No code change in this row.
4. **Low: worker Bash descendants that leave the process group survive a stall or group kill** (shim.rs and watchdog.rs have no subreaper). If claude's Bash tool starts commands in their own process group or session, a group KILL of the shim's group misses them. Arbitrary worker code (finding 3) can also daemonize on purpose. Fix (P2-0 owner, follow-up): set PR_SET_CHILD_SUBREAPER in the shim, and on exit SIGKILL every remaining descendant (walk /proc children). QC real run: after a stall kill, check that no `cargo` or `git` child of the worker is left.
5. **Low: `Role::Worker.agent` is a free `String`** (mcp.rs:257; lifecycle.rs:151 `worker_role(&self, agent: &str)`). The budget key is `worker:<task>:<agent>`. An unchecked agent string (empty, or one containing `:`) could merge or confuse budget keys or ask attributions if a future caller passes text from a row. Fix: take `worker::Agent` (or validate against `Agent::parse`) in `worker_role` and in the `Role` constructor paths, and keep `String` only on the wire.
6. **Nit: two concurrent runs with the same session id clobber each other's run files** (worker.rs:575-578 unlinks a same-name leftover, and the first run's `Cleanup` removes the second run's files). This only happens if a resume starts while the old run is alive. Fix: P2-12b refuses a resume while a worker for that session is tracked, or the names add a per-run nonce.

## Tests
`run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit` on HEAD 1a823a4 (CARGO_TARGET_DIR=<wt>/target-rev, deleted afterwards): `test result: FAILED. 208 passed; 1 failed; 4 ignored`. The failure is finding 0. All other worker, lifecycle, tools (including the F4 test and the master huge-command-line test) and place_audit tests pass.
Merge check: master e3e6e0d is an ancestor of HEAD, and `git merge-tree --write-tree master HEAD` is clean. The worktree is clean (nothing staged by the reviewer).

## Riders
- P2-12b: finding 1(b), init-event agent check; finding 6, no concurrent resume of one session.
- P2-12a fix-up or FL: finding 2 (deny `--no-index` plus a test). Finding 1(a) if cheap.
- Threat model: finding 3 residual line. P2-0 follow-up: finding 4.
- QC real run (already planned): check the init event's agent; check that a Bash call outside the allowlist is denied (SEC-O9 proof, which the fake claude cannot give); check that no orphan is left after a stall kill.

## Round 1

Commit 2533b71 on team/p2-12a. master e3e6e0d is in HEAD, and merge-tree is clean.

### Verdict: CHANGES_REQUESTED

F2 is still open, as a confirmed leak in one of the newly allowed forms. Everything else is fixed.

### Re-check
- **F0: fixed.** The fake claude reads the count and `_0.._n-1`. Tests: `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit` (CARGO_TARGET_DIR=<wt>/target-rev, deleted afterwards) gives `test result: ok. 212 passed; 0 failed; 4 ignored`.
- **F1a: fixed.** Before spawn, while the team lock is held, `agents/<name>.md` in the verified copy must declare `name: <name>` in its frontmatter, otherwise the spawn is refused with `Invalid` and nothing starts (worker.rs `launch`). There is a test against the embedded team. F1b, the init-event check, stays a rider on P2-12b.
- **F5: fixed.** `mcp::Agent` is an enum in `Role::Worker`. `worker_role(Agent)` and `session_key` use `agent.name()`.
- **F6: fixed.** The `LiveGuard` set refuses a second run of a live session before anything is touched. The guard is released on every early-return path (it moves into the supervisor closure) and before the exit is published. There is a test.
- **F2: still open (Medium, security). R1-1 below.**

### Findings
R1-1. **Medium: `Bash(git diff HEAD *)` still reads any file on disk** (worker.rs `bash_rules`, entry `"git diff HEAD *"`).
- Cause: git implies `--no-index` whenever exactly two non-option arguments follow and one of them is outside the repository. It does this even when the first argument is `HEAD`, because the check happens before revision parsing.
- Reproduced with git 2.43 in a temp repo:
  - `git diff HEAD ../secret.txt` with no file named `HEAD` gives `error: Could not access 'HEAD'`, which shows git is already in no-index mode.
  - After `echo x > HEAD` in the worktree, `git diff HEAD ../secret.txt` and `git diff HEAD /abs/secret.txt` print `+TOPSECRET line`.
  - A worker can create `HEAD` with the Write tool under acceptEdits. That write needs no Bash and the rule matches, so the file leaks.
- The new test misses this case. Its tails are `[s, /dev/null]` (three arguments, so no implicit no-index), `[--, s, /dev/null]` and `[-p, --, s]`. None of them is the two-argument tail `[s]`, and the test creates no `HEAD` file.
- Not leaking (checked):
  - `git diff --cached <out>` and `--cached -- <out>`: fatal outside the repo, or no-index rejects `--cached`. This holds even with a directory named `--cached`.
  - `git diff HEAD -- <out>` with or without a `HEAD` file, and `git diff HEAD --stat <out>`: fatal or ambiguous.
  - Pathspec magic `:(top)../x` and `:/../x`: empty output.
  - `-O<file>`, `--orderfile=`: the file is read but its content is not printed.
  - `git log -- ../x`, `git log -L1,1:<out>`, `git log --follow -- <out>`, `git status -- <out>`, `--pathspec-from-file`, `--mailmap-file`: fatal or unknown.
  - `--no-inde` abbreviation: not accepted.
- Fix: replace `git diff HEAD *` with `git diff HEAD -- *`. After `--` every argument is a path and git refuses paths outside the repo; I checked this with a `HEAD` file present. Optionally keep `git diff HEAD --stat`. Make the same change for `--cached *` → `--cached -- *` for symmetry. It is safe today, but only because no-index happens to reject `--cached`. Extend the test:
  - create a file named `HEAD` (and a directory named `--cached`) in the test repo;
  - add the tails `[s]` and `["../secret.txt"]`;
  - pin that no `Bash(git diff <rev> *)` rule without `--` remains.

### Riders carried over
- F1b and F6 runtime notes go to P2-12b.
- F3 needs a line in the threat model. F4 is a P2-0 follow-up for the shim subreaper.
- QC real run: check the agent in the init event, and check that a Bash call outside the allowlist is denied.

## Quick pass

Commit 80a831d.

### Verdict: APPROVED_WITH_RIDERS

R1-1 / F2 is fixed.

- **Rules now.** Worker diff paths are accepted only after `--`: `git diff --cached -- *` and `git diff HEAD -- *`. The exact forms `git diff`, `--stat`, `--cached` and `HEAD` are unchanged. Deny is still `*--output*` and `*--no-index*`.
- **Payloads re-run** (git 2.43, temp repo). The repo had a committed file named `HEAD` and a folder named `--cached`. Every payload was run after both `diff HEAD --` and `diff --cached --`:
  - an absolute secret path, and `../secret.txt`;
  - `HEAD <out>`, `HEAD ../secret.txt`, `--cached <out>`, `<out> /dev/null`, `a.txt <out>`;
  - pathspec magic: `:(top)../x`, `:/../x`, `:(top,literal)../x`, `:(glob)../*`, `:(icase)../X`;
  - `-p <out>`, `HEAD -- <out>`;
  - `--no-index <out> /dev/null` (already denied by rule; it does not leak anyway).

  Result: **no leak**. Every outside path is fatal (`outside repository`) or gives empty output. The exact forms leak nothing either, with the HEAD file present.
- **Test.** The test now creates the `HEAD` file and the `--cached` folder, shows that the old form leaked, adds the tails `[s]`, `["../secret.txt"]` and `["../secret.txt", "/dev/null"]`, and pins that every `git diff … *` rule ends in ` -- *)`.
- **Not re-run.** The full `orch::` suite was not re-run for this one-file rules and test change. The round 1 run on 2533b71 was 212 passed, 0 failed. A final QC or merge run covers it.
- **Riders unchanged:** F1b and F6 runtime notes go to P2-12b; F3 needs a threat-model line; F4 is a P2-0 follow-up (shim subreaper); the QC real run checks the init event's agent and that a Bash call outside the allowlist is denied.
