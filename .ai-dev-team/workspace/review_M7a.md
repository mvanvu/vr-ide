# Review M7a — D1 work clone and push path

Scope: `git -C .claude/worktrees/m7a diff master...HEAD` (task commit 858c081, master merge 78ba12e).

**Verdict: CHANGES_REQUESTED** (1 blocker/high, 2 major, 4 minor)

## Findings

1. [blocker / high] crates/vr-git-write/src/work.rs:29-44, 215-220 — CWE-441: the clone's config deny-list can be bypassed, so the fetch and the push can be sent to another URL
   - Data path: the work clone's `.git/config` or `.git/config.worktree` → `git fetch <url>` / `git push -- <url>`.
   - Bypass (a): git takes a remote named by the exact URL string. A key `remote."<team.plugin_repo>".url` or `.pushurl` redirects an explicit-URL fetch or push. `FOREIGN_REMOTE_KEYS` lists only `.proxy`, `.uploadpack`, `.receivepack` and `.vcs`. Probe (git 2.43, scratch repos): with `remote.file://$S/real.git.url = file://$S/decoy.git` set, `git ls-remote file://$S/real.git` listed the decoy's `refs/heads/decoyonly`.
   - Bypass (b): `local_keys()` reads `git config --local` (plugin.rs:199), and that does not list `.git/config.worktree`. With `extensions.worktreeConfig=true`, `--local` showed only `extensions.worktreeconfig`. The `url.file:///evil.insteadof` key in the worktree file was still applied (`--get-regexp` returned it).
   - Also missing from the list: `core.alternateRefsCommand` (run by fetch when alternates exist) and `gpg.*program` together with `push.gpgSign`.
   - Impact: the push, carrying the user's credential helper, goes to another repository on the same host. A redirected fetch gives an attacker the base, and `scripts/check-plugin.py` from that base then runs as the user with HOME (mon_apply.rs:207-260). In effect, writing to the config of a clone the user opens as a workspace (P4-6 edit grant) gives code execution.
   - Tests: the R1 decoy test sets only `remote.origin.*`, so it misses both bypasses.
   - Fix: read the keys with `git config --list --show-scope --name-only -z` (without `--local`) and judge every `local` and `worktree` entry, or refuse `extensions.worktreeconfig`. Refuse any `remote.<sub>.*` whose subsection contains `:` or `/`, or better, any `remote.*.url` or `remote.*.pushurl` other than a plain nickname. Add `core.alternaterefscommand` and `gpg.` to the list. Add tests for `remote.<url>.pushurl` and `config.worktree` insteadOf, each asserting that the decoy stays empty.

2. [major / high] crates/vr-ide/src/orch/mon_apply.rs:417-437 — SEC-M6 / D118-3: `apply_d1` lands Code-class proposals
   - The problem: `check_approval` returns a `Validated` of any `kind`, and `apply_d1` never checks `v.proposal.kind == Text`. Targets outside `skills/**` and `agents/**`, and executable files, are classed Code, not refused (mon_validate.rs:590).
   - Scenario: an approved Code proposal reaches D1, for example from a caller bug in M6b or M9, or a dialog that lets the user approve Code with destination Repo. Its target is `scripts/check-plugin.py`. The model-written script is committed, then run unsandboxed as the gate, then pushed. This breaks SEC-M6's "a proposal cannot weaken its own gate" and "Code approval … writes nothing else".
   - USER-13: this is a decision code can make, so it must not rest on the caller.
   - Fix: refuse with `NotApplied`, writing nothing, unless `v.kind == ProposalKind::Text` and `v.code_reasons.is_empty()`. Do this after the first `check_approval` and again after the retry's. Add a test with a Code proposal that targets the check script.

3. [major] mon_apply.rs:478-511 — a push that landed is recorded as `push-failed` when the fetch after it fails
   - Scenario: `plugin_push()` returns Ok, then `fetch()` errors (network drops right after the push). `after` is Err, so the landing is not judged merged. The error reads "origin does not hold the pushed commit". `reset_branch` puts the local branch back on the old tip, `moved=false`, and the result is `PushFailed`.
   - Consequence: `PushFailed` is not `in_progress()`, so `reconcile` never corrects it. The commit is on origin while the proposal shows push-failed. A re-approval then turns `stale` against its own change.
   - The same holds for push Err plus fetch Err, where origin's state is unknown.
   - Fix: when the fetch after the push fails, do not settle. Keep the record in `Pushing`, end with an `Unsettled`-style notice, and let `reconcile` judge from origin. Add a test with a fetch failure injected after the push.

4. [minor] mon_apply.rs:687-703 (reconcile) with 400-408 — an aborted vr-ide commit can block every later landing
   - Scenario: `reset_branch` in `reconcile` fails (the clone is dirty at start). The record becomes `Aborted` and the local branch keeps vr-ide's commit.
   - Once the clone is clean again, every `apply_d1` stops on `WorkAhead`, whose notice asks the user to "push or remove" that aborted commit.
   - Fix (USER-13): in `apply_d1`/`check_ready`, when local is ahead only by the commit of an `Aborted` record (or `local_head` equals it), reset to origin automatically.

