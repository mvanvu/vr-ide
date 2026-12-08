# MPR Monitor: commit each accepted text proposal to one PR per team run
Worktree: /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-mpr (branch team/ws2-mpr, base ae1b9e8). Contract: 01_spec-ws2.md Addendum 3 (D-WS2-8, D-WS2-9, AC-M1..M5).
Status: DONE (MPR-a R1–R3, MPR-b R4–R6, MPR-c R7–R10). Tree compiled clean by `cargo check --workspace --all-targets` (MPR-c check 2); tests pending the batch gate (USER-20).

## Progress
- read: spec Addendum 3, task row, docs/team.md "The team monitor", orch/mon_apply.rs, vr-git-write/src/work.rs, ai/monitor_tab.rs, orch/runtime/monitor.rs, orch/tools/monitor.rs (store_proposals), ui/orch_monitor.rs, ai/monitor_approve_tests.rs, mon_apply_tests.rs fixture
- design fixed (below); code steps 1-4 done; steps 5-12 remain

## Decisions (code-decided, USER-13)
- Run key = `mon_pr::run_key(leader session, runtime epoch)`: `leader:<claude session id>` of the watched leader (MonitorLoop view.leader), else `runtime:<epoch hex>`.
- Branch `team-rules/<n>`; n = past seq.mr, every MR n and every PR run n, skipping a local branch of that name (`next_number`). Shares rules_ref's 1-9 digit rule, so it can never be plugin_branch.
- Commits built with plumbing on the run head (or on origin/<plugin_branch> fetched now for a new run); the checked-out work-clone branch is never moved (so legacy reconcile/drop_left never interacts).
- Order: validate on the base -> commit_files -> run_gate (plugin check) -> set_rules_branch -> store write (state in-pr + PrCommit) -> push -> gh pr create (first push) / gh pr edit body (later). A store-write failure moves the ref back: no unrecorded commit is ever pushed; `repair_branch` drops one unrecorded commit left by a crash.
- Push refused once -> run.push = refused, one notice with `git -C <work> push <url> team-rules/n:team-rules/n` and `gh pr create --repo o/r --base b --head team-rules/n --fill`; later commits of the run stay local, no further push attempt (AC-M3). gh create failure -> pr_refused, one notice with the command.
- Non-GitHub https or local-path plugin_repo: branch pushed, no PR (`github_repo()` = None). Tests inject `PrConfig.github`/`gh` (fake gh script) + local bare origin.
- PR merged/closed: `gh_state` (gh pr view --json state) before each commit/revert; MERGED/CLOSED -> run Closed, next proposal opens team-rules/<n+1> + new PR. gh error -> keep the branch (never a second PR on a lost connection).
- Automatic commit: monitor thread picks `next_auto` (monitor on, no repo-text proposal `applying`, oldest Waiting Text+Repo not in `pr.tried`), `claim_auto` sets Applying + tried in one write (never taken twice: no retry loop). Monitor off -> nothing auto-committed.
- `a` (decided, keep minimal churn): keeps check -> confirm dialog -> Approve for Repo text; Approve now calls `mon_pr::commit(How::Approved)` instead of mon_apply::apply_d1 (no push to plugin_branch any more). Refuse Repo approve when monitor is off (notice) so AC-M3 holds literally. The check (`check()` in monitor_tab) for Destination::Repo must call `mon_pr::validate_for_pr` (base = run head) instead of `mon_apply::validate_d1`, so the dialog blobs match what the commit replaces. Stop allocating MR numbers in approve_confirmed for Repo text.
- `r` on in-pr: reject prompt, then job `mon_pr::revert(Then::Reject(reason))` (revert commit restoring the targets' content at the proposal commit's parent; refused when a later live commit of the run touches the same targets, or the PR is closed). `d` on in-pr: job `revert(Then::Unpublish)` (state waiting + tried) then `check(act,id,Some(Override))` as a Switch.
- PR title fixed `Team monitor rule proposals (vr-ide run <n>)`; body = fixed text + per commit `### P-n · commit <short>`, `Files: path (+a −r)` from validated edits, `**Safety:** ...` line for safety proposals, model text (changes_row.change) only as 4-space indented block (no markup/mentions), capped 60k. Commit message: `P-n: <first line of commit_message>` + fixed lines (findings, check, `Safety:` line when flagged, files). Errors from git/gh go through mon_digest::redact + tail (clean()).
- gh run as plain program (absolute path from PATH abs dirs via mon_apply::find_program), cwd `/`, env minus GIT_*, GH_PROMPT_DISABLED=1 etc., process group killed at GH_TIMEOUT. No existing gh wrapper in the repo (only ai/changes.rs lists ~/.config/gh as a credentials path).
- Legacy `mon_apply::apply_d1` stays in the code (tests + reconcile of old MR records) but is no longer called from the view; follow-up: delete it and its tests once the gate is green (out of scope churn).

## Done (files)
1. crates/vr-git-write/src/work.rs: `WorkClone::push_rules_branch(name)` (rules_ref-only refspec, no +/--force, user credential.* like plugin_push); module doc updated.
2. crates/vr-ide/src/orch/mon_model.rs: `ProposalState::InPr` (wire `in-pr`); `PushState`, `PrRunState`, `PrCommit`, `PrRun` (+`commit_of`), `PrBook` (runs, tried, gate_logs; `open_run`, `holding`, `is_empty`); model tests extended.
3. crates/vr-ide/src/orch/mon_store.rs: `MonitorFile.pr: PrBook` (serde default, skipped when empty; schema unchanged).
4. crates/vr-ide/src/orch/mon_apply.rs: `find_python` -> `pub(crate) find_program(path, name)`; `drain`, `collect`, `not_text` pub(crate); `run_gate(work, gate, scratch, commit)` pub(crate) (apply_d1 call updated).
5. crates/vr-ide/src/orch/mon_pr.rs (NEW, complete draft): GhRepo/github_repo, PrConfig::new, run_key, PrNote, next_auto, claim_auto, rules_of, gh(), gh_state, pr_url, pr_title, pr_body, commit_message, repair_branch, current, next_number, validate_for_pr, PrJob, How, commit(), publish(), no_access, pr_command, Then, revert(). Declares `#[path = "mon_pr_tests.rs"] mod tests;` (file NOT written yet).

