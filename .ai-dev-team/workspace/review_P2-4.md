# Review P2-4 — crates/vr-git-write

Verdict: **CHANGES_REQUESTED** (0 blocker, 4 major, 4 minor)

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a12c897691d4b797c (uncommitted). `cargo test -p vr-git-write` rerun by the reviewer: 9 + 18 passed.

## Findings

1. [major / security high] crates/vr-git-write/src/lib.rs:193-198, 212-213, 254, 291, 443-449 — verbs never check that the directory is a linked worktree of this repo (SEC-O1, SEC-O2)
   Scenario: `<root>/.claude/worktrees/_integration` exists as a plain directory with no `.git` file (its `.git` file was deleted, the worktree add was killed halfway, or something else created the directory). git looks upward for the repo, so `checkout --detach <oid>` runs in the **main** worktree and detaches it from master, `merge_no_ff` merges `team/x` straight into master without the gates, and `merge_abort` aborts the user's own merge. In the same way, an agent that deletes `.git` in its own task worktree makes `commit_files` commit `.claude/worktrees/<name>/<path>` onto master (when `.claude` is not ignored). Each case gets past "master moves only by ff".
   Fix: add a `linked_worktree(path)` check used by every verb that runs git in a worktree. `rev-parse --path-format=absolute --show-toplevel --git-dir --git-common-dir` in `path` must give toplevel == path (canonical), common dir == the root's common dir, and git dir != common dir. For `commit_files`, also check that `symbolic-ref HEAD` is under `refs/heads/team/`. Add tests with a plain `_integration` directory and with a task directory whose `.git` was removed: each verb refuses, and master and the main HEAD stay unchanged.

2. [major / security medium] crates/vr-git-write/src/validate.rs:163-181 — a directory path commits everything under it (SEC-O3, API part)
   Scenario: `commit_files(wt, ["src"], ..)` with `src/new/` untracked runs `git add -- src`, which stages every untracked file below it, and `commit --only -- src` commits them all. This breaks the doc "Commit exactly `paths`". P2-8a gets an untracked directory as one `dir/` entry from `git status` (no `-uall`), and a glob such as `src/*` matches the bare directory name.
   Fix: in `rel_path`, refuse when `symlink_metadata(root/path)` is a directory (a gitlink submodule may be allowed explicitly). Add a refusal test.

3. [major] crates/vr-git-write/src/lib.rs:274-282 (also sign.rs:458-460) — conflict and signing detection rely on English output
   Scenario: the user runs with `LANG=vi_VN.UTF-8` (or any locale whose git translations are installed). git translates "CONFLICT (content)" and "gpg failed to sign the data", so a conflict comes back as `Failed` instead of `Conflict`. A caller that follows the contract does not call `merge_abort`, the integration worktree stays mid-merge, and every later `checkout_detach` fails ("resolve your current index first"). Only `ff_only` sets `LC_ALL=C`.
   Fix: set `LC_ALL=C`, `LANGUAGE=` on the merge and commit calls (or on every call in `git_with`). Better still, detect a conflict from its state: a non-zero exit plus `rev-parse -q --verify MERGE_HEAD` in the integration worktree, or `ls-files -u` not empty. Add a test that runs the merge under a non-C `LANG` (the state check needs no installed translations).

4. [major] crates/vr-git-write/src/cmd.rs:253 — the stderr reader join has no time limit; hooks now run
   Scenario: a post-commit, post-checkout or post-merge hook starts a helper that calls `setsid` (a daemon that does not close stderr). Hooks write to git's stderr, so the helper keeps the stderr pipe open. It sits in another process group, so `kill_group` misses it, and `err_reader.join()` blocks the orchestrator thread until the helper exits, past `opts.timeout`. vr-git never runs hooks, so its runner never reaches this.
   Fix: send stderr over a channel the way stdout does. After `child.wait()` and the group kill, wait up to a short grace period (for example 2 s), then return with what stderr has so far. Do not join a thread that may never finish.

5. [minor] crates/vr-git-write/src/sign.rs:391-398 — the ssh probe gives a false refusal or skips cases that do prompt
   Scenario a: `user.signingkey = ~/.ssh/id_ed25519.pub`. git expands `~` (interpolate_path), but the probe passes the text unexpanded to `ssh-keygen -f`, gets "No such file", and every team commit is refused with `Signing` although a terminal commit works.
   Scenario b: a literal `key::`/`ssh-` key skips the probe on the assumption that it never prompts. It does prompt with `gpg.ssh.program=op-ssh-sign` (1Password approval) and with keys added via `ssh-add -c`: the agent's askpass uses the agent's environment, not `SSH_ASKPASS_REQUIRE`. The commit then waits up to the 600 s write timeout.
   Fix: expand a leading `~/` from HOME. For literal keys, write the key to a 0600 temp file and probe with `-Y sign -n git -U -f <tmp>` under the probe timeout. Add a test whose stub signer logs its argv and asserts `--pinentry-mode error` (openpgp) and the expanded `-f` path (ssh). Today's stubs ignore argv, so no test proves the probe flags are passed.

