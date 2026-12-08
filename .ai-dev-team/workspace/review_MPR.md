# Review MPR — code + security (by reading, USER-20)

Scope: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-mpr show b465994` (one commit over team/ws2 ae1b9e8). Spec 01_spec-ws2.md Addendum 3; notes 04_dev_MPR.md (MPR-a/b/c). No cargo run; the reviewer wrote no project file (BASE-50: none).

Verdict: **CHANGES_REQUESTED** — 1 blocker, 1 major, 4 minor.

## Findings

[blocker] crates/vr-ide/src/orch/mon_pr.rs:1052-1083, 1108, 1125 (with :539-556) — a revert reads the run before it takes WORK_LOCK, then "repairs" the branch back over the lane's recorded, pushed commit
Scenario: P-1 is `in PR` at commit A (run head A). The PR lane claims P-2 and holds WORK_LOCK while check-plugin.py, the push and gh run (seconds). The user presses `r` on P-1: `revert` snapshots `run` (head = A) and `later` (P-2 not yet recorded) under the store lock only, then waits on WORK_LOCK (`start_revert`, monitor_tab.rs:1645, checks only the view's own job, not the lane). The lane moves the branch to B (parent A), records head = B, pushes B, opens/edits the PR, and releases the lock. The revert then calls `repair_branch(work, branch, A)`: the branch is at B and parent(B) == A, so it moves `team-rules/<n>` back to A, dropping B, a commit that is recorded and already on GitHub. The revert commit R goes onto A, the store sets head = R, and the push of R is rejected as non-fast-forward. Result: `push = Refused` and a false "could not be pushed ... no access" notice whose `git push` command fails too. Every later commit of the run stays local, the revert never reaches the PR, and the store says P-2 is in PR at B, which is not in the branch's history. Also, when B touches P-1's files, the stale `later` list lets a revert through that should be refused.
Fix: (1) In `revert`, take WORK_LOCK first, then read `run`, `held`, `stored` and `later` from the store while holding it. (2) `repair_branch` drops the one-ahead commit only when no `PrCommit` of the store names it; otherwise it refuses. (3) Have the lane and a revert exclude each other in the store too: for example, `claim_auto` refuses while a revert is in progress, or the revert marks the proposal `applying` like an approve does. Add a test that starts a revert while a lane commit holds the work clone (a gate that blocks on a channel) and asserts that the branch keeps B, R's parent is B, and `push == Pushed`.

[major] crates/vr-ide/src/orch/mon_pr.rs:600-607, 894-907 — a new run's branch number ignores branches that already exist on origin, and any refused push is reported as "no access" for the rest of the run
Scenario: `next_number` skips only local branches (`branch_oid`). This happens when the work clone was re-cloned (deleted by hand or by a cleanup, or `team.plugin_work` changed), on a second machine, or after the monitor store was reset. Origin then already has `team-rules/1` (an unmerged or undeleted PR branch), and the store floor gives 1 again. The first push is rejected as non-fast-forward. `publish` maps every push error to `PushState::Refused`, and `no_access` tells the user they have no access. The run's remaining commits stay local, with no PR (AC-M1 and AC-M2 fail in that state). docs/team.md says the number is "never a branch that already exists", which the code does not check for remote branches.
Fix: before using `n`, list the remote names (`git ls-remote <url> refs/heads/team-rules/*` through a new read-only WorkClone verb, or fetch `refs/heads/team-rules/*` into `refs/remotes/origin/`) and skip every taken number. Optionally tell "rejected (non-fast-forward)" apart from an auth failure in the notice text.

[minor] crates/vr-ide/src/orch/mon_pr.rs:795, 894 — turning the monitor off does not stop a commit already claimed
Scenario: the lane claims P-3 while the monitor is on. The user switches the monitor off during the check, and the commit is still made, pushed and the PR updated. AC-M3 says "monitor off → nothing committed".
Fix: before `set_rules_branch` and again before the push, re-read `state.on` (for `How::Auto`) and, when it is off, give the proposal back (`waiting`, still in `tried`).

[minor] crates/vr-ide/src/orch/mon_pr.rs:296-307, 955 — gh inherits `GH_HOST`/`GH_REPO`, and `--repo` has no host
Scenario: a user with `GH_HOST=ghe.example` exported gets `gh pr create --repo acme/ai-dev-team` sent to the enterprise host. `pr_url` then refuses the printed address, so the store sets `pr_refused`, while a PR may have been opened on the wrong host with the body.
Fix: pass `--repo github.com/<owner>/<name>` and drop `GH_HOST`, `GH_REPO` and `GH_ENTERPRISE_TOKEN` from the child environment.

[minor] crates/vr-ide/src/orch/runtime/monitor.rs:771 (`run_key_of`) — the run key comes from the current view, so one team run can get two PRs
Scenario: after a restart, the lane ticks before `set_leader` arrives. A waiting, untried proposal is committed under `runtime:<epoch>` (new branch + PR); the next ones go to the `leader:<id>` run from before the restart. Result: two PRs for one team run (D-WS2-8: one branch per team run).
Fix: skip the lane while no leader is known (USER-13: decided by code), or key the run by the proposal's own scan/run record instead of the view's current leader.

[minor] crates/vr-ide/src/orch/mon_pr.rs:894 / docs/team.md "Access" — D-WS2-9 names "`gh` signed in with push permission" as an access path, but the push uses only the git credential helper
Scenario: gh is signed in but git was never set up for gh's credentials (`gh auth setup-git` declined). The push fails and the user gets the no-access notice, although D-WS2-9 counts that user as having access.
Fix: when the helper push is refused and gh is signed in, retry once with a per-call `credential.https://github.com.helper=!<abs gh> auth git-credential` (this call only, so USER-4 holds and no config is written), or record in the spec decision that only the git helper counts.

Checked and fine: `push_rules_branch` (`rules_ref` accepts only 1-9 digits, refuses the plugin branch name, adds no `+` or `--force`, and passes the refspec after `--`; branch names are code-built). `github_repo` accepts only an exact `https://github.com/<o>/<r>`, with no leading `-`, `.` or `..`, so a local path or another host never reaches gh. gh runs through argv only: absolute path, cwd `/`, `GIT_*` dropped, process group killed at timeout. Errors go through `redact` before the tail is cut. `plugin_repo` cannot carry userinfo (vr-config `valid_plugin_repo`). Model text appears only as an indented block after a blank line, with control characters replaced; `changes_row`/`commit_message` pass the secret and MON-6 filters. Approve and the lane exclude each other through the `applying` state, and check/reject require an OPEN state. No git call runs under the store lock (`number_floor` split). The store is written before the push, so no unrecorded commit is ever pushed. `release_applying` runs at start. `stop_lane` waits STOP_WAIT, then detaches, and the store refuses its writes. No reference to `apply_d1`/`plugin_push`/`validate_d1`/`landing_unsettled` remains; en/vi `[mon_pr]` keys match.

## Files read
| File | Status |
|---|---|
| README.md | read |
| crates/vr-git-write/src/cmd.rs | read |
| crates/vr-git-write/src/lib.rs | read |
| crates/vr-git-write/src/work.rs | read (diff + rules_ref, fetch, push_rules_branch) |
| crates/vr-git-write/tests/work.rs | skipped — test moves of plugin_push → push_rules_branch, covered by notes; spot-read not needed for findings |
| crates/vr-ide/src/ai/monitor_approve_tests.rs | skipped — tests; names checked against notes |
| crates/vr-ide/src/ai/monitor_tab.rs | read (diff + check/approve/reject/shutdown) |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read (key parity checked) |
| crates/vr-ide/src/orch/mod.rs | read |
| crates/vr-ide/src/orch/mon_apply.rs | read (WorkConfig, open_work; removals) |
| crates/vr-ide/src/orch/mon_apply_m7a_tests.rs | skipped — pruned tests |
| crates/vr-ide/src/orch/mon_apply_tests.rs | skipped — pruned tests |
| crates/vr-ide/src/orch/mon_model.rs | read |
| crates/vr-ide/src/orch/mon_pr.rs | read (whole file) |
| crates/vr-ide/src/orch/mon_pr_tests.rs | read (fixture, fake gh, test list, AC-M5 test) |
| crates/vr-ide/src/orch/mon_store.rs | read |
| crates/vr-ide/src/orch/runtime.rs | read |
| crates/vr-ide/src/orch/runtime/monitor.rs | read |
| crates/vr-ide/src/orch/runtime/monitor_tests.rs | skipped — tests (`pr: None` + 2 lane tests per notes) |
| crates/vr-ide/src/place_audit_tests.rs | read (diff) |
| crates/vr-ide/src/ui/orch_monitor.rs | read |
| crates/vr-ide/src/ui/tests/orch_monitor_tests.rs | skipped — render test |
| docs/team.md | read (added lines) |

## Rule check MPR
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | files match the board row (+ mod.rs, place_audit_tests.rs, mon_apply tests pruned with the removal) |
| BASE-2 | pass | i18n placeholders match call sites; store schema additive (`pr` serde default) |
| BASE-6 | pass | English, why-comments, no bug history seen |
| BASE-7 | pass | b465994: author mvanvu, English imperative, no AI attribution |
| BASE-8 | n-o | no dependency added |
| BASE-9 | pass | argv-only gh, redaction, no creds in URL/body; GH_HOST passthrough filed minor |
| BASE-12 | pass | tests use temp bare origins and a fake gh |
| BASE-16 | pass | Reuse table; shell_quote, redact, run_gate, find_program reused; capabilities line added |
| BASE-20 | pass | grep: no `apply_d1`/`plugin_push`/`validate_d1`/`landing_unsettled` left in code, i18n, docs |
| BASE-21 | pass | notes hold only fake test tokens |
| BASE-22 | pass | `[mon_pr]` beside `[mon_apply]`; key names follow neighbours |
| BASE-23 | pass | lane, `a`, `r`, `d`, restart paths each have a test (notes tables) |
| BASE-25 | n-o | batch mode (USER-20): guard at the gate |
| BASE-26/27/28/30/36/37/39/42/44/47/48/53/55 | n-o | not applicable (no rewrite, shared data, third-party code, schema migration, test settings, fake adapter, fixed value, machine state, reset value, e2e for TUI) |
| BASE-32 | pass | D-WS2-8/9 followed (a kept optional per notes decision); gh-only access gap filed minor |
| BASE-33 | n-o | gh/credential helper are runtime inputs |
| BASE-35 | pass | USER-13/USER-20 below |
| BASE-38 | pass | rustfmt on own files only (notes) |
| BASE-45 | pass | AC-M1..M5 in spec Addendum 3 with the same text |
| BASE-46 | n-o | runtime evidence pending batch gate |
| BASE-52 | n-o | no request closed |
| AC-M1 | pass | `commit` → push → `gh pr create`, url stored, view `in PR` + commit + PR header (by reading) |
| AC-M2 | fail | same-branch commits + `pr edit` correct, but a team-rules/<n> taken on origin breaks the run (major) |
| AC-M3 | pass | one push try per run (`PushState::Refused`), notice with both commands, `next_auto` None while off; claimed-then-off edge filed minor |
| AC-M4 | fail | revert + merged/closed → new run correct alone; revert racing a lane commit drops a pushed commit (blocker) |
| AC-M5 | pass | no `+`/`--force`, plugin branch refused in `push_rules_branch`, fixed title, body template with indented model text, redaction |
| D-WS2-8 | pass | per-run branch from fresh tip, auto commit while on, r/d revert, safety named (subject to blocker) |
| D-WS2-9 | pass | access by push result, one notice, no retry loop, branch-only off GitHub, closed PR → new run (gh-only path minor) |
| USER-13 | pass | run, number, base, pick, access, retry decided by code; run-key source filed minor |
| USER-20 | pass | only `cargo check` ran (2×, run-heavy); reviewer ran no cargo |

CHANGES MPR — blocker 1, major 1, minor 4

## Re-check (fix round 1)
Diff: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-mpr show HEAD` (5e1ec8f). Read only, no cargo, no project file written.

| Finding | Result | Evidence |
|---|---|---|
| blocker: revert vs lane | fixed | `mon_pr.rs` `revert` now takes `WORK_LOCK` before it reads run/held/stored/later. `commit` holds `WORK_LOCK` from `current` through `publish` (push + gh), so a revert can only see a head that is already recorded and pushed. `repair_branch(.., recorded)` refuses a branch sitting on a recorded commit. Lock order stays WORK_LOCK → store on every path. Not adding a store-level exclusion is accepted: WORK_LOCK is process-wide and covers the whole revert, including its reads, and the orchestrator lock keeps other vr-ides out. Test `a_revert_waits_for_a_lane_commit_that_holds_the_clone_and_builds_on_it` asserts R^ = B, R^^ = A, origin == head, `Pushed`. |
| major: origin numbers / rejection | fixed | `WorkClone::remote_rules_branches`: `ls-remote -- <url> refs/heads/team-rules/*`, no credentials, `refuse_foreign`, read-only. `next_number(.., on_origin)` skips those names; an ls-remote failure refuses the commit instead of guessing. `WriteError::PushRejected` (git's `(non-fast-forward)` / `(fetch first)` under LC_ALL=C) gets its own `mon_pr.push_rejected` notice, with no commands and no gh retry. |
| minor 1: off mid-commit | fixed | `How::Auto` re-reads `state.on` after the gate and again inside the recording write (the `off` flag is reset on a stale retry). When off: `undo_branch` runs, the proposal goes back to `waiting` (still in `tried`), and `mon_pr.switched_off` is shown. |
| minor 2: gh host/env | fixed | `GH_DROP_ENV` (GH_HOST, GH_REPO, enterprise tokens) is removed from gh's env. `--repo github.com/<o>/<r>` (`repo_arg`) is used in argv and in the hand command. |
| minor 3: run key before leader | fixed | The lane returns until `view.leader` is non-empty and builds `leader:<id>` from that same read. The view's approve and revert keep `run_key_of` (user action). |
| minor 4: gh signed in (leader ruling) | fixed | The retry happens only on `WriteError::Failed`, not cancelled, on GitHub, after `gh auth status --hostname github.com` succeeds. `push_rules_branch_via_gh` passes `credential.helper=` and then `!<gh> auth git-credential` as per-call `GIT_CONFIG_*` env: nothing is written, and global/system config stays off (`GIT_CONFIG_GLOBAL=/dev/null`, `NOSYSTEM`). The gh path must be absolute and only `[A-Za-z0-9/._+-]`, so the `sh` that runs the helper sees no space, quote, `$`, `;` or backtick (unit test). Refspec guard unchanged (`check_rules_push` → `rules_ref` + plugin-branch refusal, used by both pushes). |

New issues: none blocking. The push and the gh retry are still guarded by `rules_ref`, there is still no `+` or `--force`, and the plugin branch is still refused. Errors still go through `clean`. The new en/vi keys are both present with the same placeholders. I checked that `repair_branch` cannot block a normal run: the store's `head` and `commits` change in the same write, so a branch sitting on a recorded commit other than `head` can only come from outside vr-ide.

Rule check update: AC-M2 pass (origin numbers skipped, rejection named) · AC-M3 pass (off re-checked; a second push only through gh, per the leader's ruling) · AC-M4 pass (revert serialized with the lane) · D-WS2-9 pass (gh signed in counts as access) · USER-13 pass · USER-4 pass (no config written) · BASE-9 pass (gh helper path restricted, env pruned).

APPROVED MPR — blocker 0, major 0, minor 0 open