## Remaining (in order)
6. orch/mod.rs: add `pub mod mon_pr;` (after mon_override). Write orch/mon_pr_tests.rs (fixture: copy the Fx of mon_apply_tests.rs: temp HOME with git identity, seed repo, bare origin `origin.git` branch main, WorkConfig on `state/team/work`, PluginCheck with env; fake gh = sh script in temp dir logging argv to a file, reading stdin to body file, printing `https://github.com/acme/ai-dev-team/pull/7` on `pr create`, printing contents of a state file on `pr view`). Tests: AC-M1 first proposal -> origin has refs/heads/team-rules/1 with new text, main untouched, one `pr create --repo acme/ai-dev-team --base main --head team-rules/1`, url stored, state in-pr; AC-M2 second proposal (other target agents/reviewer.md) -> 2 commits same branch, still one pr create, one pr edit; AC-M3 origin pre-receive hook `exit 1` counting calls -> one push attempt, local commits kept, notice has `git -C` and `gh pr create`, second proposal: no push (hook count stays 1); next_auto None when state.on=false; AC-M4 revert -> branch head is revert, file text original, state rejected w/ reason; `pr view` -> MERGED -> next proposal on team-rules/2 + second pr create; AC-M5 origin main never moves, a branch moved elsewhere on origin is not overwritten (push rejected, not forced), body has model text only in indented lines (change text with "@octocat" and "# heading"), safety named in commit message and body; non-GitHub (github None) -> branch pushed, gh never called; gate failure -> gate-failed, no branch, no push; github_repo parse cases; claim_auto never takes a proposal twice.
7. orch/runtime/monitor.rs: MonitorSetup gets `pr: Option<mon_pr::PrConfig>` (runtime.rs start_monitor: `pr: Some(PrConfig::new(WorkConfig::new(&state, team)))`; monitor_tests.rs 3 literals at lines ~220, 637, 871: `pr: None`). MonitorLoop + Ctx keep `epoch`; `MonitorLoop::run_key()` -> `mon_pr::run_key(view.leader, epoch)`; Orchestrator `monitor_run_key() -> Option<String>`. PR lane on the monitor thread: after each `step`, if a lane job finished take its Vec<PrNote> -> shared.notice(text); else if pr config set and `next_auto` Some and `claim_auto` true -> spawn thread `vr-monitor-pr` running mon_pr::commit(How::Auto(ctx with identifiers=self.identifiers(), rules=rules_of(scan))) with PluginCheck{cancel}, scratch `<state>/team`; on loop exit set cancel, wait STOP_WAIT, join if finished.
8. ai/monitor_tab.rs: Hooks + Act get `pr: PrConfig` and `run: String` (production Act: PrConfig::new(work.clone()), o.monitor_run_key()); check(): Repo -> mon_pr::validate_for_pr; approve_confirmed: Repo text -> refuse when monitor off (new key orch_monitor.pr_off), drop the MR number allocation; apply(): (Text, Repo) -> mon_pr::commit(How::Approved) mapping PrNote -> Note; remove fn apply_d1 wrapper; answer_confirm button 1 to Repo -> JobKind::Switch; new JobKind::Revert; reject_key/reject_confirmed and destination_key accept InPr (job revert); hint(): InPr+Text+can_act -> orch_monitor.hint_in_pr / hint_detail_in_pr; module doc.
9. ui/orch_monitor.rs: proposal_state/proposal_style arms for InPr (label orch_monitor.p_in_pr = "in PR", style theme.ok); list row adds ` · <short commit>` for InPr (file.pr.holding); detail: line `PR: <url or branch (local)> · commit <short>` and gate log from file.pr.gate_logs when no MR; header line with the open run's PR url/branch; busy line for JobKind::Revert (orch_monitor.busy_revert).
10. i18n en.toml + vi.toml: new `[mon_pr]` section: gone, not_committed, stale, gate_failed, store_failed, committed, kept_local, branch_only, pushed, opened, pr_failed, no_access, no_access_branch, not_in_pr, revert_closed, revert_later, revert_failed, reverted (placeholders exactly as used in mon_pr.rs); orch_monitor: p_in_pr, pr_off, hint_in_pr, hint_detail_in_pr, busy_revert, d_pr, pr_header.
11. Tests to update in ai/monitor_approve_tests.rs (Hooks literal at ~193 needs pr/run: PrConfig{github: None,...} from w.work, run "leader:test"): lines 355 (Approve -> state InPr, origin main unchanged, `git show team-rules/1:<SKILL>` has new text, mrs empty), 427 (stale then re-approve -> InPr on branch), 871 (state InPr, mrs len 1 unchanged earlier record), 994 (wait for a `.vr-ide-gate-*` folder under state/team instead of MrPhase::Gates; GateFailed; no team-rules branch on origin). 639/901/465/517 keep.
12. docs/team.md: "Approving" + "Where it goes" (Plugin repository bullet rewritten: per-run PR branch, auto-commit while on, a optional via dialog, r revert commit, d revert+override, access rules, branch-only for non-GitHub, merged/closed -> new PR, never force, never plugin_branch), states table add `in PR`, keys line (r/d on in PR), push-failed row note. docs/commands.md: no command changes (check only).
13. rustfmt --edition 2024 on changed files; one `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/MPR/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (background); delete target dir; Rule compliance table; capabilities.md line for mon_pr (gh runner, push_rules_branch).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| git push without force | vr-git-write work.rs | extended: push_rules_branch beside plugin_push (same creds, refuse_foreign) |
| plugin check gate | mon_apply::run_gate/PluginCheck | reused (signature made work/gate/scratch) |
| validation, safety, secrets | mon_validate validate_proposal/check_approval/TreeBase | reused |
| program lookup, pipe drain | mon_apply find_python/drain/collect | generalized to find_program, reused for gh |
| shell quoting for notice commands | ai/usage.rs shell_quote | reused |
| secret redaction of errors | mon_digest::redact | reused |
| gh wrapper | grep '"gh"' crates/ | none existed; new gh() in mon_pr.rs |

## Rule compliance
not filled yet (hand-off before the table; the finishing developer runs rule-checks.sh notes-table).

## Continuation (second developer)
- read: notes, spec Addendum 3, worktree diff, mon_pr.rs draft, mon_apply.rs + tests, monitor_tab.rs, runtime/monitor.rs, vr-git-write work.rs + tests
- ruling applied: apply_d1 removed with its tests and now-unused helpers (validate_d1, fetch_base, Landing/Outcome/Applied, build/end/push_failed, record_applied/upsert, NoticeKinds no longer produced) and vr-git-write `WorkClone::plugin_push` (the only push to plugin_branch); its tests moved to `push_rules_branch`. reconcile of old MR records stays (it never pushes).
- step: vr-git-write plugin_push removed (tests moved to push_rules_branch); mon_apply.rs pruned to work clone/check/reconcile; mon_apply_tests + m7a pruned; i18n mon_apply keys of removed notices dropped
- step: mon_pr.rs review fixes applied: gh() `envs` maps `&(k,v)` to `(k,v)`; no_access binds the cleaned error before the args array.
- HAND-OFF at ~270k context (coordinator watchdog). unverified: tree not compiled since step 1 (USER-20 check still unused).

### Done in this continuation (files)
- crates/vr-git-write/src/work.rs: `plugin_push` REMOVED; `push_rules_branch` also refuses a name equal to `<branch>`; module doc. lib.rs + cmd.rs doc lines name `push_rules_branch`.
- crates/vr-git-write/tests/work.rs: every `plugin_push` use moved to `push_rules_branch("team-rules/1")`; `ready_commit`/`commit` helpers set `team-rules/1` instead of fast-forwarding; new `Fx::origin_refs()`; first push test proves: branch pushed, main untouched, moved branch not forced, `main`/`team-rules/x`/`refs/heads/main`/`team-rules/1:main` refused.
- crates/vr-ide/src/orch/mon_apply.rs: pruned to WorkConfig/work_dir/open_work/check_ready/TreeReader impl/PluginCheck/find_program/drain/collect/not_text/run_gate/drop_left/abandoned/set_state/reconcile + Notice with kinds WorkUnusable, WorkDirty, WorkBranch, ReconcileMerged, ReconcileAborted, Unsettled. REMOVED: apply_d1, validate_d1, fetch_base, Landing, Outcome, Applied, build, end, push_failed, record_applied, upsert. New module doc.
- mon_apply_tests.rs / mon_apply_m7a_tests.rs: apply/validate tests removed; reconcile, open_work, check, notice tests kept (reconcile MR-1 push now `fx.git(w.dir(), push main:main)`); fixture lost ctx/approved/elsewhere/show/origin_hook/gone/ids/rules/Hooked; imports Destination, MrRecord, Proposal explicitly.
- i18n en.toml + vi.toml `[mon_apply]`: removed work_ahead, fetch_failed, branch_exists, not_applied, stale, gate_failed, push_failed, push_failed_kept, merged, merged_unchecked (every_english_entry_is_used).

### Remaining (in order; pointers are for the current worktree)
R1. mon_pr.rs small fixes still open: (a) `next_number` holds the store lock while running git (`lock(job.store).data()` at the Base::New arm): compute the floor under the lock, loop on `branch_oid` after; also skip n where `team-rules/<n>` == `cfg.work.branch`. (b) in the InPr store write also set `r.proposal = v.proposal.clone()` when the record's body still equals `stored`. (c) publish(): after a push when `run.pr_refused` (no url) push a note (new key `mon_pr.pushed_branch` {branch}) instead of returning silently.
R2. orch/mod.rs: `pub mod mon_pr;` after `pub mod mon_override;`. place_audit_tests.rs LOCAL_STATE: add `"orch/mon_pr.rs"` with a comment (gh via Command::new, runs only from the monitor thread / Monitor view job of a local orchestrator, AC-M14).
R3. orch/mon_pr_tests.rs (not written): fixture as described in step 6 of the first developer's list above (copy Fx pattern from mon_apply_tests.rs: temp HOME .gitconfig identity, seed repo, bare origin.git branch main, WorkConfig dir state/team/work with git_env, PluginCheck env); fake gh = `#!/bin/sh` script in the temp dir appending "$@" to argv.log, `cat > body.txt` when `--body-file -`, printing `https://github.com/acme/ai-dev-team/pull/7` on `pr create`, printing the contents of state.txt on `pr view`; PrConfig{work, github: Some(GhRepo{acme, ai-dev-team}), gh: Some(script), env: Some(env), timeout}. Tests listed in step 6 (AC-M1..M5, non-GitHub branch-only, gate failure, github_repo parse, claim_auto once, revert, MERGED -> team-rules/2) plus a port of the removed "symlink/submodule on origin refuses the base" and "base is origin fetched now" cases through `validate_for_pr`.
R4. runtime: step 7 above (MonitorSetup.pr, run_key, PR lane thread on the monitor loop, monitor_tests.rs literals `pr: None` at ~220/637/871, runtime.rs start_monitor `pr: Some(PrConfig::new(WorkConfig::new(&state, team)))`, Orchestrator::monitor_run_key()).
R5. ai/monitor_tab.rs: step 8 above. Concretely: remove `Landing` from the mon_apply import; check() Repo arm -> `mon_pr::validate_for_pr(&act.pr, &act.store, &act.run, &stored, &ctx)` (Err(String) -> return Err, Ok(Err(r)) -> invalid); approve_confirmed: drop `next_mr`/`mr`/`unsettled`+`orch_monitor.landing_unsettled` (remove that key from en/vi if no other user), refuse Repo text when `!f.state.on` with new key `orch_monitor.pr_off`; apply() signature drops `mr`; (Text, Repo) arm -> `mon_pr::commit(&PrJob{cfg:&act.pr, store:&act.store, run:&act.run, gate:&PluginCheck{cancel:Some(cancel),..}, scratch:&act.state.join(mon_override::TEAM_DIR), lang, cancel:&flag}, id, How::Approved(&approval, ctx))` mapped to Note; delete fn apply_d1 (lines ~1572-1632); Act/Hooks get `pr: PrConfig`, `run: String`; InPr handling for r (reject prompt -> job JobKind::Revert running mon_pr::revert(Then::Reject)) and d (revert Then::Unpublish then check as Switch); hint keys; module doc lines 15-30.
R6. ai/monitor_approve_tests.rs: step 11 above (Hooks literal gets pr/run; tests at ~355, 427, 871, 994).
R7. ui/orch_monitor.rs: step 9 above. R8. i18n `[mon_pr]` + orch_monitor keys: step 10 above (+ `pushed_branch`). R9. docs/team.md: step 12 above.
R10. rustfmt --edition 2024 on: crates/vr-git-write/src/{work.rs,lib.rs,cmd.rs}, crates/vr-git-write/tests/work.rs, crates/vr-ide/src/orch/{mon_apply.rs,mon_apply_tests.rs,mon_apply_m7a_tests.rs,mon_model.rs,mon_store.rs,mon_pr.rs,mon_pr_tests.rs} and every file of R2-R7; then the one queued check (USER-20), delete $TEAM_WS/qa-artifacts/MPR/target; Rule compliance table; capabilities.md line (mon_pr: gh runner, PR branch per run; vr-git-write push_rules_branch).
Scratch copies of the originals (BASE-51 not needed: these are task edits, not experiments): /tmp/claude-1000/-home-vu-dev-DEV-vr-ide/02c161c3-f86c-43d8-a252-4d203080ee69/scratchpad/{work.rs.orig,tests_work.rs.orig,mon_apply.rs.wip,mon_apply_tests.rs.orig,m7a.orig}.
Nothing left running (no background task, server or build started in this continuation).