5. [minor] work.rs:421-436 — a gate interrupted by a crash or panic leaves its checkout behind
   - What is left: the `.vr-ide-gate-*/tree` linked worktree (a full checkout) under `<state>/team`, still registered in the clone. `worktree prune` keeps it because the folder exists, and `reconcile` does not remove it.
   - Fix: in `reconcile` (or `open_work`), `worktree remove --force` every registered worktree under `scratch/.vr-ide-gate-*`, then prune.

6. [minor] mon_apply.rs:472, 499-511 and en.toml/vi.toml `push_failed` — the push-failed notice can be wrong, and a dirty clone ends the proposal for good
   - `push_failed` is also used when `fast_forward` fails before any push, for example when the user dirtied the clone during the gate of up to 10 minutes. That ends the proposal as `push-failed` for good, where it should be `Refused` and stay waiting.
   - When `reset_branch` fails, the notice text claims "the work clone is back on the repository's branch", while the error says it was not put back.
   - Fix: when `fast_forward` fails, delete the rules branch and return `Refused`. Give the notice a separate key (or variant) for the case where the reset failed.

7. [minor] mon_apply.rs:546-558 — when the check script is missing, the landing passes and the user is never told
   - Scenario: the commit has no `scripts/check-plugin.py`, so the gate passes and lands without running anything. The "no check ran" tail is dropped and the `merged` notice does not say it.
   - D118-3 says the landing is "gated by check-plugin.py".
   - Fix: keep the no-check rule if it is intended, but record the tail in `gate_log` and add "(no check ran)" to the merged notice. Alternatively, refuse to land.

## Brief items
- Push argv: `push --quiet --no-verify --recurse-submodules=no -- <url> refs/heads/<b>:refs/heads/<b>`. The branch is validated as `MainBranch`, so it cannot start with `-`, `.` or `/`. There is no `+` and no `--force`, and nothing comes from the proposal. Credentials: the user's `credential.*` entries only, taken from `--system` and `--global`, after `credential.helper=""`. `GIT_CONFIG_GLOBAL=/dev/null` and `NOSYSTEM` are set, and `GIT_*` is stripped from the environment. pass, except finding 1.
- Dirty or wrong-branch refusal, DM7a-10 (the parent is never created, and an existing symlink or non-directory is refused), and the `TreeReader` refusals (inherited from `PluginRepo::tree`, R3): pass.
- `team-rules/<n>` uses a compare-and-swap create, move and delete. `reconcile` deletes by the branch's current value, which is acceptable because only in-progress records are touched.
- check-plugin.py runs from a temporary checkout of the commit and is not sandboxed: it gets PATH, HOME and TMPDIR. This is acceptable only for code the user has already merged on the true origin, so findings 1 and 2 must be fixed.
- Retry happens only when origin moved; a changed target gives `stale`; a second failure gives one notice: pass (R4-R6). `reconcile` takes origin as the judge: pass (R8), except finding 3.
- The place_audit entry for `orch/mon_apply.rs` is justified. It matches mon_store, mon_digest and mon_collect (AC-M14, local-only monitor), and the file takes no `Place`. M9 must call D1 only from the local runtime.
- i18n: one `[mon_apply]` and one `[ai_roots]` table in each of en and vi, 14 keys each, placeholders match. The merge only appended P4-6's block: pass.
- Red proofs R1-R9: the tests exist and the `.orig` copies are in qa-artifacts/M7a. R1 does not cover the bypasses in finding 1.
- Grep of added lines for `|| true` and `&& false`: empty.

## Rule check M7a
| ID | Status | Evidence |
|---|---|---|
| USER-13 | fail | Findings 2 and 4: decisions code can make are left to the caller or the user. |
| D118-3 | fail | Finding 2 (Code class can land); the rest passes. |
| D119-5 | fail | Finding 1: the "explicit URL" can be redirected by the clone's config. |
| D125 | pass | Tests set HOME and XDG to temp folders; no real account or credential is read. |
| D137 | pass | `[mon_apply]` en and vi; notice test. |
| SEC-M6 | fail | Finding 2. |
| BASE-16 | pass | Reuses `PluginRepo`, the runner, `TreeBase::load`, `check_approval` and `tail_of`. |
| Red proofs | pass | R1-R9 checked against the tests and the artifacts. |

## Files read
- crates/vr-git-write/src/work.rs — read
- crates/vr-git-write/src/cmd.rs — read (diff plus `git_plugin`, `child_env`)
- crates/vr-git-write/src/plugin.rs — read (diff plus `local_keys`, `foreign`)
- crates/vr-git-write/src/lib.rs — read
- crates/vr-git-write/tests/work.rs — read (push and credential tests, fixture env)
- crates/vr-ide/src/orch/mon_apply.rs — read
- crates/vr-ide/src/orch/mon_apply_tests.rs — read (fixture, test list)
- crates/vr-ide/src/orch/mon_model.rs, mon_store.rs, merge.rs — read
- crates/vr-ide/src/place_audit_tests.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read (diff and merge 78ba12e)

