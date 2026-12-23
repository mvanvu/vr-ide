# FIX5-HOST: a live SSH place names the server it is connected to
Worktree `/home/rainy/DEV/vr-ide/.worktrees/fix5-sc`, base 20cd3fa0. Bug, reproduce first; side `be`.

State: DONE. Nothing committed; nothing left running.

Progress:
- 01:35 rules, review points, decisions, code and its readers read; failure cases and design written.
- 2nd agent: drafts put into flow_err_tests.rs, the two missing-secret tests written; red run on the base code: 6 failed (red.log). Design built; mutation proof 4 failed (mutation.log); snapshots generated once; final run green.

## Root cause
1. A live connection has two entries: `ConnView.entry` (takes every edit at once) and `LiveConn.entry` (what it connected with). `follow_links` calls `state_of(&v.entry, ..)`, and `details`, `notice` and `show_section` in actions.rs read `v.entry`. So a stop of the old link is described with the edited host.
2. `connector.rs` `give_secret` records `LoginStop::NeedsInput { jump: false }` for a missing stored secret, the same value as for a one-time-code prompt. The difference is lost before lifecycle.rs sees it.

## Design (built; differences under Changes)
- registry.rs, on `ConnView`: `pub fn shown(&self) -> Cow<'_, SavedConnection>`. While `live` is set and `!same_link(&live.entry, &self.entry)`: `SavedConnection { name: self.entry.name.clone(), ..live.entry.clone() }`. Otherwise `Borrowed(&self.entry)`, because the `has_*` flags of `live.entry` go stale when a typed secret is stored after the connect. `same_link` compares user, host, port (`Target::as_str` holds the port) and sign-in.
- lifecycle.rs `follow_links`: pass `&v.shown()` to `state_of`. This gives the right hint, port and `Rejected` class.
- actions.rs: a new fn (for example `named_entry(app, id)`): the registry view's `shown()` while it is live, else `entry_of`. Use it in `notice` and `details`. Do not change `entry_of` itself: `ask_remove` and `remove` need the saved entry's `has_password` / `has_passphrase`.
- actions.rs `show_section`: user and host of `SshConn` from `v.shown()`.
- actions.rs `ask_remove`, `shared_with`: compare the `shown()` entries on both sides (host, port, user). The text says whose helper and copies stay, and the clean-up works on the server really connected.
- ui/ssh_view.rs `ssh_left` (:216-218, the SSH tab's status row) and commands/welcome_ws.rs `ssh_entries` (:347, takes the port from `v.entry`): use `v.shown()`. The Welcome one is needed, or the old host would show with the new port.
- Missing secret: vr-remote's `LoginStop` must not change, so the reason travels beside it. An `Arc<AtomicBool>` (`no_secret`) is made in `registry::place`, held by both `LiveConn` and `Restarter`. `restart()` clears it at its start. `give_secret` sets it in its `Ok(None) | Mismatch | Newer | Absent` arm, under the verdict lock and only when that call is the one that sets the verdict (the first verdict wins, so a code prompt asked first keeps its text). It is set before the refusal is sent.
- model.rs: `Fail::NoSecret(SecretKind)`. In `follow_links`, for `NeedsInput { jump: false }` with the flag set: `Edited` when `!same_link`, else `NoSecret(kind)`, where the kind comes from the live entry's sign-in (`registry::expected_kind`, make it `pub(super)`). Without the flag `NeedsInput` stays, also on an edited entry: the brief says a true one-time-code prompt keeps its text. This narrows today's `Edited`, which covers every `NeedsInput { jump: false }` of an edited entry.
- `plan`: as `Edited`, `p(Some(Connect), Connect, Connect, true)`. Connect asks for the secret (`registry::retry` always rebuilds after a login stop; a user attempt with `Ok(None)` sends `AskSecret`), also for a deleted entry, whose view stays while it is live.
- `status_forms`: long + Connect, short + Connect, short alone. The panel is 19 cells wide at 80x24 with an indent of 2, so the short text must fit 17 cells.
- Other `match`es to extend: actions.rs `own_detail` and `state_changed` (no own notice, as `NeedsInput` and `Edited`), ssh_form.rs `fail_text`, ssh_dialogs.rs `show_details_with` and `mismatch_word` (must give the secret's word for `NoSecret` too).
- On-screen texts (proposal), en then vi:
  - `row_no_secret` (explorer): `no saved {secret}` / `chưa lưu {secret}`
  - `row_no_secret_short` (explorer): `needs {secret}` / `cần {secret}`
  - `st_no_secret` (form): `no saved {secret}` / `chưa lưu {secret}`
  - `no_secret_body` (dialogs): `vr-ide has no saved {secret} to sign in to {host} again. Choose Connect to enter it.` / `vr-ide không có {secret} đã lưu để đăng nhập lại vào {host}. Chọn Kết nối để nhập.`
- docs/remote.md, "Problems", after the `connection edited` lines (:63): one plain line on `no saved password · Connect`.

## Deviations to report
- connector.rs and registry.rs are not in the brief's scope list. The missing-secret reason cannot reach lifecycle.rs without them, because vr-remote is closed.
- ui/ssh_view.rs and commands/welcome_ws.rs: one expression each; both are lines that name the server.

## Failure cases
In `ssh_conn/flow_err_tests.rs` unless named.
- edited twice, port only, edited back, name only, deleted while live, edited after the stop, non-default port, and the next Connect names the edit: `test a_changed_host_key_after_an_edit_names_and_copies_the_connected_server`
- refused key, unknown key, `offline`, one-time code, sign-in edited to another kind: `test every_stop_of_an_edited_connection_names_the_connected_server`
- explorer row, SSH tab status row, Welcome line while up and edited: `test a_live_connection_shows_its_own_server_until_the_next_connect`
- two places on one host, one edited away, a third edited onto it: `test remove_names_a_shared_server_by_where_the_connections_really_are`
- keyring item gone, edited back after a secret was saved for the edit, deleted, a passphrase: `test a_reconnect_without_a_stored_secret_says_so_and_connect_asks_for_it`
- a code prompt before the password prompt keeps the prompt's reason: `test lifecycle::tests::only_a_missing_secret_is_reported_as_missing`
- answers out of order, sign-out, app in the background: n-a, no request or account here
- crash halfway, another writer: n-a, nothing is written

## Other test changes
- `a_reconnect_stopped_by_an_edit_says_so_and_offers_connect`: drop its "none" case (:1581), which moves to the new missing-secret test; its doc's last sentence goes with it. Its password prompts are missing secrets, so "host" and "sign-in" must still give `Edited`.
- Add `NoSecret(Password)` and `NoSecret(Passphrase)` at the end of `s1_i_error_states` (explorer_tests.rs :3931), the `s5_details_*` list (ssh_dialogs_tests.rs :1345), `a_details_body_is_never_its_title_reason_again` (:1385) and `every_failure_has_a_fixed_text` (ssh_form_tests.rs :766).
- Expected snapshots: 4 changed `s1i_host_key_check_failed`, 4 new `s1i_no_secret_passphrase`, 4 new `s5_details_no_secret_*`. Generate once, after the code is final.

## Test rig facts
- `World` in flow_err_tests.rs: `connect`, `connect_held`, `drop_link`, `agree`, `choose(n)`, `menu(action)`, `rig.ask(class, tag)`, `rig.end_next(Err(MasterExit::..))`, `status_line`, `told(text)`, `confirm()`.
- `FakeMaster::names` always answers host.example port 22, so the changed-key hint of a user attempt always names host.example. The drafts check the edited name after Connect through the `Rejected` notice instead.
- The store file is looked at once per second; `registry.set_entries` applies an edit at once.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| same server and sign-in check | registry.rs | reuse `registry::same_link` |
| changed-key command | attempt.rs, ssh_dialogs.rs | reuse `changed_key_hint`, `checked_hint` with the shown entry |
| secret's word in a text | ssh_dialogs.rs, ssh_form.rs | reuse `secret_word`, extend `mismatch_word` |
| entry an attempt contacts | actions.rs `asked_entry` | does not fit: attempts only, not a live link |

## Readers
Every reader of a saved entry's host, port, user or sign-in, by search (non-test code):
| Place | State |
|---|---|
| lifecycle.rs `state_of`, `login_fail` | fixed |
| actions.rs `notice`, `details`, `show_section`, `ask_remove` | fixed |
| ui/ssh_view.rs `ssh_left`; welcome_ws.rs `ssh_entries` | fixed |
| ui/explorer.rs :433, welcome_ws.rs `detail` | follow `SshConn`, right once `show_section` is |
| commands/terminal.rs `ssh_conn`; ui/tabs.rs; remote/lifecycle.rs `saved_name` | not affected: the name only |
| remote/forget.rs `cleanup` | already right: uses the place's own server |
| actions.rs `asked_entry`; registry.rs attempts and tests | already right: the attempt's own entry |
| connector.rs | already right: the live entry |

## Out of scope, noticed
- registry.rs `on_keyring`: an Edit saved while a user's Connect waits for the keyring ends as `NeedsInput`, so the row also says "server asked for input". The `Ok(None)` arm of an automatic connect does the same but has no caller outside tests.
- A connect that failed and is not live keeps its state after an edit, so its Details body names the edited host while the hint names the old one (by reading only, not reproduced).
- A reconnect's changed-key hint passes no `ssh -G` names (`changed_key_hint(entry, None)`), so a `HostName` or `HostKeyAlias` from ~/.ssh/config is not used there.
- `02_ui-spec-ssh2.md` state table needs a row for `no saved password / passphrase · Connect` (leader).

## Changes
Edit method: one unified diff per file through `git apply`; `sed` or `perl` for one-line changes on a single file. The Edit tool was used only for these notes, although the brief asks for it (COST-8 allows `git apply`).

| File | Change |
|---|---|
| `ssh_conn/registry.rs` | `ConnView::shown()`: while up and edited, the live entry under the saved name; else the entry. `ConnView::edited()` (also used by `retry`). `LiveConn.no_secret`. `expected_kind` is `pub(super)`, `same_link` private again. |
| `ssh_conn/connector.rs` | `Answers::set_no_secret` sets the verdict `NeedsInput` and its reason under the verdict lock, only as the first verdict. `restart` hands the reason to `Restarter.no_secret` together with the verdict. `give_secret` uses `registry::expected_kind` in place of its own copy. |
| `ssh_conn/lifecycle.rs` | `follow_links` describes the link with `v.shown()`. A login stop with `no_secret` set shows `Edited` when edited, else `NoSecret(kind)`. A real prompt stays `NeedsInput`, also after an edit. |
| `ssh_conn/actions.rs` | `named_entry` for `notice` and `details`; `show_section` and the shared-server check of `ask_remove` use `shown()`. |
| `ssh_conn/model.rs` | `Fail::NoSecret(SecretKind)`. |
| `ui/ssh_view.rs`, `commands/welcome_ws.rs` | SSH tab status row and Welcome port from `shown()`. |
| `commands/explorer_ssh.rs`, `ssh_form.rs`, `ssh_dialogs.rs` | the new state's row (`· Connect`), reason and Details body; `mismatch_word` is now `failed_secret`. |
| `i18n/ssh/{en,vi}_{explorer,form,dialogs}.toml` | the four texts of the design, as proposed. |
| `docs/remote.md` | one line in Problems. |

Differences from the design:
- The reason is not cleared at the start of a restart and set by the answer thread. It is kept with that restart's own answers and handed over when the restart stops. A keyring answer that comes late from an earlier restart cannot mark a later one.
- The drafts edited only the registry; the window reads the store file again within a second of a connect and took those edits back. `World::edit` and `World::delete` of the tests now write the store and read it, as an edit from another window.

Tests added: 5 in `flow_err_tests.rs`, 1 in `lifecycle_tests.rs` (names under Failure cases); `NoSecret` rows in `explorer_tests.rs`, `ssh_dialogs_tests.rs`, `ssh_form_tests.rs`. The "none" case of `a_reconnect_stopped_by_an_edit_says_so_and_offers_connect` moved to the new missing-secret test.

Snapshots (generated once): 4 changed `s1i_host_key_check_failed` (a 4th row), 4 new `s1i_no_secret_passphrase`, 4 new `s5_details_no_secret_*`.

## New states
`NoSecret`, shown on a live place whose reconnect stopped:
- Connect: rebuilds in the same place and asks for the secret (test `a_reconnect_without_a_stored_secret_says_so_and_connect_asks_for_it`).
- Edit while it shows: turns into `connection edited`; by reading, `follow_links` decides it again on every pass.
- Disconnect, Remove, quit: as every other stopped place; no code depends on the reason.

## Commands
Full logs in `qa-artifacts/FIX5-host/`.

Red on the unchanged code (`red.log`), `cargo test -p vr-ide --lib -- ssh_conn::flow_err ssh_conn::lifecycle::tests::only_a_missing`: 21 passed, 6 failed:
- `a_live_connection_shows_its_own_server_until_the_next_connect`: row `other@moved.example`, want `user@host.example`
- `every_stop_of_an_edited_connection_names_the_connected_server`: the same row
- `remove_names_a_shared_server_by_where_the_connections_really_are`: the shared server is not named
- `a_reconnect_without_a_stored_secret_says_so_and_connect_asks_for_it`: `server asked for inputDetails`, want `no saved passwordConnect`
- `only_a_missing_secret_is_reported_as_missing`: `server asked for input`, want `no saved password`
- `a_changed_host_key_after_an_edit_names_and_copies_the_connected_server`: failed only at its last step, because the store read had undone the draft's edit. Not a proof; replaced by the mutation below.

Red by mutation, after the tests wrote their edits to the store (`mutation.log`): `shown()` made to return the saved entry; 71 passed, 4 failed. The changed-key test: `left: "ssh-keygen -R moved.example"`, `right: "ssh-keygen -R host.example"`; the other three defect-1 tests failed too. `registry.rs` restored with `cp`, `cmp` identical, copy deleted.

Final code, all after the last edit:
```
fmt exit 0
clippy exit 0
Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.45s
sources exit 0
test result: ok. 36 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 735.87s
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.31s
related exit 0
test result: ok. 892 passed; 0 failed; 3 ignored; 0 measured; 1372 filtered out; finished in 41.29s
[exited with code 0]
```
`cargo test -p vr-ide --lib -- ssh_ explorer remote_lifecycle i18n welcome`
`cargo test -p vr-ide --test ssh_sources --test remote_guard`
guard: `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`

Not run: `ssh_e2e.rs` and the vr-remote e2e tests (need /usr/sbin/sshd; CI runs them).

## Self-review
- Correctness: ok. Every reader in the Readers table uses `shown()` or is covered by its reason there. During an attempt nothing is live, so the edited entry is named.
- Edge cases: fixed one. The first version shared the flag with the answer thread, so a late keyring answer could mark a later restart (see Changes).
- Contracts: ok. vr-remote's `LoginStop` is unchanged.
- Errors: ok. A locked keyring stays `keyring locked`; a wrong secret stays `password rejected`.
- Tests: fixed one, the drafts' edits that the store read took back. They assert on-screen text, not internals.
- Maintainability: ok. One rule for the name (`shown`) and one for edited (`edited`); the copy of `expected_kind` in connector.rs is gone.
- Performance: ok. `shown()` compares two small entries per connection and pass.
- Security: ok. The warning and the copied `ssh-keygen -R` name the server that was contacted (SEC-S2-18); no secret is logged or put in a text.

## Notes for the leader
- commands/explorer_ssh.rs, ssh_form.rs, ssh_dialogs.rs and docs/remote.md are changed too: they hold the texts of every failure.
- `on_keyring` is not fixed. Its true reason is an edit, not a missing secret, so `no saved password` would be wrong there, and `edited_body` says "after it connected", which is not so. It needs its own text.
- At 80x24 the row reads `needs password` without the word Connect; a click on the row and Enter still connect.
- capabilities.md is outside the folders this task may write. Proposed line: `ConnView::shown()` (ssh_conn/registry.rs) gives the entry to name a connection by; use it instead of `v.entry` for every user-visible host, port, user or sign-in.
- `remote_guard` (added by me from the related-tests list) took 736 s in this debug build; leave it out of quick re-checks.
- Not verified on a real server: the flows run on the fake masters of the test rig.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: the files in Changes, their tests and snapshots |
| BASE-2 | pass | D-FIX5-12 parts 1 and 2: Failure cases tests; vr-remote not changed |
| BASE-3 | pass | red.log and mutation.log, see Commands |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | every cargo build, test and clippy through run-heavy.sh |
| BASE-6 | pass | `rule-checks.sh comments` on the changed files: no history or name-first comment |
| BASE-9 | pass | names pass `sanitize` in ssh_dialogs.rs as before; no secret in a text or log |
| BASE-11 | pass | no stash, checkout, restore or reset run |
| BASE-12 | pass | writes only in the worktree and the team workspace |
| BASE-13 | pass | removed only two `.snap.new` files of my own run, my scratch diffs and the used-up draft file |
| BASE-14 | pass | long runs were background tasks waited for by their notification |
| BASE-15 | pass | no process stopped by name |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | Progress lines |
| BASE-20 | pass | `mismatch_word`, `same_link`: every use searched before the rename and the narrower visibility |
| BASE-23 | pass | row, tab, Welcome, Details, notice, Copy Command, Remove: one test each, see Failure cases |
| BASE-24 | pass | no git index or history command |
| BASE-25 | pass | both guard parts exit 0 on the final code, see Commands |
| BASE-32 | pass | D-FIX5-6: `reconnect_on_an_edited_connection_goes_back_to_the_server_that_dropped` passes; D-FIX5-12 as above |
| BASE-38 | pass | rustfmt only on the changed .rs files |
| BASE-47 | pass | Readers table, every row fixed or reasoned |
| BASE-51 | pass | registry.rs copied, restored with `cp`, `cmp` identical, copy deleted |
| BASE-54 | pass | logs only in qa-artifacts/FIX5-host/; the worktree's own target |
| BASE-56 | pass | no option or setting added; one new failure state, asked for by D-FIX5-12 |
| COST-1 | pass | run-heavy.sh on every heavy command |
| COST-3 | pass | no sleep or polling loop |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads; edit methods named under Changes |
| COST-10 | pass | `rule-checks.sh related-tests` run; the vr-ide lib set, ssh_sources and remote_guard ran, the e2e files need sshd |
| COST-13 | pass | scratch files only in qa-artifacts/FIX5-host/ |
| COST-15 | pass | snapshots generated once, after the behaviour was final; only a doc comment changed later |
| COST-16 | pass | output to logs, summaries read |
| COST-26 | pass | only the related set the brief names plus remote_guard |
| COST-31 | pass | Failure cases and Self-review sections |
| USER-13 "vr-ide code makes every decision it can" | pass | the reason of a stop is decided in lifecycle.rs from recorded facts |
| USER-21 "no names of the user's other projects, hosts or accounts" | pass | tests and docs use host.example, moved.example, web-prod only |
| USER-25 "user docs plain and short" | pass | docs/remote.md: one short item; texts in Design |
| USER-28 "check after the last edit" | pass | clippy, fmt and the tests ran after the last edit |
| USER-29 "no sleep-and-tail polls" | pass | background tasks, notification only |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17 (no dependency or tool install) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-18 (no agent started) · BASE-21, BASE-41 (no secret or credential in output) · BASE-22 (no new external name) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data or container) · BASE-28 (no third-party code) · BASE-29, BASE-40 (no outward system) · BASE-33, BASE-48 (no claim about another system) · BASE-34 (no step blocked by permission) · BASE-35, BASE-45, BASE-52 (leader) · BASE-36, BASE-55 (desktop app, no apps scope or e2e suite) · BASE-37 (found by reading in review, not on the running app) · BASE-39 (no schema) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no client app over a backend) · BASE-46, BASE-49 (no runtime walk or installed program used) · BASE-50 (not a verifier) · BASE-53 (no stored value) · COST-2 (developer role only) · COST-6, COST-7, COST-19, COST-20, COST-21, COST-24, COST-30, COST-32 (qc or audit) · COST-11, COST-28 (no e2e, no flake) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-17 (no merge of images) · COST-18 (no run failing for the environment) · COST-23 (no run planned over 30 minutes; the longest, remote_guard, took 12) · COST-25, COST-39 (no load generator or leftover process) · COST-37, COST-38 (worktree target and commands given by the brief)
