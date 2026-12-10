# FU-MONGH the monitor PR lane pushes and opens PRs only as the plugin repository's owner account

Worktree: .worktrees/monitor-gh (branch team/monitor-gh from master 9f1ca36)

## Progress
- start: notes created; reading mon_pr.rs, work.rs, tests, decisions D-WS2-8/9/42/43
- read done; plan: account = team.plugin_gh_account else owner of github repo; token via gh auth token --user; GH_TOKEN for every gh call and the push (gh helper); no fallback
- 15:07 re-scoped by D-WS2-44: no automatic push/PR; F1 command opens the PR after an account picker
- vr-config override reverted (not needed after D-WS2-44/45); vr-git-write push_rules_branch_via_gh takes the account token (GH_TOKEN env for that call) + test updated
- mon_pr: send()/send_run() replace publish; gh_accounts/account_token/GH_TOKEN; commit/revert record only; model PrBook.sent/unsent/pending; panel ai/monitor_send.rs, DialogAction MonitorSend/MonitorAccount, status_bar::monitor_area + app.rs click
- STOP: the vr-ide roots hook now refuses every command in .worktrees/monitor-gh ("this folder was removed from the workspace, so this session no longer has access to it. Do not try another way in"). BLOCKED-STEP: the rest of the task; nothing below was done. Hand-over for the next agent follows.

## Scope as finally given (D-WS2-44 then D-WS2-45, coordinator messages)
- AC-1: the monitor never pushes or opens a PR by itself; approved proposals are committed locally on team-rules/<n> (as before) and recorded in the store as pending.
- AC-2: click on the status bar "Monitor ON" mark -> panel (ConfirmDialog style) listing unsent proposals in plain words (change summary + reason, no diff), one "Open PR" button (empty: one line + Close). Open PR -> picker of gh's logins (owner from the URL first, selected) -> push team-rules/<n> + gh pr create/edit as that login only. No login -> nothing sent, one notice (gh auth login).
- AC-3: fake gh with two logins (active = another account): push/PR as the picked login; automatic approval sends nothing; no login -> no push + one notice; no token in notices/logs. Plus a UI test: status-bar click -> panel -> button -> picker.