6. [minor] crates/vr-git-write/src/cmd.rs:252 — the group kill after every call also kills background work a hook started
   Scenario: a common post-commit hook such as `ctags ... &` (also `nohup`) is SIGKILLed as soon as git exits, so the commit behaves differently from the user's own commit ("hooks run as configured"). This is deliberate (no leftover processes), but it is not documented.
   Fix: document it in the crate doc and the P2-8a notes, or kill the group only on timeout or error. Finding 4 bounds the wait either way.

7. [minor] crates/vr-git-write/src/lib.rs:305-334 — the HEAD check and `merge --ff-only` are two separate steps
   Scenario: the user runs `git switch feature` in the main worktree between the `symbolic-ref` check and the merge. `feature` is then fast-forwarded to the integration commit when that is a descendant (recoverable from the reflog, no data lost).
   Fix: after the merge, check `symbolic-ref HEAD` again and report a `WrongHead`-style error that names the branch that moved. Or document the window in the API doc.

8. [minor] crates/vr-git-write/src/sign.rs:405-414, cmd.rs:150-151 — the probe looks up a bare program name through the inherited PATH
   Scenario: a PATH with an empty or relative entry runs `./gpg` from the worktree (the cwd). The git binary itself goes through `find_in_path`, which skips such entries. git would run the same program at commit time, so this adds little exposure, but it is inconsistent with the runner's own rule.
   Fix: resolve a bare program name with `find_in_path` and pass absolute names through unchanged.

`sign::enabled` runs twice per commit (lib.rs:225 then sign.rs:361). It is harmless, so it is not filed.

## Design choices
- `_integration` created on the first `checkout_detach`: **confirmed**, on the condition that finding 1 lands (the existing-directory branch must prove the directory is the linked worktree).
- Worktree paths exactly `<root>/.claude/worktrees/<name>`: **confirmed**. Symlinked `.claude` or `worktrees` is refused. A swap of those directories after the check needs write access to the repo root; this is accepted.
- Message through a 0600 O_EXCL temp file with `-F <abs path>`: **confirmed**. The path is absolute (never read as `-` or an option), the file is removed on drop, and its content goes through `message()`.
- All outer `GIT_*` scrubbed: **confirmed**. It matches SEC-O1 "never GIT_* from the environment". The identity still comes from normal git config resolution (repo, then `~/.gitconfig` and XDG through HOME), which is acceptable. Dropping vr-git's `GIT_CONFIG_GLOBAL`/`GIT_SSH` allowlist costs nothing here: there is no network, and a `GIT_CONFIG_GLOBAL` user gets the repo or HOME identity. Hooks also inherit `protocol.allow=never` and `GIT_ALLOW_PROTOCOL=none`, so a hook that fetches (for example the first run of pre-commit.com) fails visibly as `Failed`. The plan requires this, so it is accepted.
- Signing probe `--pinentry-mode error` under a timeout: **confirmed for openpgp and x509** (gpgsm accepts `--pinentry-mode`, `--batch`, `--no-tty` and `-bsau`). **Rejected as is for ssh** (finding 5). A residual window remains: the agent cache can expire between the probe and the commit, and a graphical pinentry then opens through DISPLAY until the write timeout. This is accepted and should be documented.
- `GIT_LITERAL_PATHSPECS` inherited by hooks: accepted. Removing it would make `*`, `?`, `[` and `:` in the named paths act as glob or magic pathspecs.

## Files read
- crates/vr-git-write/Cargo.toml — read
- crates/vr-git-write/src/lib.rs — read
- crates/vr-git-write/src/cmd.rs — read (diffed against crates/vr-git/src/cmd.rs: beyond hooks and filters, it drops `GIT_OPTIONAL_LOCKS`, the read-only diff/status/blame config and the GIT_* allowlist; all acceptable for writes)
- crates/vr-git-write/src/validate.rs — read
- crates/vr-git-write/src/sign.rs — read
- crates/vr-git-write/tests/write.rs — read
- Cargo.toml — read
- Cargo.lock — skipped (lockfile; +9 lines, new member entry only)

## Rule check P2-4
| Rule | Status | Evidence |
|---|---|---|
| BASE (scope, tests, notes, guard) | pass | only the listed files changed; notes have test output, guard exit 0; tests rerun 27/27 |
| BASE-16 reuse | pass | runner copied from vr-git by design (vr-git must not depend on this crate); only the hooks/filters policy and the read-only config differ |
| COST | pass | no servers or watchers; the hang test kills its group |
| SEC-O1 | fail | finding 1 (a verb can run git on the main worktree); also findings 4, 5 |
| SEC-O3 | fail | finding 2 (a directory path commits unnamed files) |

## Round 1

Verdict: **APPROVED** (0 blocker, 0 major, 2 new minor)

Scope: `git diff master...HEAD` on worktree-agent-a12c897691d4b797c (b8ab9d6 plus merge f4af307). The reviewer reran `cargo test -p vr-git-write`: 9 unit and 30 integration tests pass. Merged Cargo.toml and Cargo.lock add only the vr-git-write member, its workspace dependency and its lock package.