---

# Re-review M7a — fix round 1 (dcf7b1f)

**Verdict: APPROVED**

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | Config deny-list bypass | fixed | `config_keys` lists every scope (`--show-scope -z`) and skips only `command`, the runner's own env entries. I checked the output format in scratch: `scope NUL name NUL` per entry; `config.worktree` entries show as `worktree`; a malformed list is refused. `foreign_key` refuses any `remote.<sub>.*` whose sub contains `:`, `/` or `\`. `core.alternaterefscommand`, `gpg.` and `push.gpgsign` were added. Tests `a_remote_named_by_the_url_…` (url and pushurl) and `an_insteadof_in_the_worktree_config_is_refused` assert that fetch and push are refused and that the decoy's `for-each-ref` is empty. R10–R12. |
| 2 | Code proposal lands | fixed | `not_text` (Text kind and no `code_reasons`) runs after the first `check_approval`, before anything is written. It runs again after the retry's, where the rules branch is deleted and the result is Refused. R14 is red without it. The retry check cannot be reached, because the class is part of the approved hash; it is kept as defence in depth. |
| 3 | Unsettled push | fixed | When the fetch after the push fails, the result is `Outcome::Unsettled`: the record stays `Pushing` with gate_log and the proposal is `Applying`. Nothing is reset. `reconcile` picks it up (`in_progress`) and judges it from origin, then `drop_left` removes the commit when it did not land. R15. |
| 4 | Abandoned commit (DM7a-12) | fixed | `drop_left` resets only when `local` itself is an abandoned record's commit and its parent is on origin's tip. It uses `reset --keep`, which needs a clean tree on the branch. So the only commit that leaves the branch is that vr-ide commit: a user commit on top makes `local` differ, and is never dropped. It is also tried before WorkAhead (`contains(...) \|\| drop_left`). R16. |
| 5 | Gate leftovers | fixed | `remove_stale_checkouts` acts only on direct children named `.vr-ide-gate-*` that are real folders (`symlink_metadata`, links skipped). It runs `worktree remove --force` on `tree`, then `remove_dir_all`, then prune. The test keeps the symlink, `keep-me` and `work`. R13, R20. |
| 6 | Dirty clone and failed-reset notices | fixed | A fast-forward failure gives `Refused` with `work_unusable`, record `Failed`, and the proposal waits (R17). `PushFailed { put_back }` selects `push_failed_kept` (R18). |
| 7 | Missing check script | fixed | `Merged { checked }` selects `merged_unchecked`, and gate_log keeps "no check ran" (R19). |

- i18n: `push_failed_kept` and `merged_unchecked` exist in en and vi `[mon_apply]` with matching placeholders (`{id}`, `{error}`; `{id}`, `{branch}`, `{commit}`, `{script}`). The vi text is accurate. Each variant has its own literal `tf` call.
- The grep of the HEAD commit's added lines for `|| true` and `&& false` is empty.

Notes (no change needed for this row):
- a. The "user's own commit is never dropped" test passes `left = []`. A case with `left = [c]` and a user commit on top of `c` would pin the rule directly. The code is correct by construction (`left.contains(local)`).
- b. For M9: `reconcile` now deletes every `.vr-ide-gate-*` folder under `<state>/team`. It must run under the monitor's single-instance lock, or a second vr-ide start would remove a gate checkout that is still running (the gate errors; no data is lost).
- c. An `Unsettled` landing is settled only at the next start. M9 may call `reconcile` earlier, at the next idle point, so the next proposal does not stop on `work_ahead` in the meantime.

## Rule check M7a (round 1)
| ID | Status | Evidence |
|---|---|---|
| USER-13 | pass | The Text-only check, settling from origin, dropping its own commit, leftover cleanup and the dirty-during-check decision are all made by code. |
| D118-3 | pass | Text only; a landing with no check is reported as such. |
| D119-5 | pass | The URL can no longer be redirected by the clone's config in any scope. |
| SEC-M6 | pass | `not_text`, R14. |
| D125 | pass | Tests use a temp HOME. |
| D137 | pass | New keys exist in en and vi. |

## Files read (round 1)
- crates/vr-git-write/src/work.rs — read (diff)
- crates/vr-git-write/tests/work.rs — read (new bypass and leftover tests)
- crates/vr-ide/src/orch/mon_apply.rs — read (diff)
- crates/vr-ide/src/orch/mon_apply_tests.rs — read (drop_left and leftover tests)
- crates/vr-ide/src/orch/mon_model.rs, i18n/en.toml, i18n/vi.toml — read (diff)