## MPR-a (R1–R3)
- start: read notes; worktree status checked
- R1 done: mon_pr.rs next_number split (number_floor under the lock, next_number(floor, work, plugin_branch) -> Option after; skips plugin_branch name; None -> refused); InPr write stores v.proposal when the record body == stored; publish() pushes `mon_pr.pushed_branch` {branch} when pr_refused.
- R2 done: orch/mod.rs `pub mod mon_pr;`; place_audit_tests.rs LOCAL_STATE "orch/mon_pr.rs" with comment. Also fixed mon_apply_tests.rs: `impl Fx` lost its closing brace in the earlier pruning (parse error) — brace restored after `fn check`.
- R3 done: crates/vr-ide/src/orch/mon_pr_tests.rs written (fixture: temp HOME with git identity, seed repo, bare origin.git on main, MonitorStore under a 0700 state dir with an OrchestratorLock on a temp repo, monitor on; WorkConfig state/team/work; PluginCheck with env; fake gh = sh script logging "$*" to argv.log, body to body.txt, `pr view` prints state.txt / OPEN / fails on FAIL, `pr create` fails with a token in stderr while `create_fail` exists, else prints pull/7, pull/8, ...).
- rustfmt --edition 2024 on orch/mon_pr.rs, orch/mon_pr_tests.rs, orch/mod.rs, place_audit_tests.rs, orch/mon_apply_tests.rs (all parsed). No cargo run (USER-20: the one check is MPR-c's).

### Files touched in MPR-a
- crates/vr-ide/src/orch/mon_pr.rs (R1 a/b/c; rustfmt)
- crates/vr-ide/src/orch/mon_pr_tests.rs (NEW, R3)
- crates/vr-ide/src/orch/mod.rs (`pub mod mon_pr;`)
- crates/vr-ide/src/place_audit_tests.rs (LOCAL_STATE "orch/mon_pr.rs")
- crates/vr-ide/src/orch/mon_apply_tests.rs (closing brace of `impl Fx` restored; rustfmt also reformatted its path child mon_apply_m7a_tests.rs if needed)

### Contract for MPR-c (i18n, R8) — tests rely on these English texts
- `mon_pr.no_access` must contain `{push}` and `{pr}` (test asserts `git -C '<work>' push`, `'team-rules/1:team-rules/1'` and `gh pr create --repo 'acme/ai-dev-team' --base 'main' --head 'team-rules/1' --fill`).
- `mon_pr.pr_failed` must contain `{command}`; `mon_pr.revert_later` must contain `{later}`.
- New key `mon_pr.pushed_branch` {branch} (R1c) besides the list in step 10.
- Every `mon_pr.*` key has an English and a Vietnamese text (every_english_entry_is_used / placeholder parity tests).

### Tests for the gate (mon_pr_tests.rs)
| Test | Proves |
|---|---|
| the_first_commit_pushes_the_run_branch_and_opens_one_pull_request | AC-M1: team-rules/1 on origin from origin/main fetched now, main unmoved, one `pr create --repo acme/ai-dev-team --base main --head team-rules/1 --title <fixed> --body-file -`, url stored, state in-pr, record holds the re-validated body (R1b) |
| later_commits_of_the_run_go_to_the_same_branch_without_a_new_pull_request | AC-M2: 2nd commit on the same branch, pushed, one pr create + one pr edit |
| the_base_of_an_open_run_is_its_branch_head_not_origin | validate_for_pr/commit build on the run head while origin main moved |
| without_push_access_one_push_is_tried_and_the_commits_stay_local | AC-M3: hook counts 1 push over 2 commits, local branch keeps both, one warn with git push + gh pr create commands, no gh call, token redacted |
| with_the_monitor_off_nothing_is_committed | AC-M3: next_auto None / claim_auto false while off |
| the_automatic_commit_takes_each_proposal_once_and_one_at_a_time | claim_auto never twice, Applying blocks, code proposals never taken, tried order |
| a_failed_pull_request_is_not_retried_and_later_pushes_say_so | R1c: pr_failed notice with command, no 2nd pr create, next push gives a non-warn pushed_branch note; token redacted |
| a_plugin_repository_off_github_gets_the_branch_only | D-WS2-9: branch pushed, gh never run |
| a_failing_check_commits_nothing_and_pushes_nothing | gate-failed, gate log kept, no branch local/origin, not re-taken |
| a_target_changed_on_origin_makes_the_proposal_stale | stale, nothing committed |
| an_approved_proposal_is_committed_only_as_the_dialog_showed_it | How::Approved: other approval refused (waiting), matching approval commits |
| r_on_a_committed_proposal_pushes_a_revert_commit_to_its_branch | AC-M4: revert commit pushed, file restored, rejected + reason, body names the revert |
| d_on_a_committed_proposal_reverts_it_and_lets_it_wait_for_the_override | Then::Unpublish: waiting, not auto-taken again |
| a_revert_under_a_later_commit_of_the_same_file_is_refused | revert_later, nothing moves |
| a_merged_or_closed_pull_request_starts_a_new_branch_and_pull_request | AC-M4: gh failure keeps the branch; MERGED closes run 1, team-rules/2 + 2nd PR; revert on a closed run refused |
| a_branch_moved_on_origin_is_never_overwritten | AC-M5: no force (origin branch keeps the foreign commit), main never moves |
| model_text_is_quoted_as_data_and_a_safety_edit_is_named | AC-M5: model text only in 4-space lines, fixed title, Safety in body and commit message, no token/HOME in body |
| a_new_run_number_skips_used_branches_and_the_plugin_branch | R1a: number_floor/next_number skip a left branch and the plugin branch name |
| validation_reads_origin_fetched_right_then | port of the D1 base test through validate_for_pr |
| a_symlink_or_a_submodule_on_origin_refuses_the_base | port of the D1 base test through validate_for_pr |
| only_an_exact_github_https_address_gets_a_pull_request / the_pull_request_address_is_taken_only_for_its_own_repository / the_run_is_the_leader_session_else_the_runtime | pure helpers |

Risk noted for the gate: the fake gh is written then executed (ETXTBSY is possible if another test thread forks while it is being written; rerun that test once if seen).
Nothing left running (no background task, server or build started in MPR-a).
DONE MPR-a

## MPR-b (R4–R6)
- start: read notes (all); worktree status checked
- read: spec Addendum 3, mon_pr.rs API (commit/revert/next_auto/claim_auto/validate_for_pr/run_key), runtime/monitor.rs, runtime.rs start_monitor, monitor_tests.rs fixtures, monitor_tab.rs, monitor_approve_tests.rs
- R4 done: runtime/monitor.rs PR lane (MonitorSetup.pr, Shared.epoch, MonitorLoop::run_key, Ctx::pr_lane/stop_lane/release, LaneInput, release_applying at start); runtime.rs start_monitor pr + Orchestrator::monitor_run_key; monitor_tests.rs `pr: None` x3 + 2 lane tests
- R5 done: monitor_tab.rs (Act/Hooks pr+run, check -> mon_pr::validate_for_pr, approve_confirmed: pr_off refusal, MR numbering + landing_unsettled dropped, apply -> mon_pr::commit(How::Approved), apply_d1 wrapper removed, JobKind::Revert + revert()/start_revert(), r/d on InPr, approve_key early pr_off, hint_in_pr arm, module doc)
- R6 done: ai/monitor_approve_tests.rs updated (Hooks pr/run; approve -> InPr on team-rules/1, main unmoved, no MR; stale -> re-approve InPr; gate-folder test -> run n=2; unsettled legacy MR no longer blocks (test rewritten); quit test waits for a `.vr-ide-gate-*` checkout, GateFailed, no branch) + 3 new tests (pr_off, r revert, d revert+override)
- rustfmt --edition 2024 on orch/runtime/monitor.rs, orch/runtime/monitor_tests.rs, orch/runtime.rs, ai/monitor_tab.rs, ai/monitor_approve_tests.rs: rc=0. No cargo run (USER-20: the one check is MPR-c's).

### Files touched in MPR-b
- crates/vr-ide/src/orch/runtime/monitor.rs (PR lane)
- crates/vr-ide/src/orch/runtime.rs (start_monitor `pr`, `Orchestrator::monitor_run_key`)
- crates/vr-ide/src/orch/runtime/monitor_tests.rs (`pr: None` x3, 2 lane tests)
- crates/vr-ide/src/ai/monitor_tab.rs (R5)
- crates/vr-ide/src/ai/monitor_approve_tests.rs (R6)

### Decisions (code-decided, USER-13; user away: recommended reading taken)
- The lane runs after every tick, also while no leader is pinned; one commit at a time on its own thread `vr-monitor-pr`; notices come back as runtime notices (English, like the other notices of runtime/monitor.rs). A claim the store refuses is not asked again in this runtime (`PrLane.refused`), so no notice every tick.
- New state the lane adds: a commit cut short by quit/crash leaves `applying`. At start (after the reconcile, before the store is published) `release_applying` gives every repo-text `applying` back `waiting` (unless an unsettled legacy MR names it); it stays in `pr.tried`, so the lane does not retake it (no loop); `a` can. A lane thread that panics is released the same way mid-run. Quit: cancel flag kills the check, waited for up to STOP_WAIT.
- Approve while monitor off: refused twice — at `a` (view's last read, before any fetch) and authoritatively in approve_confirmed (store state). Key `orch_monitor.pr_off`.
- `orch_monitor.landing_unsettled` is no longer produced: a legacy MR left in progress never blocks a PR commit (PR commits never move the checked-out branch; run numbers skip every MR n). Test rewritten accordingly.
- `r` on `in PR`: same reject prompt; reject_confirmed starts JobKind::Revert with `Then::Reject(reason)` (empty -> None). `d` on `in PR`: JobKind::Revert with `Then::Unpublish`, then in the same job `check(Override)`; the job's notes = revert notes + the existing `orch_monitor.switched` text (or the check's error). Any running job refuses a revert (`orch_monitor.busy`).
- The confirm dialog's second button keeps opening the dialog again (no change to answer_confirm): not in R5's list.
- Production Act: `pr = PrConfig::new(WorkConfig::new(state, team))` (same as the runtime's lane), `run = o.monitor_run_key()`; no run key -> `act_starting`.

### For MPR-c (compile blockers you will hit, outside my files)
- ui/orch_monitor.rs:617 `match` on JobKind needs `JobKind::Revert => busy_revert` (R7); its ProposalState matches need InPr (already listed in R7).

## i18n keys for MPR-c
- `orch_monitor.pr_off` {id} — e.g. "Monitor: {id} is committed to the plugin repository only while monitoring is on; turn it on or switch it to the user-level override (d)"
- `orch_monitor.hint_in_pr` (no placeholders) — footer keys for a proposal `in PR`: r revert+reject, d revert+override, Enter detail, Esc back (follow the style of `hint_proposal`)
- `orch_monitor.hint_detail_in_pr` (no placeholders) — same in the detail pane (style of `hint_detail_proposal`)
- `orch_monitor.busy_revert` {id} — busy line of JobKind::Revert (R7)
- REMOVE `orch_monitor.landing_unsettled` from en.toml/vi.toml (no user left; every_english_entry_is_used)
- Already existing, reused: `orch_monitor.switched` {id,dest,hash}, `orch_monitor.busy` {id}

### Tests for the gate (MPR-b)
| Test | Proves |
|---|---|
| runtime/monitor_tests: while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch | D-WS2-8/AC-M1 through the runtime: no `a`, lane commits P-1 -> in-pr, origin team-rules/1 has the edit, main unmoved, run key = `runtime:<epoch>` = Orchestrator::monitor_run_key, tried once |
| runtime/monitor_tests: with_the_monitor_off_nothing_is_committed_and_an_interrupted_commit_waits_again | AC-M3 (off: no claim, no run, no branch over 10 ticks) + start release of a left `applying` with a notice |
| monitor_approve: monitor_approve_commits_a_text_proposal_to_the_run_branch_end_to_end | Approve -> in-pr on team-rules/1, main unmoved, no MR record, run key RUN, hint_in_pr, `a` refused on in-pr |
| monitor_approve: ..._a_target_moved_after_the_dialog_goes_stale_and_approves_again | stale on the PR base; re-approve commits on the moved main |
| monitor_approve: monitor_approve_a_commit_leaves_another_checkouts_gate_folder_alone | foreign gate folder kept; run number past the MR number (team-rules/2) |
| monitor_approve: monitor_approve_an_unsettled_legacy_landing_does_not_hold_the_commit_back | legacy MR in progress kept as is; commit lands on team-rules/2 |
| monitor_approve: monitor_approve_is_refused_while_the_monitor_is_off | AC-M3: `a` refused before any check; Approve refused when turned off after the dialog; nothing committed |
| monitor_approve: monitor_approve_r_on_a_proposal_in_pr_pushes_its_revert_and_rejects_it | AC-M4: JobKind::Revert, branch file restored, rejected + reason, revert_of/reverted_by, no 2nd branch, hint keys |
| monitor_approve: monitor_approve_d_on_a_proposal_in_pr_reverts_it_and_switches_it_to_the_override | `d`: revert, then Override/waiting re-hashed on the pin, tried (next_auto None), override lands |
| monitor_approve: monitor_approve_quit_stops_the_check_and_joins_the_landing | quit kills the PR commit's check: gate-failed, no branch, no run, checkout removed |

Rule compliance: the table is MPR-c's (R10) per the brief; MPR-b evidence above (USER-20: no cargo; USER-13 decisions listed; USER-5: no key added — r/d reuse existing keys; USER-4: no system change).
Nothing left running (no background task, server or build started in MPR-b).
DONE MPR-b

## MPR-c (R7–R10)
- start: read notes (all); worktree status checked
- R7 done: ui/orch_monitor.rs InPr label/style, list row commit, header run line (pr_header), detail d_pr + d_gate_pr (pr.gate_logs), JobKind::Revert busy line; mon_pr::short made pub(crate); new UI test orch_monitor_a_proposal_in_pr_shows_its_pull_request_and_commit
- R8 done: en/vi [mon_pr] (19 keys) + orch_monitor p_in_pr, d_pr, d_gate_pr, pr_local, pr_header, hint_in_pr, hint_detail_in_pr, busy_revert, pr_off; landing_unsettled removed; pick_proposal/busy texts name in PR/revert. Script check (qa-artifacts/MPR/i18n_check.py): no used-without-en, no unused, no vi gaps, placeholders equal, NFC
- R9 done: docs/team.md (monitor intro, plugin_work line, header PR line, states table with `in PR` + legacy push-failed/merged, keys on in PR, detail pane, Approving + Plugin repository bullet rewritten per D-WS2-8/9 incl. access paragraph, legacy landing paragraph, How rule changes flow); README.md monitor paragraph (it said `a` pushes to the plugin repository)
- R10: rustfmt --edition 2024 on ui/orch_monitor.rs, ui/tests/orch_monitor_tests.rs, orch/mon_pr.rs, vr-git-write src/{work,lib,cmd}.rs + tests/work.rs, orch/{mon_apply,mon_model,mon_store}.rs: rc=0; capabilities.md line added; check 1 started (background)
- check 1: exit 101, 1 error: E0433 ai/monitor_approve_tests.rs:145 `mon_apply::CHECK_SCRIPT` (monitor_tab no longer imports mon_apply) -> crate::orch::mon_apply::CHECK_SCRIPT; check 2 started
- check 2: exit 0, 0 errors, 0 warnings (`Finished dev profile ... in 20.98s`); target dir removed

### Files touched in MPR-c
- crates/vr-ide/src/ui/orch_monitor.rs (R7: `InPr` label `in PR` + style ok, list row ` · <commit>`, header line `pr_header` for this runtime's open run (else the newest open run), detail `d_pr` + `d_gate_pr` from `pr.gate_logs`, `JobKind::Revert => busy_revert`, helpers `pr_where`, `header_run`; module doc)
- crates/vr-ide/src/ui/tests/orch_monitor_tests.rs (new test, below)
- crates/vr-ide/src/orch/mon_pr.rs (`short` made `pub(crate)` with a doc line, reused by the view)
- crates/vr-ide/src/ai/monitor_approve_tests.rs (compile fix: `crate::orch::mon_apply::CHECK_SCRIPT`)
- crates/vr-ide/src/i18n/en.toml, vi.toml (R8)
- docs/team.md (R9), README.md (monitor paragraph said `a` pushes to the plugin repository)
- /home/vu-dev/DEV/vr-ide/.ai-dev-team/capabilities.md (one MPR line)

### Decisions (code-decided; user away: recommended reading taken)
- Header names this runtime's open run (`Orchestrator::monitor_run_key` + `PrBook::open_run`), else the newest open run of the store (a viewer window has no run key). A closed run is never named.
- `pr_where`: the PR address when one was opened; else the branch name when pushed (off-GitHub, or PR refused); else `<branch> (local only)` (push refused or not tried).
- Detail: the legacy MR gate block stays first; otherwise `pr.gate_logs` (PR commit the check refused); `No landing yet` only when the proposal is neither held by a run nor has a gate log. Its English text kept (snapshot of the safety detail shows it; no snapshot regeneration in batch mode).
- `orch_monitor.pick_proposal` / `busy` texts now name `in PR` / reverting (en + vi; placeholders unchanged).

### i18n (R8)
- `[mon_pr]` (en + vi, 19 keys): gone, not_committed, stale, gate_failed, store_failed, committed, kept_local, branch_only, pushed, pushed_branch, opened, pr_failed {command}, no_access {push} {pr}, no_access_branch, not_in_pr, revert_closed, revert_later {later}, revert_failed, reverted — placeholders exactly as mon_pr.rs passes them.
- `[orch_monitor]` added: p_in_pr, d_pr, d_gate_pr, pr_local, pr_header, hint_in_pr, hint_detail_in_pr, busy_revert, pr_off. Removed: landing_unsettled (searched: `grep -rn landing_unsettled crates` → only en/vi before removal).
- `python3 -I $TEAM_WS/qa-artifacts/MPR/i18n_check.py <src>` (TOML parse, NFC, vi placeholders = en, every orch_monitor/mon_pr/mon_apply literal key has an en entry, every en key of those sections is named by code, vi complete) → prints only `orch_monitor/mon_pr/mon_apply vi missing: []` and `done`.

### Compile check (USER-20)
- check 1: `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/MPR/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` → exit 101, one error:
  `error[E0433]: cannot find module or crate mon_apply in this scope --> crates/vr-ide/src/ai/monitor_approve_tests.rs:145:20` (MPR-b dropped the `mon_apply` import of monitor_tab, which the test reached through `super::*`) → path made absolute.
- check 2 (same command): `Finished dev profile [unoptimized] target(s) in 20.98s`, exit=0, `grep -c ^error` 0, `grep -c ^warning` 0. Logs: qa-artifacts/MPR/check{1,2}.log. Target dir deleted (`rm -rf $TEAM_WS/qa-artifacts/MPR/target`). The wrapper waited for a slot held by another worktree's clippy; it reported no leftover process.

### Tests for the gate (MPR-c)
| Test | Proves |
|---|---|
| ui/tests/orch_monitor_tests: orch_monitor_a_proposal_in_pr_shows_its_pull_request_and_commit | AC-M1 view: `in PR` + short commit in the row, header `Pull request: <url> · commits: 1`, detail `Pull request: <url> · commit <short>`, `(local only)` after a refused push, branch name when pushed without a PR, closed run not named, PR gate log tail shown |
| i18n_tests: every_english_entry_is_used, every_key_a_call_site_names_has_an_english_entry, translations_hold_only_english_keys_and_the_same_placeholders, catalog_text_has_no_combining_marks | R8 catalog (pre-checked by the script above) |
| ui/tests/orch_monitor_tests snapshots (unchanged) | sample() holds no PR run: no header row added, no snapshot change expected |
Related set at the gate (files that import or name the changed files): orch/mon_pr_tests.rs, orch/mon_apply_tests.rs (+ mon_apply_m7a_tests.rs), orch/mon_model.rs + mon_store.rs unit tests, orch/runtime/monitor_tests.rs, ai/monitor_approve_tests.rs, ai/monitor_tab_tests.rs, ui/tests/orch_monitor_tests.rs, i18n_tests.rs, place_audit_tests.rs, crates/vr-git-write/tests/work.rs. (`rule-checks.sh related-tests MPR` in the worktree printed "no task base for MPR — using uncommitted changes against HEAD" and a list of every test of the workspace, not usable as a related set.)
runtime: pending gate.

### Self-review (COST-31, whole MPR diff read for the parts MPR-c touches; MPR-a/b self-reviewed theirs)
- Correctness: ok — every `ProposalState`/`JobKind` match covers `InPr`/`Revert` (check 2 clean, no non-exhaustive error); header picks the runtime's run, falls back to newest open.
- Edge cases: ok — run without url/pushed/refused/untried each map to one text; a reverted commit is not "held" (`commit_of` skips reverted) so the detail falls back to the gate/no-landing lines; tiny screens use the existing `y <= last` guards.
- Contract conformance: ok — key names/placeholders exactly as mon_pr.rs, monitor_tab.rs and the MPR-a contract (`no_access` {push}{pr}, `pr_failed` {command}, `revert_later` {later}, `pushed_branch` {branch}).
- Error handling: ok — view only reads the store; no new failure path.
- Tests: ok — one new render test covering the four `pr_where` cases, closed run, gate log; no snapshot change.
- Maintainability: ok — `short` reused instead of a second commit-id cut; gate tail drawn by one closure for MR and PR logs.
- Performance: ok — header does one `run_key` (short mutex on the monitor view) and a reverse scan of `pr.runs` per frame; list rows call `holding` only for `in PR` rows.
- Security: fixed/ok — the PR address (gh output, already checked by `pr_url`) goes through `sanitize` before it is drawn; branch names are code-built; model text never reaches the new lines.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git -C <wt> status --short` lists only MPR files (list in the hand-off); README.md changed only in its monitor paragraph, which described the removed push to the plugin branch |
| BASE-2 | pass | D-WS2-8/9 followed: one `team-rules/<n>` branch per run (mon_pr.rs `commit`/`next_number`), never force / never plugin_branch (`push_rules_branch`), PR title/body fixed template (`pr_title`/`pr_body`); i18n placeholders match call sites (i18n_check.py) |
| BASE-3 | pass | batch build mode (COST-38, USER-20): tests written with the code (mon_pr_tests 22 tests, monitor_tests 2, monitor_approve 3 new + 6 rewritten, orch_monitor_tests 1, vr-git-write tests/work.rs push tests); red/green proofs wait for the batch gate, listed under every "Tests for the gate" table |
| BASE-4 | pass | check 2 output quoted above (exit 0, 0 errors, 0 warnings); tests and lint run at the gate (USER-20) |
| BASE-5 | pass | the only heavy commands (2× cargo check) ran through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | comments English, "why" only (e.g. orch_monitor.rs `// AC-M1: a proposal in PR names its commit`); no bug history |
| BASE-7 | pass | no commit made; leader commits (project CLAUDE.md: no AI attribution) |
| BASE-9 | pass | gh runs with absolute path, cwd `/`, env without GIT_*, prompts off, killed at timeout (mon_pr.rs `gh`); errors via `mon_digest::redact` (`clean`); model text only as indented quote in the PR body; PR address accepted only for its own repo (`pr_url`) and sanitized before drawing (orch_monitor.rs `pr_where`); tests assert the token never reaches notes/body (mon_pr_tests) |
| BASE-10 | pass | no test run per task (batch); the related set for the gate is listed above |
| BASE-11 | pass | no stash/checkout/restore/reset in the shared tree; work clone branch never moved by PR commits (plumbing on `team-rules/<n>`) |
| BASE-12 | pass | nothing written outside the repo except team files; tests use temp bare origins and a fake gh |
| BASE-13 | pass | only deleted my own `$TEAM_WS/qa-artifacts/MPR/target` |
| BASE-14 | pass | both checks ran as background tasks; turn ended until their notifications |
| BASE-15 | pass | stopped nothing; no process of mine was left (both background tasks completed) |
| BASE-16 | pass | `## Reuse` table above (+ MPR-c: `mon_pr::short` reused by the view; gate-tail lines shared by MR and PR logs); capabilities.md MPR line added |
| BASE-17 | pass | nothing installed; no write to `$TEAM_TOOLS` |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes file gained a line per step (MPR-c: start, R7, R8, R9, R10, check 1, check 2) |
| BASE-20 | pass | removals searched first: `landing_unsettled` (`grep -rn landing_unsettled crates` → en/vi only), `plugin_push`/`apply_d1` and the mon_apply keys (Continuation notes: each searched, tests moved); the i18n script confirms no key is named without an entry |
| BASE-21 | pass | notes/logs hold no secret; test tokens are fixed fake strings asserted absent from output |
| BASE-22 | pass | `[mon_pr]` beside `[mon_apply]` with the same `# <task> (...): ... (own section ...)` header; keys follow neighbours (`p_in_pr` ~ `p_*`, `busy_revert` ~ `busy_*`, `hint_in_pr`/`hint_detail_in_pr` ~ `hint_proposal`/`hint_detail_proposal`, `d_pr`/`d_gate_pr` ~ `d_gate`); branch `team-rules/<n>` as the legacy MR branches |
| BASE-23 | pass | entry paths and their tests: automatic lane (monitor_tests `while_on_the_pr_lane_commits...`, mon_pr_tests `the_first_commit...`), `a` + dialog (monitor_approve `..._commits_a_text_proposal_to_the_run_branch_end_to_end`), `r` (`..._r_on_a_proposal_in_pr_pushes_its_revert...`), `d` (`..._d_on_a_proposal_in_pr_reverts_it_and_switches...`), restart with `applying` left (monitor_tests `..._an_interrupted_commit_waits_again`) |
| BASE-24 | pass | no git index/history command run by me |
| BASE-25 | n-a | batch build mode (USER-20): no test or guard run per task; the profile's guard runs at the batch gate |
| BASE-32 | pass | D-WS2-8 (auto commit while on, one branch per run, first push opens PR, later commits same branch, `r` revert commit, `d` revert + override, safety named) and D-WS2-9 (access by code, one notice with commands, no retry loop, branch-only off GitHub, merged/closed → new branch + PR) — mapped in docs/team.md "Where it goes" and the AC rows below |
| BASE-35 | pass | USER-4/5/13/20 rows below |
| BASE-38 | pass | `rustfmt --edition 2024` only on the MPR files named in R10 (rc=0) |
| BASE-45 | pass | AC-M1..M5 are in 01_spec-ws2.md Addendum 3 with the same text |
| BASE-54 | pass | build output only in `$TEAM_WS/qa-artifacts/MPR/target`, removed before hand-back; scripts/logs in `$TEAM_WS/qa-artifacts/MPR/` |
| COST-1 | pass | cargo check through `run-heavy.sh` (logs check1/check2) |
| COST-2 | pass | developer work only; no qc/review checks run |
| COST-3 | pass | no sleep/poll loops; background tasks + notifications |
| COST-4 | pass | no suite run |
| COST-8 | pass | edit methods: Edit tool, `perl -pi`/`-0pi` substitutions, `cat >>` for appended test/notes text; no `python3 -` heredoc edits (the one python script only reads, in qa-artifacts/MPR) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set listed under "Tests for the gate (MPR-c)" (`grep -rlE "en\.toml\|vi\.toml\|orch_monitor\|mon_pr\|push_rules_branch\|team\.md"` over test files + the importers) |
| COST-13 | pass | throwaway script `$TEAM_WS/qa-artifacts/MPR/i18n_check.py` |
| COST-16 | pass | check output to qa-artifacts/MPR/check{1,2}.log, read with `tail`/`grep -c`/`grep -A6` only |
| COST-26 | pass | no test runs; related set only at the gate |
| COST-31 | pass | `### Self-review` above |
| COST-37 | pass | the brief's `CARGO_TARGET_DIR`/`CARGO_PROFILE_DEV_DEBUG=0` export with `run-heavy.sh` |
| COST-38 | pass | batch mode: only `cargo check`; tests listed under the "Tests for the gate" tables |
| COST-39 | pass | run-heavy reported no leftover process (check2.log shows only the slot wait line) |
| AC-M1 | pass | runtime: pending gate — mon_pr_tests `the_first_commit_pushes_the_run_branch_and_opens_one_pull_request`; monitor_tests `while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch`; view: orch_monitor_tests `orch_monitor_a_proposal_in_pr_shows_its_pull_request_and_commit` (PR URL, `in PR`, commit) |
| AC-M2 | pass | runtime: pending gate — mon_pr_tests `later_commits_of_the_run_go_to_the_same_branch_without_a_new_pull_request`, `the_base_of_an_open_run_is_its_branch_head_not_origin` |
| AC-M3 | pass | runtime: pending gate — mon_pr_tests `without_push_access_one_push_is_tried_and_the_commits_stay_local`, `with_the_monitor_off_nothing_is_committed`, `a_failed_pull_request_is_not_retried_and_later_pushes_say_so`; monitor_tests `with_the_monitor_off_nothing_is_committed_and_an_interrupted_commit_waits_again`; monitor_approve `monitor_approve_is_refused_while_the_monitor_is_off` |
| AC-M4 | pass | runtime: pending gate — mon_pr_tests `r_on_a_committed_proposal_pushes_a_revert_commit_to_its_branch`, `a_merged_or_closed_pull_request_starts_a_new_branch_and_pull_request`, `a_revert_under_a_later_commit_of_the_same_file_is_refused`; monitor_approve `..._r_on_a_proposal_in_pr_pushes_its_revert_and_rejects_it` |
| AC-M5 | pass | runtime: pending gate — mon_pr_tests `a_branch_moved_on_origin_is_never_overwritten`, `model_text_is_quoted_as_data_and_a_safety_edit_is_named`, token-redaction asserts; vr-git-write tests/work.rs push test (main, `refs/heads/main`, `team-rules/1:main` refused, moved branch not forced); `WorkClone::plugin_push` removed (no code path pushes to plugin_branch) |
| USER-13 "vr-ide code is the primary decision maker — every decision code can make deterministically is made by code" | pass | run key, branch number, base, auto pick (`next_auto`/`claim_auto`), access (push result, `github_repo`), no-retry, PR closed detection (`gh_state`), header run choice — all code; the model only writes the proposal text |
| USER-20 "batch mode: write code and tests WITHOUT running cargo build/test/clippy; the compile check allowed" | pass | only `cargo check --workspace --all-targets` ran (2×, through run-heavy, shared target dir in qa-artifacts/MPR, deleted after); no build/test/clippy |
| USER-5 "vr-ide's own window is the reference for keys; one key per command; never add a fallback key" | pass | no key added: `r`/`d` on `in PR` reuse the view's existing reject/destination keys (monitor_tab.rs reject_key/destination_key) |
| USER-4 "never change other applications or system settings to make a feature work" | pass | gh/git used as they are configured; nothing writes gh or git config (push uses the user's credential helper; `gh` env only drops GIT_* and disables prompts for the child) |

n-a: BASE-8 (no dependency added) · BASE-26 (no rewrite in another stack) · BASE-27, BASE-30 (no shared database or demo data written) · BASE-28 (no third-party code changed) · BASE-29, BASE-41 (no browser session or credentials used) · BASE-31 (no container) · BASE-33 (no deployed system relied on; the user's gh sign-in and git credential helper are runtime inputs the code checks each time, with one notice when absent) · BASE-34 (no step was blocked or denied) · BASE-36 (single-app repo, feature inside the monitor area) · BASE-37 (no runtime defect fixed) · BASE-39 (store schema unchanged: `MonitorFile.pr` is serde-default and skipped when empty) · BASE-40 (the task made no outward write; the product's gh calls run under the user's own gh account) · BASE-42 (no test settings changed) · BASE-43 (no access rule fix) · BASE-44 (no fake data adapter for a client flow) · BASE-46 (runtime evidence pending the batch gate) · BASE-47 (no computed value fixed) · BASE-48 (no machine state reported) · BASE-49 (no program probed with --help) · BASE-50 (developer, not verifier) · BASE-51 (no experiment on a project file; the scratchpad copies are backups, not mutations) · BASE-52 (no decision closes a user request here) · BASE-53 (no stored value with a reset or expiry) · BASE-55 (terminal UI: views are proved by TestBackend render tests; no e2e suite in the profile for the TUI)
n-a: COST-5, COST-7 (no browser or server started) · COST-6 (no UI audit) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI or deploy wait) · COST-15, COST-17 (no snapshot regenerated: the change adds no row to the existing snapshots) · COST-18, COST-24 (no full suite or qc build) · COST-19, COST-20, COST-21 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flaky test seen) · COST-30 (reviewer rule)

Nothing left running (both background checks finished; no server, watcher or browser started).
DONE MPR

## Fix round 1
- progress: read review_MPR.md; reading mon_pr.rs revert/lane paths
- progress: read code (mon_pr.rs revert/commit/publish, work.rs push, runtime/monitor.rs lane, tests); editing vr-git-write
- progress: vr-git-write done (PushRejected, push_rules_branch_via_gh, remote_rules_branches + tests); lane leader gate + test; now mon_pr.rs
- progress: code + tests written, rustfmt on own files; queued cargo check --workspace --all-targets
- progress: check 1 exit 0 (0 errors, 0 warnings); target dir removed

### Findings (review_MPR.md) — reply per finding
| Finding | Reply | Change |
|---|---|---|
| BLOCKER revert vs lane race | fixed | `mon_pr::revert` takes `WORK_LOCK` first and reads run/held/stored/later from the store only while holding it (the lane holds the lock through move → record → push, so they never overlap and `later` is fresh). `repair_branch` gets the run's recorded commits and refuses a branch that sits on one of them (a recorded commit may be pushed; never dropped); used by `current()` and `revert`. Store-level exclusion (suggestion 3) not added: WORK_LOCK is process-wide and covers the whole revert incl. its store reads; the orchestrator lock keeps other vr-ides out — a second mechanism would be redundant state. |
| MAJOR branch number taken on origin | fixed | new read-only `WorkClone::remote_rules_branches` (`git ls-remote --quiet -- <url> refs/heads/team-rules/*`, no credentials, same runner/refuse_foreign as `fetch`); `next_number(.., on_origin)` skips those names; an ls-remote failure refuses the commit (proposal waits) rather than guessing. Non-fast-forward is now `WriteError::PushRejected` (git's `(non-fast-forward)` / `(fetch first)` under `LC_ALL=C`; a hook's `[remote rejected]` stays `Failed`) and gets its own notice `mon_pr.push_rejected` (no "publish it with" commands, no gh retry). |
| minor 1 monitor off mid-commit | fixed | `How::Auto` re-reads `state.on` after the check (before `set_rules_branch`) and again inside the same store write that records the commit (the last step before the push); off → branch undone, proposal back to `waiting` (stays in `tried`, as the reviewer specified; `a` commits it), notice `mon_pr.switched_off`. Approved commits are the user's own request and are not affected. |
| minor 2 gh host/env | fixed | `gh` child drops `GH_HOST`, `GH_REPO`, `GH_ENTERPRISE_TOKEN`, `GITHUB_ENTERPRISE_TOKEN`; `pr create --repo github.com/<o>/<r>` (`GhRepo::repo_arg`); the hand command in notices uses the same form. |
| minor 3 run key before leader | fixed | the PR lane takes nothing until `view.leader` is a non-empty session, and keys the run `leader:<id>` from that same read (the private `MonitorLoop::run_key` of the loop thread removed). The view's approve/revert keep `run_key_of` (user action). |
| minor 4 gh signed in path (leader ruling) | fixed | `publish`: when the helper push fails with `WriteError::Failed` (not a rejection), not cancelled, the repo is GitHub and `gh auth status --hostname github.com` succeeds, it retries once with `WorkClone::push_rules_branch_via_gh(branch, <abs gh>)`: per-call config `credential.helper=` then `credential.helper=!<abs gh> auth git-credential` passed through `GIT_CONFIG_COUNT` (no config file written, user's creds not added). The gh path must be absolute and only `[A-Za-z0-9/._+-]` (git runs `!` helpers via sh) else refused. |

### Files changed (round 1)
crates/vr-git-write/src/lib.rs (PushRejected) · crates/vr-git-write/src/work.rs (push_with/check_rules_push split, push_rules_branch_via_gh, remote_rules_branches, gh_credential_config + unit test, rejection mapping, docs) · crates/vr-git-write/tests/work.rs · crates/vr-ide/src/orch/mon_pr.rs · crates/vr-ide/src/orch/mon_pr_tests.rs · crates/vr-ide/src/orch/runtime/monitor.rs · crates/vr-ide/src/orch/runtime/monitor_tests.rs · crates/vr-ide/src/i18n/en.toml + vi.toml (`mon_pr.push_rejected`, `mon_pr.switched_off`, both files) · docs/team.md ("Where it goes": leader wait, origin numbers, off mid-commit, gh retry, rejection notice, `--repo github.com/...`, revert ordering)

### Tests for the gate (round 1) — each fails on b465994
| Test | Proves |
|---|---|
| mon_pr_tests `a_revert_waits_for_a_lane_commit_that_holds_the_clone_and_builds_on_it` | blocker: lane commit of P-2 holds the clone (gate blocks on a channel), `r` on P-1 meanwhile; after release: 3 commits, R's parent is B (P-2), B's parent A, origin == head, push Pushed, P-2 in PR, files right. On b465994 the revert resets to A and the push is refused. |
| mon_pr_tests `a_revert_never_drops_a_commit_its_run_records` | repair_branch refuses a branch on a recorded commit (stale head A, branch B) → Err "recorded", branch and origin keep B |
| mon_pr_tests `a_new_run_skips_a_branch_number_the_plugin_repository_already_has` | origin has team-rules/1 unknown to the store → run 2, pushed, PR head team-rules/2, team-rules/1 untouched |
| mon_pr_tests `a_new_run_number_skips_used_branches_and_the_plugin_branch` (extended) | `next_number` skips on_origin names |
| mon_pr_tests `a_branch_moved_on_origin_is_never_overwritten` (extended) | non-ff notice is the rejection text, no "Publish it with", no gh auth call |
| mon_pr_tests `switching_the_monitor_off_during_an_automatic_commit_commits_nothing` | off during the check → waiting, still tried, no run, no branch, nothing pushed, no gh |
| mon_pr_tests `gh_is_never_sent_to_another_host_or_repository_by_the_environment` | GH_HOST/GH_REPO/enterprise tokens not passed (fake gh logs env), `--repo github.com/acme/ai-dev-team` |
| mon_pr_tests `the_first_commit_pushes_the_run_branch_and_opens_one_pull_request`, `PR_COMMAND` users | host-qualified `--repo` in argv and notices |
| mon_pr_tests `a_push_the_helper_could_not_make_is_tried_once_more_with_gh_when_gh_is_signed_in` | signed in: 2 pushes, 1 `auth status`, Pushed, PR opened; signed in but still refused: exactly 2 pushes, one notice, Refused, no token |
| mon_pr_tests `without_push_access_one_push_is_tried_and_the_commits_stay_local` (updated) | not signed in: one `auth status`, one push, no retry, no `pr` call |
| monitor_tests `while_on_the_pr_lane_commits_an_accepted_text_proposal_to_its_run_branch` (updated) | no leader → nothing taken over ticks (no run, tried empty); after `set_leader` → committed under `leader:lead-1` |
| vr-git-write tests/work.rs `a_push_lands_on_the_configured_url_and_is_never_forced` (updated) | non-ff → `PushRejected` |
| vr-git-write tests/work.rs `the_remote_rules_branches_are_listed_without_changing_anything_local` | ls-remote lists only `team-rules/<n>` heads; nothing local |
| vr-git-write tests/work.rs `a_push_through_gh_lands_like_the_helper_push_and_refuses_an_unplain_gh` | via-gh push lands; relative gh / plugin branch refused before git |
| vr-git-write work.rs unit `gh_becomes_the_only_helper_for_one_call_and_only_from_a_plain_absolute_path` | exact per-call config; space/`$`/`;`/quote/backtick paths refused |
Related set for the gate: crates/vr-ide/src/orch/mon_pr_tests.rs, crates/vr-ide/src/orch/runtime/monitor_tests.rs, crates/vr-ide/src/ai/monitor_approve_tests.rs (calls commit/revert, i18n), crates/vr-git-write/tests/work.rs, vr-git-write lib unit tests, the i18n key-parity test.

### New states (round 1)
- PR lane "waiting for leader": quit/Esc — nothing claimed, nothing to release; leader cleared later — lane stops taking; input change — next tick re-reads. No data at risk (test above).
- Push retry with gh: one extra blocking call (`gh auth status`, GH_TIMEOUT, process group killed) + one push (git timeout); cancel checked before; no loop; nothing stored except the final PushState; a hung gh is killed at the wall limit and counts as not signed in.
- Off-during-commit undo: reuses the store-failure undo (branch back with CAS on the commit), proposal `waiting`.
- Revert waiting on WORK_LOCK: runs on the view's job thread (monitor_tab `start_revert`), so the UI never blocks; lock order stays WORK_LOCK → store everywhere (commit, validate_for_pr, revert).

### Commands (round 1)
`CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/MPR/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (background) → qa-artifacts/MPR/check1.log:
```
run-heavy: all 1 heavy slot(s) busy, waiting; held by: ... (another repo)
    Checking vr-ide v0.1.0 (.../ws2-mpr/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 42.93s
exit=0
```
0 errors, 0 warnings. Target dir removed after. `rustfmt --edition 2024` on the 7 changed .rs files only.

### Self-review (round 1)
- Lock order checked: no path takes the store lock and then WORK_LOCK. `revert` early returns inside the store-read block drop both guards.
- `undo_branch` closure borrows only `work/branch/old/commit`; the record closure resets `off` on each (stale-retry) run.
- `gh_signed_in` only when `cfg.github` is Some, so off-GitHub repos never run gh (test `a_plugin_repository_off_github_gets_the_branch_only` keeps `argv().is_empty()`).
- Rejection detection depends on git's untranslated words; the runner forces `LC_ALL=C` (cmd.rs FIXED_ENV), and `git push --quiet` still prints ref status on error.
- Out of scope noticed: none.

### Rule compliance (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = the 10 files above, all from the review's findings (docs/team.md: the reviewer cited its "never a branch that already exists" line) |
| BASE-2 | pass | contracts kept: `next_auto`/`claim_auto`/`commit`/`revert` signatures unchanged; `WriteError` gains a variant (no exhaustive match outside the crate: `grep WriteError::` in vr-ide uses guarded arms); i18n placeholders match calls |
| BASE-3 | pass | each fix has a test listed under "Tests for the gate (round 1)" that fails on b465994; red/green at the batch gate (COST-38) |
| BASE-4 | pass | check1.log exit 0 quoted above |
| BASE-5 | pass | the only heavy command ran through run-heavy.sh |
| BASE-6 | pass | comments English, "why" only (e.g. revert's lock-order comment, rejection-detection comment); no bug history |
| BASE-7 | pass | no commit made |
| BASE-9 | pass | gh env drops host/repo/token vars; gh path refused unless plain absolute before it reaches a `!` helper; via-gh writes no config; ls-remote uses no credentials; errors still go through `clean`/redact (test `no_secret` on the refused retry) |
| BASE-10 | pass | no tests run (batch); related set listed |
| BASE-11 | pass | no stash/checkout/reset in the shared tree |
| BASE-12 | pass | tests use temp origins and the fake gh; nothing outside the repo except team files |
| BASE-13 | pass | deleted only my qa-artifacts/MPR/target and my two scratch copies there |
| BASE-14 | pass | the check ran as a background task; turn ended until its notification |
| BASE-15 | pass | stopped nothing; background task completed |
| BASE-16 | pass | reused `gh()`, `clean`, `delete/set_rules_branch` undo, `call_with`/`spec`/`refuse_foreign` of WorkClone, the existing `PrJob`; new `remote_rules_branches`/`push_rules_branch_via_gh` are WorkClone verbs beside `fetch`/`push_rules_branch` |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | progress lines under "## Fix round 1" per step |
| BASE-20 | pass | removed private `MonitorLoop` loop-thread `run_key`: `grep -n "self.run_key()"` showed its only caller was the replaced line; pub `MonitorLoop::run_key` (view) kept |
| BASE-21 | pass | notes hold no secret |
| BASE-22 | pass | new keys in `[mon_pr]` next to `no_access*`; verbs named like neighbours (`push_rules_branch_via_gh`, `remote_rules_branches`); tests named as sentences like their neighbours |
| BASE-23 | pass | entry paths touched: lane (monitor_tests updated), auto commit (mon_pr_tests off/number/gh tests), `r` revert (race + recorded tests), push retry and rejection (two tests) |
| BASE-24 | pass | no git index/history command |
| BASE-25 | n-a | batch mode (USER-20): guard runs at the gate |
| BASE-32 | pass | D-WS2-8 (one branch per team run: lane waits for leader; never an existing branch: origin names skipped) and D-WS2-9 (gh signed in counts as access: one retry per leader ruling; one notice) |
| BASE-35 | pass | USER-4/13/20 rows below |
| BASE-38 | pass | rustfmt only on the 7 changed .rs files |
| BASE-45 | pass | AC-M2/M3/M4 text unchanged in 01_spec-ws2.md Addendum 3; fixes restore conformance |
| BASE-51 | pass | no mutation experiment; the pre-edit copy of mon_pr.rs in qa-artifacts/MPR was a backup only, removed |
| BASE-54 | pass | build output only in qa-artifacts/MPR/target, removed |
| COST-1 | pass | cargo check through run-heavy.sh |
| COST-2 | pass | developer work only |
| COST-3 | pass | no sleep/poll loop in my commands (tests use one bounded 300/400 ms sleep, like the existing monitor tests) |
| COST-4 | pass | no suite run |
| COST-8 | pass | Edit tool, `perl -pi`/`-0pi`, `cat >>` appends; no python heredoc edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: `grep -rl "mon_pr\|push_rules_branch\|run_key"` over test files → the files listed |
| COST-13 | pass | scratch only in qa-artifacts/MPR |
| COST-16 | pass | check log read with grep/tail only |
| COST-26 | pass | no test runs; related set only at the gate |
| COST-31 | pass | "Self-review (round 1)" above |
| COST-37 | pass | brief's CARGO_TARGET_DIR / CARGO_PROFILE_DEV_DEBUG=0 with run-heavy |
| COST-38 | pass | batch mode: compile check only; tests listed |
| COST-39 | pass | run-heavy reported no leftover process (only the slot-wait line) |
| AC-M2 | pass | pending gate — `a_new_run_skips_a_branch_number_the_plugin_repository_already_has`, rejection notice test |
| AC-M3 | pass | pending gate — `switching_the_monitor_off_during_an_automatic_commit_commits_nothing`, `without_push_access_...` (one push, no retry when gh signed out) |
| AC-M4 | pass | pending gate — `a_revert_waits_for_a_lane_commit_that_holds_the_clone_and_builds_on_it`, `a_revert_never_drops_a_commit_its_run_records` |
| USER-13 | pass | waiting for the leader, number choice from origin, retry-with-gh decision (auth status), off check, rejection vs access classification — all code |
| USER-20 | pass | one `cargo check --workspace --all-targets` (background, run-heavy, brief's target dir, deleted after); no test/clippy/build |
| USER-4 | pass | no git/gh config written: gh helper is per-call `GIT_CONFIG_COUNT` config; global/system config still not read |
n-a: BASE-8 (no dependency) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data written) · BASE-28 (no third-party code) · BASE-29, BASE-41 (no browser session or credentials used) · BASE-31 (no container) · BASE-33 (gh sign-in/helper are runtime inputs checked each time) · BASE-34 (no step blocked or denied) · BASE-36 (single area) · BASE-37 (defects found by reading, reproduced by tests; no running-app replay in batch mode) · BASE-39 (store schema unchanged) · BASE-40 (no outward write by the task) · BASE-42 (no test settings changed) · BASE-43 (no access-rule fix) · BASE-44 (no fake data adapter for a client flow) · BASE-46 (runtime evidence pending the gate) · BASE-47 (no computed value) · BASE-48 (no machine state reported) · BASE-49 (no --help probe) · BASE-50 (developer, not verifier) · BASE-52 (no request closed) · BASE-53 (no reset/expiry value) · BASE-55 (TUI, no e2e suite)
n-a: COST-5, COST-7 (no browser/server) · COST-6 (no UI audit) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no snapshot regenerated) · COST-18, COST-24 (no full suite) · COST-19, COST-20, COST-21 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flaky test) · COST-30 (reviewer rule)

Nothing left running (the background check finished; no server, watcher or browser started).
DONE MPR