| Finding | Status | Proof |
|---|---|---|
| M1 plain directory falls through to main | fixed | lib.rs:418-452 `linked_worktree` (canonical toplevel == path, common == repo common, git dir != common, task HEAD under refs/heads/team/) runs before checkout_detach (existing dir), merge_no_ff, merge_abort, commit_files and worktree_remove. Tests `plain_integration_directory_is_refused_by_every_verb` and `task_directory_without_its_git_file_is_refused` (also covers detached HEAD) assert that master and the main HEAD do not change. |
| M2 directory path | fixed | validate.rs `rel_path` refuses a directory. Test `directory_path_is_refused_and_nothing_is_staged` asserts the index stays empty. |
| M3 locale | fixed | `LC_ALL=C` added to FIXED_ENV, `LANGUAGE` dropped, conflict read from state (lib.rs:372-385). `git_runs_in_the_c_locale_whatever_the_user_locale` proves the environment through a hook. The vi-locale conflict test exercises `mid_merge` but would also pass on round-0 code on this machine, which has no git translations; the C-locale test is the guard that counts. |
| M4 stderr join | fixed | cmd.rs:203-302: child waited through a channel under the deadline, detached pipe readers, 2 s grace, no join. `hook_daemon_holding_stderr_does_not_block_the_call` (setsid daemon) and `hung_hook_is_killed_at_the_deadline` exercise both paths. |
| m5 ssh probe | fixed | sign.rs:50-63 expands `~/`; sign.rs:113-140 probes literal keys with `-U -f <0600 tmp>`. The argv-logging stubs assert `--pinentry-mode error`, the expanded path and `-U`. |
| m6 group kill | fixed | Group killed only on timeout, documented in the crate doc. Test `hook_background_work_is_left_running`. |
| m7 HEAD window | fixed | HEAD re-read after the merge; a switch is reported as `HeadMoved`. Test `ff_only_reports_a_head_switch_during_the_merge` (post-merge hook switches). |
| m8 probe PATH | fixed | `resolve_program` uses `find_in_path`. Test `bare_signer_name_never_runs_from_the_worktree` (PATH `.:` with a planted signer). |

New findings:

9. [minor] crates/vr-git-write/src/lib.rs:273-280 — `MergeConflict` is decided only by MERGE_HEAD, so failures that are not conflicts are reported as conflicts
   Scenario: a pre-merge-commit or commit-msg hook rejects a clean merge, or signing fails on the merge commit (the agent cache expired after the probe). `git merge` has already written MERGE_HEAD in `prepare_to_commit`, so the call returns `Conflict` instead of `Failed`/`Signing`. P2-10 would then send the task back as conflicting with master. `merge_abort` still cleans up, so no state is lost.
   Fix: report `Conflict` only when `ls-files -u` is not empty. Check for a signing failure before the MERGE_HEAD check. When MERGE_HEAD is present without unmerged entries, return `Failed` and state in the doc that `merge_abort` is still required (or add a `MergeStopped` variant).

10. [minor] crates/vr-git-write/src/validate.rs:163-186 — a path that names a deleted directory still stages every file that was under it
   Scenario: the tracked directory `old/` is removed and `commit_files(wt, ["old"])` is called. `old` is no longer on disk, so the directory check passes, and `git add -- old` plus `commit --only -- old` commit the deletion of every tracked file under it, none of them named. Only deletions are affected; no untracked content is added. This is the same class as M2.
   Fix: refuse a path that does not exist on disk when `git ls-files -- <path>` lists more than one entry or an entry other than the path itself. Or document that P2-8a must pass the files `git status` lists one by one.

## Rule check P2-4 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | scope = crate, root Cargo.toml and Cargo.lock; notes carry the tests and the guard (exit 0); tests rerun 39/39 |
| COST | pass | tests kill their own daemon and sleep pids; no leftovers reported |
| SEC-O1 | pass | M1, M4, m5 and m8 fixed with tests that exercise each one |
| SEC-O3 | pass | M2 fixed; finding 10 is a minor leftover |

## Quick pass (2b6b622)

Verdict: **APPROVED**. #9 and #10 are fixed, nothing regressed. The reviewer reran the tests: 9 unit and 33 integration pass.
- #9 fixed: lib.rs `has_unmerged` decides `Conflict`. If the merge stopped without a conflict and left MERGE_HEAD, `merge --abort` clears it; that is an existing verb, not a reset. The call then returns `Signing` or `Failed`. Both cases are tested and confirm that MERGE_HEAD existed and the worktree ends clean: `merge_stopped_by_a_hook_is_failed_not_conflict` and `merge_signing_failure_after_the_probe_is_signing_not_conflict`.
- #10 fixed: `check_missing_paths` uses `ls-files -z --` (literal pathspecs). It refuses a missing path that has tracked entries below it and a missing path that is not tracked; the deletion of a single tracked file is still allowed. `rel_path` now also refuses FIFOs and sockets. Test: `deleted_directory_and_unknown_paths_are_refused`.
- No new findings. A path that was already removed with `git rm` is refused, but `git add` refused it before this change as well, so nothing regressed.