## State of the worktree (team/monitor-gh, uncompiled: unverified: tree not compiled since the first edit; NO cargo per D-WS2-41)
Files changed (all edits by me, nothing staged):
- crates/vr-git-write/src/cmd.rs: PluginCall gets `env: &[(&str,&str)]`, appended to the child's vars in git_plugin.
- crates/vr-git-write/src/plugin.rs: CallSpec gets `env`, passed to PluginCall; `call()` uses `env: &[]`.
- crates/vr-git-write/src/work.rs: the two other CallSpec literals and `spec()` get `env: &[]`; `push_rules_branch_via_gh(name, gh, token)` (gh auth git-credential as only helper + GH_TOKEN=token in git's env for that call; `plain_token` check, Refused otherwise); `push_with(name, creds, env)` builds `CallSpec { env, ..self.spec(..) }`; crate doc updated.
- crates/vr-git-write/tests/work.rs: `a_push_through_gh_lands_like_the_helper_push_and_refuses_an_unplain_gh` rewritten: pre-receive hook logs GH_TOKEN; bad tokens refused before git; via_gh push sees TOKEN; user-helper push sees none.
- crates/vr-ide/src/orch/mon_model.rs: `PrBook.sent: Vec<Sent>` (serde default, skip if empty), `Sent {n, head, account}`, `PrBook::sent_of/unsent/pending`, is_empty includes sent; pr_refused doc.
- crates/vr-ide/src/orch/mon_pr.rs: module doc (D-WS2-44/45 access paragraph); gh section rewritten: `gh_output` (both streams, drops GIT_*, GH_DROP_ENV, GH_TOKEN/GITHUB_TOKEN; sets GH_TOKEN only from a GhToken), `gh(cfg,args,stdin,token)`, `gh_state(cfg, run, account)` (no gh call without the run's sent account), `pr_state`, `sent_account`, `GhToken` (Debug hides it), `login_ok`, `gh_accounts` (auth status --json hosts, text fallback, owner_first), `logins_json`, `logins_text`, `account_token` (gh auth token --hostname github.com --user X); `gh_signed_in` removed; commit() and revert() no longer push (publish removed); new `send(cfg, store, account, lang, cancel)` + `send_run` (pushes each pending run as the account, records Sent, opens/edits the PR with the account's token, retries a failed PR at the next send); `no_access(cfg, lang, run, error)`. Not yet rustfmt'ed (rustfmt --check showed only line wraps).
- crates/vr-ide/src/ai/monitor_tab.rs: `act()` split into `act_at(app, repo)`; `Done::Accounts(Result<Vec<String>,String>)` + finish_job arm -> `send::accounts_found`; `#[path = "monitor_send.rs"] pub(crate) mod send;`. Send jobs reuse JobKind::Apply with id "PR" (a new JobKind would need ui/orch_monitor.rs's exhaustive match: merge point if wanted).
- crates/vr-ide/src/ai/monitor_send.rs (new): `panel_items`, `open_panel`, `ready`, `open_pr`, `accounts_found`, `send_as`; declares `#[cfg(test)] #[path = "monitor_send_tests.rs"] mod tests;` -> THAT FILE DOES NOT EXIST YET (compile error until written).
- crates/vr-ide/src/commands/dialog.rs: `DialogAction::MonitorSend { can_send }`, `DialogAction::MonitorAccount(Vec<String>)` + answer arms.
- crates/vr-ide/src/ui/status_bar.rs: `pub fn monitor_area(app, area) -> Option<Rect>`.
- crates/vr-ide/src/app.rs: route_mouse: left click inside monitor_area(layout.status) -> `send::open_panel` (after the palette block).
- crates/vr-ide/src/orch/mon_pr_tests.rs: PARTLY edited: every `fx.auto("` became `fx.auto_sent("`; `fake_gh` replaced by a raw-string version (logins/, active, auth status --json, auth token --user, tokens.log). STILL TO DO there:
  1. the consts block I added names `OTHER`/`OTHER_TOKEN` which clash with the existing `OTHER` (agents/reviewer.md): rename to `ALT`/`ALT_TOKEN` (perl edit was refused by the hook);
  2. in `Fx::with` after `executable(&fake.join("gh"))`: write `logins/acme` = OWNER_TOKEN, `logins/octo` = ALT_TOKEN, `active` = octo;
  3. Fx helpers: `auto_sent(id)` = auto + `send_as(OWNER)` when `file().pr.pending()` is not empty; `send_as(account)`; `send_with(cfg, Option<&str>)` calling `send(cfg, &self.store, account, Lang::En, &cancel)`;
  4. rewrite: `without_push_access_one_push_is_tried_and_the_commits_stay_local` -> a refused push gives one notice, the next send tries again (count_pushes(2)); `a_failed_pull_request_is_not_retried_and_later_pushes_say_so` -> next send creates it (pr create count 2, url pull/7); `r_on_a_committed_proposal...` and `d_on_a_committed...` need `fx.send_as(OWNER)` after the revert before the origin asserts; `a_revert_waits_for_a_lane_commit...` likewise before its origin assert; `gh_is_never_sent_to_another_host_or_repository_by_the_environment` -> auto_with + send_with(&cfg, Some(OWNER)), also put GH_TOKEN/GITHUB_TOKEN = ALT_TOKEN in cfg.env and assert env.log empty; delete `a_push_the_helper_could_not_make_is_tried_once_more_with_gh_when_gh_is_signed_in` (D-WS2-9 retry removed);
  5. new tests: AC-1 `the_monitor_records_proposals_and_sends_nothing_by_itself` (auto + revert: origin only main, argv.log empty, pending 1); AC-3 `the_send_pushes_and_opens_the_pull_request_as_the_picked_account_only` (pre-receive hook logs GH_TOKEN; push and every `pr ` line in tokens.log carry the picked login's token, never ALT_TOKEN when acme picked; `auth token` lines carry none; picking octo next sends with ALT_TOKEN; gh_accounts == [acme, octo] although octo is active); AC-2/AC-3 `without_a_login_nothing_is_sent_and_one_notice_names_gh_auth_login` (remove logins/acme: one warn naming acme + gh auth login, no push, no `pr ` call, pending kept; no logins: gh_accounts empty, send(None) one warn); `gh_state_is_read_only_as_the_account_of_the_last_send`; unit tests for logins_json / logins_text / owner_first / login_ok / account_token refusing a non-token output without echoing it / GhToken Debug.
- crates/vr-ide/src/ai/monitor_send_tests.rs: to write: panel_items cases (pending run, sent prefix excluded, revert of a sent commit named, commit+revert both unsent left out, empty -> no items); UI test: runtime fixture like commands/team.rs `team()`+`started(Orchestrator)`+`team.monitor_toggle` so the mark shows, then `mon_watch.set_hooks(Hooks{..pr with github acme + a fake gh answering auth status --json with acme/octo..})` and `set_file(file with state.on=true and a pending run)`, render a 200x40 frame, click `monitor_area(..)` -> dialog MonitorSend with the item text and [Open PR, Close]; Enter -> poll until MonitorAccount opens with buttons [acme, octo, Cancel], selected 0; Esc -> nothing pushed (argv only `auth status ...`).
- docs/team.md access paragraph (lines ~480-495 "Access is decided by code...") and the "kept local / does not push again" sentences: rewrite for D-WS2-44/45; README monitor paragraph if it says PRs open automatically.
- crates/vr-config: my earlier override edits were removed again by hand (diff empty).

## i18n keys for the leader to merge (en; vi needed too)
[mon_pr]
- no_login = "Monitor: nothing was sent: gh is signed in to no GitHub account. Sign in with: gh auth login --hostname github.com"
- gh_login = "Monitor: nothing was sent: gh has no usable login for {account} ({error}). Sign in as {account} with: gh auth login --hostname github.com"
- nothing_to_send = "Monitor: no recorded proposals wait to be sent"
- remove (no longer used): kept_local, pushed_branch
- text change suggested: no_access / no_access_branch / push_rejected say "vr-ide does not push it again" -> "the next Open PR tries again"; committed -> "...recorded on {branch} ({commit}); open the pull request from the Monitor ON mark"
[mon_send] (new section)
- title = "Monitor: proposals to send"
- intro = "Recorded proposals not sent yet. Open PR pushes them and opens the pull request; it asks which GitHub account to use."
- empty = "No recorded proposals wait to be sent."
- why = "Why"
- revert = "Takes back proposal {id}"
- open = "Open PR"
- close = "Close"
- account_title = "Open the pull request as"
- account_message = "Which GitHub account pushes the branch and opens the pull request? These are the logins gh holds; the repository owner comes first."
- accounts_failed = "Monitor: gh's logins could not be read ({error}); nothing was sent"
Reused: dialog.cancel, orch_monitor.act_none, orch_monitor.busy.

## Shared files / merge points
- crates/vr-ide/src/app.rs (one block in route_mouse), commands/dialog.rs (2 variants + 2 arms), ui/status_bar.rs (monitor_area), ai/monitor_tab.rs.
- ui/orch_monitor.rs NOT touched: its `in PR` label and `pr_where` still say "in PR"/"(local only)"; a run sent once then given new local commits still shows its PR url. Suggest a follow-up there (BUG-MONIDLE's file).
- runtime.rs, mon_run.rs, runtime/monitor.rs untouched: they call mon_pr::commit, which no longer sends.

## Tests for the gate (written so far)
- vr-git-write tests/work.rs `a_push_through_gh_lands_like_the_helper_push_and_refuses_an_unplain_gh`: the via_gh push carries exactly the given token in GH_TOKEN; malformed tokens refused before git; the helper push gets none.
- (mon_pr_tests and monitor_send_tests: see the to-do list above; not finished.)

## Rule compliance
not written: the task is not finished (BLOCKED). Rows to fill by the next agent: BASE-1..55, COST-1..39, AC-1..AC-3.
