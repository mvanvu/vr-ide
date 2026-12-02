# M7a — D1: the ai-dev-team work clone and its push path (developer notes)

Worktree: .claude/worktrees/m7a (branch team/m7a, from master ffbc975). Target dir: target-m7a inside the worktree (kept until merge, D125).

## Progress
- 2026-12-01 read: plan-p4 Track T monitor (D1 bullets, rows M7a, M6b–M12 and the M4 review note), plan-p3 rows M7/M7a, decisions D118-3, D119, D125, D137, 04_dev_M4.md (TreeReader, TreeBase::load, DM4-2), 04_dev_P4-1.md (plugin verbs, git_plugin runner), vr-git-write plugin.rs / cmd.rs / lib.rs, mon_validate.rs, mon_model.rs, mon_store.rs, merge.rs Gates, i18n. Disk 35 GB free.
- vr-git-write: new `work.rs` (`WorkClone`: clone_into, open, status, foreign_config, fetch, origin, local_head, contains, tree/blobs (through `PluginRepo` over the clone's git dir, so symlink and submodule modes refuse the tree), branch_oid, commit_files (plumbing, private index), set/delete_rules_branch, checkout_into/remove_checkout, fast_forward, reset_branch (`reset --keep`), plugin_push, user_credentials); `cmd.rs` PluginCall gains `index` and `extra`; plugin.rs `call_with`/`CallSpec` + crate-visible helpers. Build ok.
- tests `crates/vr-git-write/tests/work.rs` (13, bare origins): first run 12 ok / 1 failed (`reset --end-of-options` refused by git: `option '--end-of-options' must come before non-option arguments`; dropped, oid is validated hex). Rerun `--test work` → `ok. 13 passed; 0 failed`.
- vr-git-write: `WorkClone::with_checkout(parent, commit, f)` (temp linked worktree for the check, removed after). Test added to `a_checkout_for_the_check_is_made_and_removed`.
- vr-ide: `orch/mon_apply.rs` written (WorkConfig/work_dir/open_work, `impl TreeReader for WorkClone`, validate_d1, PluginCheck gate, apply_d1 with retry, record_applied/upsert, reconcile, Notice/NoticeKind), tests in `orch/mon_apply_tests.rs` (18); mon_model: `ProposalState::PushFailed`, `MrPhase::{Pushing, Stale, PushFailed, Aborted}` + `in_progress()`, `MrRecord.commit`; merge.rs `tail_of` → `pub(crate)`; i18n `[mon_apply]` blocks in en.toml and vi.toml (D137). Lib test build started.

## HAND-OVER
Leader's COST-16 stop (context past 290k). No edits after this section; worktree unstaged.

### Done, file by file (all unstaged in .claude/worktrees/m7a)
- `crates/vr-git-write/src/cmd.rs`: `PluginCall` gains `index: Option<&Path>` (`GIT_INDEX_FILE`) and `extra: &[(String, String)]` (config appended after `PLUGIN_CONFIG`, for this call only).
- `crates/vr-git-write/src/plugin.rs`: `call` delegates to new `pub(crate) call_with(CallSpec, …)`; new `CallSpec`; `pub(crate)` helpers `for_git_dir`, `url`, `branch`, `runner`, `deadline_now`, `resolve_ref`, `is_ancestor`; `local_keys`, `split_dir`, `rename_noreplace` made `pub(crate)`. No behaviour change for `PluginRepo`.
- `crates/vr-git-write/src/work.rs` (new): `WorkClone` — `clone_into`, `open` (absolute plain real folder, `.git` a real folder, top of the tree, not bare), `status`, `foreign_config` (refuses `url.`, `http.`, `include.`, `includeif.`, `credential.`, `filter.`, `core.sshcommand|gitproxy|askpass|worktree|fsmonitor|hookspath`, `remote.*.proxy|uploadpack|receivepack|vcs`), `fetch` (`<url> +refs/heads/<b>:refs/remotes/origin/<b>`), `origin`, `local_head`, `contains(tip, commit)`, `tree`/`blobs` (through `PluginRepo` on the git dir: symlink and submodule modes refuse the tree), `branch_oid`, `commit_files` (plumbing: hash-object -w, private index read-tree/update-index/write-tree, `commit-tree --no-gpg-sign`, identity from the user's `user.name`/`user.email`), `set_rules_branch`/`delete_rules_branch` (`team-rules/<n>` only, compare-and-swap), `with_checkout`/`checkout_into`/`remove_checkout`, `fast_forward` (`merge --ff-only`, on branch + clean), `reset_branch` (`reset --keep`, only from the expected oid), `plugin_push` (configured URL, `refs/heads/<b>:refs/heads/<b>`, no `+`/`--force`, `--no-verify`, `--recurse-submodules=no`, extra = the user's `credential.*` only), `user_credentials` (system then global, includes followed). Unit test `only_team_rules_numbers_are_rules_branches`.
- `crates/vr-git-write/src/lib.rs`: `mod work`, `pub use work::{RULES_BRANCH_PREFIX, WorkClone, WorkStatus}`; crate doc names the one push.
- `crates/vr-git-write/tests/work.rs` (new, 13 tests, bare origins): status/dirt/branch, open refusals, fetch moves origin only, symlink + submodule tree refused, commit modes/identity/untouched tree, identity required, rules branch CAS, ff/reset, push lands + never forced + only main pushed, global insteadOf ignored + only credential entries taken, local redirect/program keys refuse fetch/checkout/push, checkout made and removed (incl. `with_checkout`), clone over existing path refused. Last run (before `with_checkout` was added): `ok. 13 passed; 0 failed`.
- `crates/vr-ide/src/orch/mon_model.rs`: `ProposalState::PushFailed` (`push-failed`); `MrPhase::{Pushing, Stale, PushFailed, Aborted}` + `in_progress()`; `MrRecord.commit: Option<String>` (serde default, skipped when None); docs say `team-rules/<n>` in the work clone.
- `crates/vr-ide/src/orch/mon_store.rs`: test literal gets `commit: None`.
- `crates/vr-ide/src/orch/merge.rs`: `tail_of` → `pub(crate)` (reused).
- `crates/vr-ide/src/orch/mon_apply.rs` (was a 2-line stub): `WorkConfig`/`work_dir` (`team.plugin_work` or `<state>/team/work`), `open_work` (clone when absent, refuse dirty / other branch with one `NoticeKind`), `impl TreeReader for WorkClone`, `validate_d1` (fetch + `TreeBase::load` + validate, destination forced to Repo), `PluginCheck` gate (python3 `scripts/check-plugin.py`, scrubbed env, own process group killed at the wall limit), `apply_d1` (state check, existing branch refusal, fetch + `TreeBase::load` + `check_approval`, local-ahead refusal, commit on `team-rules/<n>`, check on a temp checkout (skipped when the commit has no regular-file check script), ff, push; after a failed push: fetch, origin containing the commit = merged, else reset to origin, retry once only when origin moved after re-check (`stale` on a changed target) + rebuild + regate; else `push-failed`), `record_applied`/`upsert`, `reconcile` (origin contains commit → merged; else rules branch removed, local branch reset when it holds the commit, `aborted`, proposal waiting; fetch failure → `Unsettled`, nothing changed), `Notice`/`NoticeKind::text(lang)` with literal `i18n::tf` keys.
- `crates/vr-ide/src/orch/mon_apply_tests.rs` (new, 18 tests): all behaviours above with a bare origin, a seed clone and hooked gates (origin moved during the gate to force a rejected push); `receive.maxInputSize=1` on origin for a push failure with origin unmoved; reconcile cases; PluginCheck pass/fail/timeout; notice texts in en and vi.
- `crates/vr-ide/src/i18n/en.toml`, `vi.toml`: own block `[mon_apply]` (14 keys).

### Left from the row
1. Result of the background `cargo test -p vr-ide --lib --no-run` (task bahlcuj68, started last; compile errors possible — mon_apply.rs and its tests have never compiled yet). Then run `-- orch::mon_apply orch::mon_ orch::merge` and fix.
2. Rerun `cargo test -p vr-git-write` (all; `--test work` now has the `with_checkout` part).
3. Red proofs by mutation (none done yet), one mutation at a time, copy to scratchpad → mutate → run → cp back → cmp. Suggested: work.rs (drop `refuse_foreign` in push; `+` in push refspec; `GIT_CONFIG_GLOBAL` read for push i.e. pass creds bypass; tree refusal relies on plugin.rs `tree_entry` 120000/160000), mon_apply.rs (retry count 2→3; `moved` check off; stale check skipped on retry; reconcile treats every record as merged; ready check off).
4. Gate: `--test remote_guard`, one `cargo test -p vr-ide --lib`, `cargo test -p vr-git-write`, `cargo fmt --all --check` (fix by hand) and `cargo clippy --workspace --all-targets -- -D warnings`, the `|| true` grep, per-ID compliance table (USER-13 quoted, D125, D118-3, D137, BASE rows).
5. Not wired (later rows M6b/M9): calling `open_work`/`validate_d1`/`apply_d1`/`reconcile` from the runtime and the view; the gate in a heavy slot (PluginCheck runs directly).

### Decisions (user away)
- DM7a-1 Commit by plumbing in a private index (bytes from the validated post text): no write through the work tree, no path followed, no hooks/filters; not signed (`--no-gpg-sign`), identity = the user's `user.name`/`user.email`.
- DM7a-2 All work-clone git calls use the plugin runner (user global/system config not read, hooks off, transport = configured URL's only). The push alone adds the user's `credential.*` entries (read with `git config --system/--global --includes`), nothing else — so a global `insteadOf`/proxy cannot redirect it.
- DM7a-3 The clone's own config is a deny-list (a user's clone has `branch.*`, `pull.*`, `user.*`…), refused before fetch, checkout, ff, reset and push.
- DM7a-4 Retry only when origin moved after a failed push (a non-moving failure — auth, size, server refusal — would fail the same way): `push-failed` at once. A push reported failed whose commit origin holds counts as merged.
- DM7a-5 The local branch must be an ancestor of `origin/<branch>` before apply, else refused (`work_ahead` notice): never push a user's unpushed commits.
- DM7a-6 No CHANGES.md row: ai-dev-team has no CHANGES.md (its change log is versioned rows in CLAUDE.md, outside the proposal allowlist); the commit message is the validated `commit_message`.
- DM7a-7 Missing work clone is cloned by code (USER-13); its parent folder is not created.
- DM7a-8 The check runs on a temporary linked worktree under `scratch` (`<state>/team`), removed with `--force` after (build output allowed); `PYTHONDONTWRITEBYTECODE=1`.
- DM7a-9 `reset` takes no `--end-of-options` (git refuses it there); the oid is validated hex.

### Red proofs
None yet. No file was mutated; nothing to restore (no scratchpad copies exist).

### Commands run
- `run-heavy.sh cargo build -p vr-git-write` → ok.
- `run-heavy.sh cargo test -p vr-git-write --test work` → 12 ok / 1 failed (reset `--end-of-options`), fixed; rerun `ok. 13 passed; 0 failed`.
- `run-heavy.sh cargo test -p vr-ide --lib --no-run` (background task bahlcuj68) → `Finished test profile … in 2m 43s`, exit 0 (mon_apply.rs and its tests compile; warnings not checked). No test of mon_apply has run yet: next step is `-- orch::mon_apply`.
- No fmt/clippy run yet. Disk 35 GB free at start. Nothing else running.

### Open questions
- Push with a real https remote and the user's credential helper is not testable locally (file transport never asks for credentials); held for QC on the return (plan risk USER-11/12).
- ~~Should a user-set `team.plugin_work` whose parent is missing be created?~~ Decided DM7a-10 below.

## Continuation (second developer, after the hand-over)
- 2026-12-01 read notes, plan row M7a + D1 bullets. Disk 36 GB free.
- `cargo test -p vr-git-write` → all suites ok (lib 14, move_dir 15, plugin 18, work 13 incl. `with_checkout`, write 38).
- `cargo test -p vr-ide --lib -- orch::mon_` → `ok. 155 passed; 0 failed` (18 mon_apply).
- Red proofs (below). R1 found a gap: pushing to the remote name `origin` instead of the URL survived every test. Test added: `a_push_lands_on_the_configured_url_and_is_never_forced` now points the clone's own `remote.origin.url`/`pushurl` at a decoy bare repo and asserts the decoy stays empty.
- DM7a-10 (open question, USER-13): a missing parent of the work clone path is never created, for `team.plugin_work` or the default. A missing parent of a user-set path is most likely an unmounted disk or a typo; creating it would put the clone (and the user's pushes) where the user does not look, e.g. under an empty mount point. `<state>/team` is made by the team state code (ai_team, lock + ownership checks), which D1 must not bypass. Result: `work_unusable` notice naming the path, proposal stays waiting. Test `a_work_path_whose_parent_is_missing_is_refused_and_nothing_is_created`; doc on `open_work`.

### Red proofs (copy in `.ai-dev-team/workspace/qa-artifacts/M7a/*.orig` → mutate → run → cp back → cmp empty)
| # | File | Mutation | Test that went red |
|---|---|---|---|
| R1 | work.rs `plugin_push` | push to `origin` (remote name) instead of the configured URL | first: none (gap); after the new decoy assert: `a_push_lands_on_the_configured_url_and_is_never_forced` (origin tip ≠ commit) |
| R2 | work.rs `plugin_push` | refspec `+refs/heads/…` | `a_push_lands_…_never_forced` (`unwrap_err()` on `Ok`) |
| R2b | work.rs `plugin_push` | `--force` added | same, same message |
| R3 | plugin.rs `tree_entry` (the rule `WorkClone::tree` delegates to) | `120000` accepted as `100644` | vr-git-write `a_tree_with_a_symlink_or_a_submodule_is_refused`; vr-ide `a_symlink_or_a_submodule_on_origin_refuses_the_base` |
| R4 | mon_apply.rs | `!moved` dropped (retry when origin did not move) | `a_push_refused_while_origin_did_not_move_is_push_failed_at_once` (`no retry: 2 vs 1`) |
| R5 | mon_apply.rs | `tries >= 2` → `>= 3` | `a_second_rejection_is_push_failed_with_one_notice` (`retried once, not more: 3 vs 2`) |
| R6 | mon_apply.rs | retry checks the approval on the old base (fresh `TreeBase::load` unused) | `a_target_changed_on_origin_before_the_retry_is_stale` (`Merged` vs `Stale`) |
| R7a | mon_apply.rs `check_ready` | dirty refused only when detached | `a_missing_clone_is_made_and_a_dirty_or_moved_one_is_refused_with_one_notice` (line 280) |
| R7b | mon_apply.rs `check_ready` | other branch refused only when detached | same test (line 284) |
| R8 | mon_apply.rs `reconcile` | judge = commit present locally, not in origin | `reconcile_takes_origin_as_the_judge_of_an_interrupted_landing` (`[Merged, Merged, …]` vs `[Aborted, Aborted, …]`) |
| R9 | work.rs `user_credentials` | `url.*` keys taken too | `the_users_insteadof_is_ignored_and_only_credential_entries_are_taken` |
All restored; `cmp` empty after each.

### Leader notes received mid-task
- DC1 edits vr-config settings.rs: M7a does not touch vr-config at all; `team.plugin_work` was already on ffbc975 (settings.rs `TeamSettings.plugin_work`, validation "empty or an absolute path"). No block to add.
- Master is not merged here (leader merges after DONE).

### Gate (after the last code edit)
- fmt: the hand-over code had ~60 rustfmt diffs in work.rs, tests/work.rs, mon_apply.rs, mon_apply_tests.rs, all fixed by hand (no `cargo fmt` write).
- Place audit: the first full lib run failed `place_audit_every_audited_line_is_marked` (6 local disk/process lines in mon_apply.rs). Fix: `orch/mon_apply.rs` added to `LOCAL_STATE` in place_audit_tests.rs with its reason, the same way mon_store/mon_digest/mon_collect are listed (the monitor never runs for a remote window, AC-M14). **For review: this widens a security audit exception list (SEC-R8/R9).** M9 must keep D1 calls in the local-only runtime.
- `cargo test -p vr-git-write` → lib 14, move_dir 15, plugin 18, work 13, write 38: all `ok`, 0 failed.
- `cargo test -p vr-ide --test remote_guard` → `ok. 14 passed; 0 failed` (150.7 s).
- `cargo test -p vr-ide --lib -- place_audit` → `ok. 20 passed; 0 failed`.
- `cargo test -p vr-ide --lib` (after the audit fix) → `2517 passed; 1 failed; 13 ignored`: `orch::migrate::tests::migrate_waits_while_a_run_is_active` (migrate_tests.rs:274, `matches!(r.run(false), Outcome::Committed(_))`). The file is not touched by M7a, the test passed in the earlier full run, and `-- orch::migrate` alone → `ok. 11 passed`. Recorded as a load flake for the leader's flake list.
- Guard as written, run last: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → exit 0, `Finished dev profile`.
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty; the same grep over the 3 untracked new files → empty.
- Disk 42 GB free at end. Nothing left running (every background cargo task finished).

## Fix round 1 (review_M7a.md: 1 blocker, 2 major, 4 minor)
### Progress
- 2026-12-01 read review_M7a.md and these notes. Disk 40 GB free. Worktree head 78ba12e, clean.
- F1 + F5 tests first (vr-git-write tests/work.rs): `--test work` → `12 passed; 4 failed` (alternateRefsCommand not refused; `remote.<url>.url` not refused; config.worktree insteadOf not refused; gate leftover kept). Fix in work.rs (`config_keys` over every scope with `--show-scope`, `foreign_key` with URL-like remote names, new keys, `remove_stale_checkouts`) → `ok. 16 passed; 0 failed`.
- F2/F3/F4/F6/F7 + F5 wiring in mon_apply.rs: tests written (8 new, 2 extended) together with the code (the vr-ide lib does not compile against the old API, so their red is shown by mutation below). `not_text` after both `check_approval`; `Outcome::Unsettled` (record stays `Pushing`, proposal `Applying`) when the fetch after the push fails; fast-forward failure → `Refused` + `work_unusable`; `PushFailed { put_back }` + key `push_failed_kept`; `Merged { checked }` + key `merged_unchecked`; `Landing::left` + `abandoned()` + `drop_left` (parent on origin required); `reconcile(work, scratch, file)` removes gate leftovers and drops a left commit. WorkClone::parent added.
- First `-- orch::mon_apply` run: 26 ok, 1 failed: `a_proposal_that_turns_code_on_the_moved_origin_is_not_retried` got `PushFailed("approval does not match the re-validated content")`. The class is part of the approved content hash, so the retry's `check_approval` already refuses a proposal that turned Code; the second `not_text` stays as defense in depth (brief) but cannot be reached by a real proposal, so it has no red proof. Test now asserts what really happens (refused at the re-check, one gate call, nothing pushed, clone back on origin).
- `-- orch::mon_` → `ok. 164 passed; 0 failed`.
- Red proofs R10–R20 (table below), each restored and `cmp` empty.
- fmt: 14 rustfmt diffs in the new tests and one in mon_apply.rs, fixed by hand. `cargo fmt --all --check` → clean. Clippy `--workspace --all-targets -D warnings` → exit 0.
- `cargo test -p vr-git-write` → lib 14, move_dir 15, plugin 18, work 16, write 38: all ok.
- Disk 26 GB free (limit 22).
- Full lib run 1: `2564 passed; 3 failed` — 2 i18n scanner failures (my `if`-chosen key was not a string literal at the call site; fixed by one literal `tf` call per variant) + `orch::migrate::tests::migrate_waits_while_a_run_is_active` (watched flake, not touched). Run 2 (after the fix): `2565 passed; 2 failed` — `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone` ("timed out") and `remote_explorer_tests::remote_explorer_delete_asks_delete_permanently_on_host_and_deletes_on_the_server` ("waiting for the server"), both timeouts while two other worktrees held the heavy slots; files not touched by M7a; migrate passed. Rerun of those two + `i18n_tests` + `orch::mon_` → `ok. 184 passed; 0 failed`. For the leader's flake list.
- `--test remote_guard` → `ok. 15 passed; 0 failed` (247 s).
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty.
- Guard as written, run last after the final edit: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → exit 0, `Finished dev profile`. Disk 36 GB free. Nothing left running. Changes unstaged.

### Decisions (user away)
- DM7a-11 (F3) A push whose read-back fetch fails ends as `Outcome::Unsettled`: record stays `pushing` (gate_log = why), proposal `applying` (→ `waiting` at start by `at_start`), `team-rules/<n>` and the local branch untouched; `reconcile` at the next start judges it from origin. Notice: existing `unsettled` key.
- DM7a-12 (F4) "A landing that did not land" = an MR record that is neither in progress nor merged and has a commit (`abandoned(file)`). Its commit is dropped from the work clone's branch by code only when it is the branch head and its parent is on origin's tip (so no user commit can leave the branch). Done in `reconcile` (at start) and in `apply_d1` via `Landing::left` (M9 passes `abandoned(&file)`), so the `work_ahead` notice is only for the user's own commits.
- DM7a-13 (F6) A fast-forward refused after the check (clone dirtied, moved, or a foreign key added during the check) ends `Refused` with `work_unusable`, record `failed`, proposal waiting. A failed reset after a failed push gives `push_failed_kept` (the branch still holds the commit, removed by DM7a-12 once clean).
- DM7a-14 (F7) No check script stays a pass (the plugin may not ship one), but the record's gate_log keeps "no check ran" and the notice is `merged_unchecked` naming the script.
- DM7a-15 (F1) The clone's config is read over every scope (`--show-scope`, entries of scope `command` — the runner's own `-c` — skipped) instead of refusing `extensions.worktreeConfig`, which sparse-checkout turns on in ordinary clones. A malformed listing refuses.
- DM7a-16 (F5) Gate leftovers: only real folders named `.vr-ide-gate-*` directly under `<state>/team`; a symlink with that name is left alone (never followed); then `worktree prune`.

### Red proofs, fix round 1 (copies `qa-artifacts/M7a/work.rs.fix1.orig`, `mon_apply.rs.fix1.orig`; one mutation per run, `cp` back, `cmp` empty)
| # | File | Mutation | Red test |
|---|---|---|---|
| R10 | work.rs `foreign_key` | URL-like remote subsection not refused (`:`/`/` dropped) | `a_remote_named_by_the_url_cannot_redirect_the_fetch_or_the_push` (`None` vs `remote.<origin>.url`) |
| R11 | work.rs `config_keys` | `--local` added | `an_insteadof_in_the_worktree_config_is_refused` (`None` vs `url.<decoy>.insteadof`) |
| R12 | work.rs list | `gpg.` removed | `a_redirect_or_program_key_…` (`gpg.program`) |
| R13 | work.rs `remove_stale_checkouts` | every entry skipped | `a_checkout_left_by_an_interrupted_check_is_removed_and_nothing_else` (`!left.exists()`) |
| R14 | mon_apply.rs | first `not_text` off | `an_approved_code_proposal_writes_commits_and_pushes_nothing` (`Merged{..}` vs `Refused`: the edit of check-plugin.py landed) |
| R15 | mon_apply.rs | fetch-after-push error → `push_failed` | `a_landed_push_whose_fetch_fails_is_left_to_reconcile`, `a_failed_push_whose_fetch_fails_too_is_left_to_reconcile` |
| R16 | mon_apply.rs `drop_left` | never drops | `a_commit_of_a_landing_that_did_not_land_is_dropped_by_code`, `a_failed_push_whose_fetch_fails_too_…`, `reconcile_takes_origin_as_the_judge_…` |
| R17 | mon_apply.rs | ff failure → `push_failed` | `a_clone_dirtied_during_the_check_makes_the_proposal_wait` (`PushFailed("local changes …")` vs `Refused`) |
| R18 | mon_apply.rs | `put_back` true after a failed reset | `a_push_failed_whose_reset_failed_does_not_claim_the_clone_is_back` |
| R19 | mon_apply.rs | `checked` always true | `without_a_check_script_no_check_runs` |
| R20 | mon_apply.rs `reconcile` | leftover removal pointed elsewhere | `reconcile_removes_a_checkout_left_by_an_interrupted_check` |
Not provable: the retry's `not_text` (the class is in the approved hash; `check_approval` refuses first, test `a_proposal_that_turns_code_on_the_moved_origin_is_not_retried`). R13 first try (`ours ||`) inverted the filter and deleted the test's other folders in its temp dir only; redone as "skip all".

### Per finding
| Finding | Fix | Tests |
|---|---|---|
| 1 blocker deny-list bypass | work.rs: `config_keys` (all scopes, `--show-scope`), `foreign_key` refuses any `remote.<sub>.*` with `:`/`/`/`\` in `<sub>`; `core.alternaterefscommand`, `gpg.`, `push.gpgsign` added | `a_remote_named_by_the_url_…` (url + pushurl decoy, decoy empty), `an_insteadof_in_the_worktree_config_is_refused` (decoy empty), redirect test +4 keys |
| 2 major Code lands | `not_text` after both `check_approval` calls | `an_approved_code_proposal_writes_commits_and_pushes_nothing`, `a_proposal_that_turns_code_on_the_moved_origin_is_not_retried` |
| 3 major push-failed after a landed push | `Outcome::Unsettled`, record kept `pushing` | two `…_fetch_fails_…_left_to_reconcile` tests (incl. reconcile → merged / aborted) |
| 4 minor aborted commit blocks | `abandoned`, `drop_left`, `Landing::left`, reconcile | `a_commit_of_a_landing_that_did_not_land_is_dropped_by_code` |
| 5 minor gate leftovers | `WorkClone::remove_stale_checkouts`, called by `reconcile(work, scratch, file)` | vr-git-write + mon_apply leftover tests |
| 6 minor dirty clone / wrong notice | ff failure → `Refused` + `work_unusable`; `PushFailed { put_back }` + `push_failed_kept` | `a_clone_dirtied_during_the_check_…`, `a_push_failed_whose_reset_failed_…` |
| 7 minor no check ran | `Merged { checked }` + `merged_unchecked`, gate_log keeps the tail | `without_a_check_script_no_check_runs` (en + vi) |

### Rule compliance, fix round 1
| ID | Rule | Status | Evidence |
|---|---|---|---|
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | Text-only landing checked by code (F2), unknown push result left to code's reconcile (F3), own failed commit dropped by code not handed to the user (F4), leftovers removed by code (F5), dirty-during-check decided by code (F6). |
| USER-12 | "while away the leader asks nothing and proposes nothing that waits on the user: it decides, acts, records the choice" | pass | DM7a-11..16 decided and recorded. |
| USER-11 | single simple commands, no cd/heredoc/pipe/`;` | pass | Only the allowed grep pipe; the guard's `&&` runs inside `run-heavy.sh sh -c` as given. |
| SEC-M6 | a proposal cannot weaken its own gate; Code approval writes nothing else | pass | `not_text`; R14 showed a Code edit of check-plugin.py landing without it. |
| D118-3 | "an approved monitor text proposal is committed, gated by check-plugin.py, fast-forwarded and pushed by vr-ide code" | pass | Text only (F2); a landing without the script is said so (F7). |
| D119-5 | explicit URL only | pass | F1: the clone's config can no longer redirect the URL (R10, R11). |
| D125 | target dir kept; never read the user's accounts/credential stores; throwaway HOME | pass | target-m7a kept; no read of accounts, ~/.claude, ~/.ssh, ~/.gitconfig, ~/.git-credentials; tests use temp HOME. |
| D137 | notice texts in en.toml / vi.toml | pass | `push_failed_kept`, `merged_unchecked` in `[mon_apply]` en + vi; `every_notice_has_english_and_vietnamese_text_…` covers both variants; i18n_tests ok. |
| BASE-10 | related tests + mapped guards | pass | vr-git-write, `orch::mon_`, remote_guard, full lib, guard. |
| BASE-14/15/17/18/19 | no polling, stop own only, no installs, no agents, notes | pass | — |
| COST-9 | nothing left running | pass | every background cargo run finished. |

## Rule compliance
| ID | Rule | Status | Evidence |
|---|---|---|---|
| USER-13 | "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | Work clone path, clone-when-missing, refuse dirty/other branch/ahead, retry only when origin moved, stale check, push-failed, reconcile: all code (mon_apply.rs). Open question decided by code: DM7a-10. |
| USER-12 | "while away the leader asks nothing and proposes nothing that waits on the user: it decides, acts, records the choice" | pass | DM7a-10 decided and recorded; no question to the user. |
| USER-11 | "while away no step may stop on a permission prompt ... single simple commands instead of chains with cd, &&, pipes, heredocs" | pass | No cd/heredoc/pipe/`;`; the one `&&` is the guard run inside run-heavy as given; the one pipe is the allowed grep. |
| USER-4 | "vr-ide stays self-contained — never change other applications or system settings" | pass | Push reads only the user's `credential.*` entries, never writes git config; tests use a throwaway HOME. |
| USER-8 / USER-14 | Team cleans its own build output | n-a | target-m7a kept until merge (D125). |
| D125 | "A task keeps its target dir until it is merged or abandoned ... never read the user's real vr-ide account, credential or state stores; use tests, fixtures or a throwaway HOME" | pass | target-m7a kept; no read of accounts, ~/.claude, ~/.ssh, ~/.gitconfig, ~/.git-credentials; tests set HOME/XDG_CONFIG_HOME to temp dirs. |
| D118-3 | "an approved monitor text proposal is committed, gated by check-plugin.py, fast-forwarded and pushed by vr-ide code" | pass | `apply_d1`: commit on `team-rules/<n>` → `PluginCheck` (scripts/check-plugin.py) on a temp checkout → `fast_forward` → `plugin_push`; tests `an_approved_proposal_is_committed_checked_fast_forwarded_and_pushed`, R1–R6. Real https push with the user's helper: held for QC on the return (USER-11/12). |
| D137 | Notice texts in en.toml / vi.toml | pass | `[mon_apply]` blocks; `every_notice_has_english_and_vietnamese_text_with_its_values`. |
| BASE-10 | Only related tests + mapped guards | pass | vr-git-write, mon_* filters, place_audit, remote_guard, one full lib run (plus one rerun after the audit fix). |
| BASE-14 | No sleep/poll loops | pass | Background tasks ended the turn; resumed on notification. |
| BASE-15 | Stop only what you started | pass | No kill commands used. |
| BASE-16 | Reuse | pass | `PluginRepo` tree rule, plugin runner, `merge::tail_of`, `TreeBase::load`/`check_approval` reused. |
| BASE-17 | No SDK installs | pass | None. |
| BASE-18 | No own agents | pass | None spawned. |
| BASE-19 | Notes + progress lines | pass | This file. |
| COST-9 | Nothing left running | pass | All background cargo runs completed. |
| Red proofs | Mutation per key behaviour | pass | R1–R9 table above; R1 found and closed a gap. |
Counts: pass 16, n-a 1.

## QC adoption and merge check
Result: MERGE_OK (head 17799bb plus the unstaged adoption below).

Adopted (unstaged):
- `crates/vr-ide/src/orch/mon_apply_m7a_tests.rs` (6 tests, from `mon_apply_qc_m7a.rs`), wired from `orch/mon_apply_tests.rs` as `#[path = "mon_apply_m7a_tests.rs"] mod m7a_landing;`. `#[ignore]` removed, `qc_m7a_` prefix dropped, every assertion kept. The doc comments `/// 3.` .. `/// 7.` became `/// Case N:` (clippy `doc_lazy_continuation`). The file name must end in `_tests.rs`, or `place_audit_every_audited_line_is_marked` scans it as production code and fails (first name `mon_apply_m7a.rs` failed it).
- `crates/vr-git-write/tests/work.rs`: `every_redirect_attempt_is_refused_and_the_decoys_stay_empty` plus the helpers it needs (`git`, `git_try`, `refs`, `commit`). All assertions kept. Only the temp-dir prefix and the commit message text changed.
- Not adopted: `qc_m7a_https_push_asks_the_credential_helper_and_reaches_only_the_configured_url`. It needs a cert and a server script (`QC_TOOLS`: httpsgit.py, cert.pem, key.pem) outside the repo, so it stays a QC artifact in qa-artifacts/M7a/qc/src.
- Formatting: no `cargo fmt` write was run. The formatted text came from `rustfmt --emit stdout` on the two new or changed files, copied over by hand. `cargo fmt --all --check` is clean.

Merge check (logs in .ai-dev-team/workspace/qa-artifacts/M7a/merge/):
| Step | Result | Log |
|---|---|---|
| `cargo fmt --all --check` | clean | n/a |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 (after the doc-comment fix) | clippy.log |
| `cargo test -p vr-git-write` | all ok; the redirect test ok (14+15+18+17+38 passed, 0 failed) | vr-git-write.log |
| `cargo test -p vr-ide --lib` | run 1: 2579 passed, 2 failed (`place_audit_every_audited_line_is_marked`, caused by my file name, fixed; `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone`, timeout). Run 2 after the fix: 2580 passed, 1 failed (`ai_switch_tests::a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt`, timeout). | lib-run1-failed.log, lib-run2-failed.log |
| flake reruns, both ai_switch tests alone | 3/3 passed (the late-switch test 4/4); `place_audit` (27 tests incl. `m7a_landing`) ok | flake-rerun3.log |
| `--test hook_roots` / `no_vr_team` / `remote_guard` | 9 / 2 / 15 passed, 0 failed | guards.log |
| `git diff -U0 \| grep -nE '\|\| true\|&& false'` | empty | n/a |

Flake judgement: the two `ai_switch_tests` failures are timeouts in `ai_tests.rs:84` under a 2-minute full run. Each passed 3/3 alone, and the branch diff touches no `ai_switch` or `ai_tests` file (changed.txt). `orch::migrate::tests::migrate_waits_while_a_run_is_active` did not fail. The one real failure (place audit) was caused by my adoption and is fixed. The last full lib run therefore still had the one flaky timeout, which passed alone.

Changed files: `git diff master...HEAD --name-only` saved to qa-artifacts/M7a/merge/changed.txt (13 files), plus the unstaged adoption files listed above and this notes file. Free disk at the end: 33 GB. Nothing left running.

## Merge check 2 (after S8b)

Head d1e049c (master merged in, S8b included). Logs: .ai-dev-team/workspace/qa-artifacts/M7a/merge2/

| Step | Result |
|---|---|
| cargo fmt --all --check | clean (fmt.log) |
| clippy --workspace --all-targets -D warnings | clean (clippy.log) |
| cargo test -p vr-ide --lib | 2592 passed, 0 failed, 15 ignored (lib.log) |
| cargo test -p vr-git-write | 14+15+18+17+38 passed, 0 failed (gitwrite.log) |
| remote_guard / hook_roots / no_vr_team | 15 / 9 / 2 passed, 0 failed (guards.log) |
| i18n key checks | i18n_tests::* and every_key_a_call_site_names_has_an_english_entry ok (inside lib.log) |
| diff grep for `|| true` / `&& false` | empty |

Flakes: none. Verdict: MERGE_OK.
