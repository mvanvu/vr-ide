# FIX5-KEY: host-key advice names the server really contacted and gives a command that works
Worktree `/home/rainy/DEV/vr-ide/.worktrees/fix5-sc`, base 82b30c43. Bug, reproduce first; side `be`.

State: DONE (agent 3). Everything of HANDOVER 2 is finished; the final runs are in Commands. Design below is as built; `## Changes` lists what differs from it.

Progress:
- agent 1: rules, review, HOST notes, all of registry.rs, connector.rs, lifecycle.rs, attempt.rs, actions.rs, the S5 part of ssh_dialogs.rs, the save path of ssh_form.rs, flow_err_tests.rs (rig and FIX5 tests) read. Root causes and design below. Stopped by the context guard (COST-16) at 274k: the source files were read whole. The next agent should read only the lines named here.

Line numbers in Root cause and Design are those of 82b30c43.

## Changes
- `crates/vr-remote/src/ssh/master.rs`: `changed_key_file` (the file ssh names for the refused key).
- `crates/vr-ide/src/ssh_conn/`: `attempt.rs`, `connector.rs`, `lifecycle.rs`, `registry.rs`, `secret_store.rs`, `actions.rs`, `model.rs` (doc only).
- `crates/vr-ide/src/commands/ssh_dialogs.rs`, `ssh_form.rs`; `remote/forget.rs` (visibility of `shared_with`); `i18n/ssh/en_dialogs.toml`, `vi_dialogs.toml` (`edited_body` reworded, new `hkc_body_plain`).
- Tests: `flow_err_tests.rs`, `lifecycle_tests.rs`, `attempt_tests.rs`, `ssh_dialogs_tests.rs`, `ssh_form_tests.rs`, `tests/ssh_sources.rs` (four read-only lines on the `KNOWN_HOSTS` allow list). Snapshots: `s5_details_edited_en_80x24`, `s5_details_edited_vi_80x24` only.
- F2 as built: `actions.rs::same_server`. A place kept and not live is matched with `forget::shared_with`; live or without a place as before.
- Old assertions that held the rule O5 changed: `attempt_tests::a_password_typed_after_an_edit_of_the_host_is_not_given` and `an_edit_saved_while_the_keyring_answers_asks_nobody_and_gives_nothing` now want `Edited` (their "nothing is given or stored" checks are untouched).
- `attempt_tests::typed_secret_is_stored_only_after_the_login_succeeded` failed once in three runs: its rig never wrote the entry into the store file, so the new `take_back` deleted the secret, as it must for an entry the file does not list. The test now saves the entry first and waits for the end of the write (`World::save_entry`); 10 repeats pass.
- `docs/remote.md` not changed.

## Root cause (by reading; to be confirmed by the red tests)
- O1: `ConnView::shown()` (registry.rs:151) knows only `live.entry`. A failed or running attempt has its own `Attempt.entry`, which is dropped when the attempt ends (`finish_conn`, :1088), so the row, Details and notices fall back to the edited `v.entry`. `actions.rs::named_entry` (:388) also skips a view that is not live.
- O2: `keygen_command` (ssh_dialogs.rs:458) puts an IPv6 host on port 22 in brackets. ssh stores it plain (`put_host_port` adds `[host]:port` only when the port is not 22). `checked_hint` (:471) then rejects the right hint, because it is not equal to that form, and falls back to the saved host.
- O3: `lifecycle.rs::login_fail` (:465) calls `changed_key_hint(entry, None)`; `Restarter::restart` (connector.rs:170) has `m.names()` but does not hand it over. `changed_key_hint` (attempt.rs:618) also falls back to the saved host when names are missing or not valid: a guess, which may remove a valid key.
- O4: `on_up` (registry.rs:755) ignores the `SaveError::Gone` of `set_secret_flag` after `store.set` succeeded. Same class in the form: `run_save` (ssh_form.rs:951) stores the typed secret after the entry was written, and the entry may be removed by another window while the keyring waits for its unlock.
- O5: `on_secret_question` (:902), `on_keyring` (:988, and the `Newer` arm :1001) and `answer_secret` (:1603) record `NeedsInput { jump: false }` for an edit.
- F1: connector.rs `answer` (:284, `DefaultAuth | WrongSecret`) and `give_secret` (:300, wrong kind) record a plain `NeedsInput`, the same as a code prompt (`NotAsked`, :281). lifecycle.rs:399 can only see `no_secret`.
- F2: `ask_remove` (actions.rs:821) compares host, port and user of the entry also when the place is only kept.

## Design
### O1, registry.rs and actions.rs
- `ConnView.tried: Option<Arc<SavedConnection>>` (None in `new`): the entry the last connect used.
- `shown()`: used entry = `live.entry` when live; else `tried` while `state` is `Busy(_)` or `Failed { .. }`; else none. When it is there and `!same_link(used, &self.entry)`: owned, `name` from `self.entry`, the rest from the used one; else borrow `self.entry`. Keep `edited()` for the live link only (`retry` and `follow_links` use it).
- `connect_with`: set `view.tried = Some(entry)` AFTER the `MAX_SESSIONS` check (:1261): that return leaves the old Failed state, which must keep the old name. Every later exit sets a new state (`fail_view`, `queue`, `Busy`).
- `queue` (:1339): set `tried = None`. The queued connect starts later with the entry saved then, so the row names the edit.
- `place()` calls `fail_view` for a connection that came up but was not placed: `tried` stays the attempt's entry, which is right. Do not reset it in `fail_view`.
- actions.rs `named_entry`: drop `&& v.live.is_some()`, so every registry view uses `shown()`, else `entry_of`. Checked: notices about a test use only `{name}`, or belong to an id the registry does not have.
- `show_section`, ssh_view.rs and welcome_ws.rs already use `shown()`.

### O2 and "no command rather than a wrong one", ssh_dialogs.rs and attempt.rs
- `keygen_command`: `if port == 22` only, no `contains(':')`.
- `checked_hint(hint: &str) -> Option<String>`: the parsed command when it equals the hint, else `None`; no fallback to the saved host. Parsing stays; `'[..]:22'` then gives None by itself.
- `show_details_with`, `HostKeyChanged`: with a command as today; without one only `hkc_body`, no `hkc_fix` line, no command, only [Close] (`command: None`).
- `changed_key_hint(names: Option<&GHost>) -> String`: alias if valid, else (only when no alias is set) hostname with port; missing or not valid names give an empty string. `ssh_form.rs::fail_text` (:823) already handles an empty hint. Callers: attempt.rs:721, lifecycle.rs:465.
- Keep the literal `format!("ssh-keygen …")` lines as they are: `tests/ssh_sources.rs:1065` lists each literal with its count (attempt.rs 3, ssh_dialogs.rs 2 and the `strip_prefix`).
- Existing assertions that hold the old rule and change: ssh_dialogs_tests.rs:536 (`2001:db8::1`, 22 gives `ssh-keygen -R 2001:db8::1`); ssh_dialogs_tests.rs `a_hint_that_is_not_a_checked_command_gives_the_saved_host` (:616, now no command and Close only, rename it); attempt_tests.rs `changed_key_hint_names_the_host_as_ssh_stores_it` (:1503, bad or missing names give "").
- About OpenSSH, from memory, not run: ssh looks a key up under HostKeyAlias as set, else the host name, `[host]:port` only when the port is not 22, and `ssh-keygen -R` takes the same name. The reviewer's probe agrees for IPv6.

### O3 and F1, connector.rs and lifecycle.rs
- Replace `no_secret: Arc<AtomicBool>` on `Restarter` and `LiveConn` (registry.rs:244, :1703, :1720, :1784) by one shared record of the last refused restart, for example `Arc<Mutex<LastStop>>` with `LastStop { why: Unanswered, names: Option<GHost> }`, `Unanswered { Other (default), NoSecret, WrongKind }`.
- `Answers.verdict: Mutex<Option<(LoginStop, Unanswered)>>` so that the stop and its reason are one value (the first one wins; a jump verdict is still replaced by a later prompt of the master itself, connector.rs:267). `set(stop)` records `Other`; `NoSecret` in the last-but-one arm of `give_secret`; `WrongKind` in `answer`'s `DefaultAuth | WrongSecret if !granted` and in `give_secret`'s wrong kind arm. `NotAsked` stays `Other`.
- `restart`: keep `m.names()` of this restart from the `spawned` closure; write the whole `LastStop` in one go before returning the error, in all three error arms that are a login stop (the verdict arm, the `None => Err(e)` arm which carries `HostKeyChanged`, the SSHFP arm). Written whole each time, so nothing of an earlier stop stays; written before the return, so before the stop is published.
- lifecycle.rs `follow_links` (:398): `NeedsInput { jump: false }` with `NoSecret`: `Edited` when `v.edited()`, else `NoSecret(kind)`; with `WrongKind`: `Edited` when `v.edited()`, else stays `NeedsInput`; `Other`: stays.
- `state_of` and `login_fail` take `names: Option<&GHost>` for `changed_key_hint`. `state_of` is called directly in lifecycle_tests.rs:1407 and :1414 (look whether its table has a changed-key row).

### O4, secret_store.rs, registry.rs, ssh_form.rs
- secret_store.rs, beside `retry_pending_deletes`: a fn that deletes the just stored `kind` secret of `id`; when the delete fails (any error) it calls `Store::remove(id, true)`, which adds the id to `pending_delete` also when the entry is gone already; returns whether the secret is gone.
- `on_up` worker: on `Err(SaveError::Gone)` only (not Busy or Refused) call it. The `Storing` channel sends an enum in place of `Option<Secret>`: stored, refused(secret), removed { deleted }. `pump_storing` on removed: no `has_*` flag, nothing held; when not deleted, set the view's `has_*` flag (the notice takes the secret's word from it, ssh_dialogs.rs `note_text`) and push `ConnEvent::Notice(NoticeKind::SecretNotDeleted, id)`, the notice of the existing pending deletes. `pump_storing(view)` then needs `events`; `pump` has it.
- Accepted: when the view is gone before the worker answers (attempt failed and the store was read again) the notice is lost, the pending id is not.
- `run_save` in ssh_form.rs: after `secrets.set` (whatever its answer), when `store.load()` is Ok and does not list `conn.id`, call the same fn and return `NotWritten(SaveError::Gone)` (its text `save_gone` exists). A read, not `set_secret_flag`, so no extra write of the store file.
- In-window Remove needs no change: `remove` keeps the id pending while a store runs.

### O5, registry.rs and i18n
- `Fail::Edited` at :902, :988 and :1603; the unreachable `Newer` arm at :1001 too. The three are reached only by an edit (`Grants` already refused a kind the attempt's own sign-in does not expect). `stops_automation(Edited)` is true like `NeedsInput`.
- Update the doc of `Fail::Edited` (model.rs) to cover a connect as well.
- One reworded body for both cases, no second text (say so to the leader, the review suggested one more text). Proposed `edited_body` in en_dialogs.toml:26:
  "This saved connection was edited, and vr-ide did not sign in with the old details. Choose Connect to use the new details. If they name another host, user or port, any open tabs of the old server close and their unsaved text is kept in the recovery folder."
- vi_dialogs.toml:26 gets the same three changes: drop the words for "after it connected", say "vr-ide did not sign in with the old details" in place of "can no longer sign in", and "any open tabs" in place of "the open tabs". The rest of the line stays.
- flow_err_tests.rs:1948 asserts "was edited after it connected": change it. Snapshots that change: `s5_details_edited_en_80x24`, `s5_details_edited_vi_80x24`; no other is expected.

### F2, actions.rs and remote/forget.rs
- `forget::shared_with` (forget.rs) becomes `pub(crate)`: one word outside the scope list, but the brief asks to reuse it and the file is not closed.
- `ask_remove`: live: as today (`shown()` on both sides). Not live with a kept place (`place_of` is Some): `shared_with(app, place, &install_id)` of that place; name it by the saved connection of the found place (`places.ssh(p).conn`, then that entry's name), else `remote::host`. No place at all: compare with the saved entry (`entry_of`), as before this task, not with `tried`.

### docs/remote.md
- No change expected: the texts it quotes stay. It says Details shows a command; without a known name there is none (rare).

## Failure cases
Files under `crates/vr-ide/src/ssh_conn/` unless named.
- a message names the wrong server; an old value after an edit; edited twice, back, or deleted meanwhile (O1): `test flow_err_tests::a_failed_connect_names_the_server_it_tried`, `every_end_of_an_edited_connect_names_the_server_it_tried`
- a second attempt while the first ends: `test lifecycle_tests::a_connect_that_waits_is_named_by_the_entry_it_will_use`
- a refused start keeps the old name: `test flow_err_tests::a_connect_over_the_limit_keeps_the_name_of_the_server_that_failed`
- a stale reason or names of an earlier stop (O3, F1): `test lifecycle_tests::a_stop_shows_nothing_of_the_stop_before_it`
- a wrong command, first connect and reconnect (O2, O3): `test flow_err_tests::the_removal_command_names_the_key_ssh_refused`, `attempt_tests::changed_key_hint_names_the_host_as_ssh_stores_it`, `ssh_dialogs_tests::keygen_command_quotes_a_port_and_refuses_a_bad_host`, `a_hint_that_is_not_a_checked_command_gives_no_command`
- the refused key is in another file (D-FIX5-15): `test flow_err_tests::a_key_kept_in_another_file_gives_no_removal_command`, vr-remote `master::tests::the_file_of_a_changed_key_is_the_one_ssh_names_before_its_refusal`
- a typed secret of a removed connection (O4), also when its delete fails: `test flow_err_tests::a_typed_secret_of_a_removed_connection_is_not_kept`, `ssh_form_tests::a_secret_of_an_entry_removed_during_the_save_is_not_kept`
- an Edit saved while a connect waits for its secret (O5): `test flow_err_tests::an_edit_during_a_connect_says_so_and_connect_uses_it`
- a reconnect asked for another sign-in (F1): `test flow_err_tests::a_reconnect_refused_for_another_sign_in_says_edited_only_after_an_edit`, `a_reconnect_stopped_by_an_edit_says_so_and_offers_connect`
- Remove of a kept place (F2): `test flow_err_tests::remove_of_a_kept_place_names_who_shares_the_server_it_is_on`; live places: `remove_names_a_shared_server_by_where_the_connections_really_are`
- a wait that never ends: n-a, no new wait: the delete runs on the existing store worker
- crash halfway: n-a, no new gap: a crash between `set` and `delete` leaves what a crash between `set` and the flag leaves today

The fake of ssh's names in `flow_err_tests.rs` answers for the words ssh got, as `ssh -G` does, with an override for HostName and HostKeyAlias.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| entry to name a connection by | capabilities.md, registry.rs | extend `ConnView::shown()` |
| same server and sign-in check | registry.rs | reuse `same_link` |
| pending deletion of a secret | store.rs, secret_store.rs, lifecycle.rs | reuse `Store::remove(id, true)`, `retry_pending_deletes`, `NoticeKind::SecretNotDeleted` |
| places on the same server | remote/forget.rs | reuse `shared_with`, made `pub(crate)` |
| failure state for an edit | model.rs | reuse `Fail::Edited`; no new row state, so no new ui-spec row |

## Out of scope, noticed
- For the leader's ui-spec: S5 has a state without a command (`hkc_body_plain`, only [Close]). `docs/remote.md` still says Details shows the command, which is so in the normal case.
- `on_keyring`, `Ok(None)` of an automatic connect gives `NeedsInput`; the HOST notes say it has no caller outside tests.
- A user's Connect with agent sign-in, edited to Password while it runs and then refused at a password prompt, keeps "server asked for input": true, and it names the tried server after O1.

## Commands
All through `run-heavy.sh`, logs in `qa-artifacts/FIX5-key/`.
- red (`red.log`, before any code): `702 passed; 14 failed`, listed under HANDOVER 2.
- `cargo check -p vr-ide --all-targets --locked` (`check.log`): exit 0, no warning.
- mutations, each red for its reason, files restored with `cp` and `cmp` equal:
  - `mutA.log`: `v.tried = None` removed: `a_connect_that_waits_is_named_by_the_entry_it_will_use` FAILED (left "box.example"); `restart` storing no names: `the_removal_command_names_the_key_ssh_refused` FAILED in its reconnect half
  - `mutB1.log`: `changed_key_file` reading past the refusal: its unit test FAILED (left "/after"); `mutB2.log`: host name used for a bad alias: `the_removal_command_...` and `changed_key_hint_...` FAILED (left "ssh-keygen -R real.example")
- snapshots once (`snap.log`): two files changed, see Changes.
- final, after the last edit (`green3.log`): `cargo test -p vr-ide --lib --locked -- ssh_conn ssh_dialogs ssh_form explorer remote::forget i18n`: `ok. 750 passed; 0 failed; 2 ignored`
- `repeat.log`: `typed_secret_is_stored a_typed_secret_of a_secret_of_an_entry` 10 times: 10 ok
- `remote-lib.log`: `cargo test -p vr-remote --lib --locked`: `ok. 121 passed; 0 failed`
- `sources2.log`: `cargo test -p vr-ide --locked --test ssh_sources`: `ok. 15 passed; 0 failed`
- `guards.log`: `--test remote_guard`: `ok. 36 passed; 0 failed; 1 ignored` in 716 s; no product code changed after it, only `attempt_tests.rs` and `tests/ssh_sources.rs`
- guard: `cargo fmt --all --check` exit 0, `cargo clippy --workspace --all-targets -- -D warnings` (`clippy.log`) exit 0

## Self-review
Read the whole diff once.
- A secret in a log or text: none. `Stored::Refused` carries a `Secret` (zeroed, no `Debug` print of it); notices carry only the kind and the name. `take_back` prints nothing.
- ssh's output shown without cleaning: none new. The command is built only from names that pass the host rules and is checked again by `checked_hint`; the file name ssh gives is compared, never shown or logged.
- A lock across a blocking call: `restart` reads ssh's own lines before it takes the lock of `LastStop`; `follow_links` clones the record and drops the lock; `take_back` runs on the store worker (connect) or the save worker (form), not on the UI thread.
- A stale record of an earlier stop: `LastStop` is written whole on each stop that comes from a login; the early returns give `LoginStop::Other` or `Cancelled`, which read neither field. `tried` is set at each connect and cleared while one waits.
- Reading ssh's own lines when a connect failed (`registry.rs::outcome`): vr-ide's own open file, at most its last tail bytes, the same read the host key question already does there.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: only the files under Changes |
| BASE-2 | pass | D-FIX5-13 and D-FIX5-15, one test each under Failure cases |
| BASE-3 | pass | `red.log`, `mutA.log`, `mutB1.log`, `mutB2.log` |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | every cargo test, check and clippy through run-heavy.sh |
| BASE-6 | pass | `rule-checks.sh comments FIX5-KEY`: no `history`, `names-next-line` or `long-block` line |
| BASE-9 | pass | `changed_key_hint` and `checked_hint` accept checked host names only; Self-review |
| BASE-11 | pass | no stash, checkout, restore, reset or commit run |
| BASE-12 | pass | writes only in the worktree and the team workspace |
| BASE-14 | pass | long runs were background tasks waited for by their notification |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | Progress lines of three agents |
| BASE-20 | pass | `no_secret`, `set_no_secret`: no use left, compiler and clippy clean |
| BASE-21 | pass | the logs hold test output with made-up secrets only |
| BASE-23 | pass | first connect and reconnect, row, notice, Details, Copy Command, Remove, form save: Failure cases |
| BASE-24 | pass | no git index or history command |
| BASE-25 | pass | fmt and clippy exit 0 on the final code, `fmt.log`, `clippy.log` |
| BASE-32 | pass | D-FIX5-4, -6, -12: the tests of the earlier rows in flow_err_tests pass in `green3.log`; D-FIX5-13, -15 as above |
| BASE-38 | pass | rustfmt only on `flow_err_tests.rs`, `attempt_tests.rs`, `tests/ssh_sources.rs` |
| BASE-51 | pass | `*.rs.orig` copies in qa-artifacts/FIX5-key/, `cmp` equal after both mutations |
| BASE-54 | pass | logs only in qa-artifacts/FIX5-key/; the worktree's own target |
| BASE-56 | pass | no option or setting added |
| COST-1 | pass | run-heavy.sh on every heavy command |
| COST-3 | pass | no sleep or polling loop |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads; edits with Edit and Write |
| COST-10 | pass | the brief's set plus remote::forget, i18n, ssh_sources, remote_guard |
| COST-13 | pass | scratch files only in qa-artifacts/FIX5-key/ |
| COST-15 | pass | snapshots generated once; product code unchanged after |
| COST-16 | pass | output to logs, summaries read; agents 1 and 2 handed over at the limit |
| COST-26 | pass | no full suite run |
| COST-31 | pass | Failure cases and Self-review sections |
| USER-21 "tests, texts and notes never name the user's other projects, hosts, key files or accounts" | pass | host.example, real.example, web-prod, /home/user only |
| USER-25 "docs use plain everyday language, short sentences, one line per feature, no internal reasons or decision IDs" | pass | docs not changed; the two dialog texts are plain and carry no ID |
| USER-28 "run the check after the last edit; rerun only the failed and related set" | pass | `green3.log`, `sources2.log`, `clippy.log` ran after the last edit |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17 (no dependency or tool install) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-13 (no untracked file deleted by hand) · BASE-22 (no new external name) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data or container) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no outward system or credential) · BASE-33, BASE-48 (no claim about another system) · BASE-34 (no step blocked) · BASE-35, BASE-45, BASE-52 (leader) · BASE-36, BASE-55 (desktop app, no apps scope or e2e suite) · BASE-37 (found by review, not on the running app) · BASE-39 (no schema) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no client app over a backend) · BASE-46, BASE-49 (no runtime walk or installed program used) · BASE-47 (no computed value, names only: Failure cases) · BASE-50 (not a verifier) · BASE-53 (no value with an expiry) · COST-2 (developer role only) · COST-6, COST-7, COST-19, COST-20, COST-21, COST-24, COST-30, COST-32 (qc or audit) · COST-11, COST-28 (no e2e, no flake) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-17 (no merge of images) · COST-18 (no run failing for the environment) · COST-23 (no run over 30 minutes) · COST-25, COST-39 (no load generator or leftover process) · COST-37, COST-38 (worktree target and commands given by the brief) · USER-13, USER-29 (not in this brief's list)

## Progress of agent 2
- 02:37: notes, rules and named line ranges read; now rig change and red tests.
- 02:39: rig (FakeMaster names from ssh's words, override, own lines) and red tests written in flow_err_tests, lifecycle_tests, ssh_dialogs_tests, ssh_form_tests; red run -> qa-artifacts/FIX5-key/red.log.
- 02:41: red run done (qa-artifacts/FIX5-key/red.log: 702 passed, 14 failed): every new or changed test fails for its own reason, except lifecycle_tests a_connect_that_waits_... (guards the new field, needs a mutation) and the_removal_command_... (test data problem, IPv6 entry refused by the draft check). Now the code, in the order of the design.
- 02:44: code of O1-O5, F1, D-FIX5-15 written; F2 in actions.rs and the callers' tests next.
- 02:45: agent 2 stopped by the context guard (COST-16, 254k). State below replaces the `State` line and `Next step` at the top.

## HANDOVER 2 (history, all of it done by agent 3)

### Done, not compiled
- `vr-remote/src/ssh/master.rs`: `changed_key_file(own) -> Option<PathBuf>` reads ssh's `Offending <type> key in <file>:<line>` before its refusal, with a unit test (sample lines of 10.2p1 as in `tests/master.rs:1246`). It was small, so D-FIX5-15 is built, not left out.
- `connector.rs`: `Unanswered`, `LastStop { why, names }`, `SharedStop`, `Restarter.last`; `Answers.verdict` holds stop and reason together; `names` is None when the refused key is in another file.
- `attempt.rs`: `in_plain_known_hosts(own)`, `changed_key_hint(names)` (empty without a valid name), `fail_of(lang, ended, rejected, names)` without `entry`.
- `lifecycle.rs`: `state_of(.., names)`, `login_fail(.., names)`, `follow_links` uses `last`.
- `registry.rs`: `ConnView.tried`, `shown()`, `queue` clears it, set after the limit check; `Stored` enum, `on_up` and `pump_storing(view, events)`; `Fail::Edited` in the four places; `outcome` drops the names for a key in another file; `LiveConn.last`.
- `secret_store.rs` `take_back`; `ssh_form.rs` `run_save` uses it and answers `NotWritten(Gone)`; `model.rs` doc of `Edited`; `ssh_dialogs.rs` `keygen_command`, `checked_hint(hint) -> Option`, S5 without a command; `forget::shared_with` is `pub(crate)`; `actions.rs::named_entry`.
- New text `hkc_body_plain` (en, vi), used only when no command is shown: `hkc_body` says the key is in `~/.ssh/known_hosts`, which is false for a key in another file. `edited_body` reworded (en, vi).

### Left, in this order
1. `ssh_dialogs.rs`, doc of `show_details` (line ~535) still says a changed key always gets the command. The guard refuses a doc block over 3 changed lines: shorten it, for example "only [Close] when no command is sure to name the refused key".
2. F2, `actions.rs::ask_remove`: replace the `here` / `shared_with` part by this rule. Kept place and not live: `place_of(app, id).filter(not live)`, take `app.places.ssh(p).install_id`, `forget::shared_with(app, p, &install_id)`, name = the entry name of `app.places.ssh(found).conn` (`entry_of`), else `crate::remote::host(app, found)`. Live, or no place: compare as now, but with `here` = `shown()` when live and `entry_of` when there is no place (`named_entry` now also returns the tried entry, so it must not be used for `here` when not live).
3. Tests that still use the old signatures: `attempt_tests.rs::changed_key_hint_names_the_host_as_ssh_stores_it` (~1503: drop `&e`; None and bad names give ""; drop the `v6` saved-host part at the end); `lifecycle_tests.rs::link_states_map_to_connection_states` (two `state_of` calls get `None`). Any other `fail_of` / `no_secret` use: the compiler tells.
4. Unused imports after the change (`Ordering` in lifecycle.rs is removed; look at connector.rs, attempt.rs).
5. Green run of the related set, plus `cargo test -p vr-remote --lib --locked`.
6. Mutations (copy the file first, `cp` back, `cmp`): `v.tried = None` in `queue` removed must turn `lifecycle_tests::a_connect_that_waits_is_named_by_the_entry_it_will_use` red (it passed before the code); `changed_key_hint` returning the host for a bad alias, or `restart` storing `names: None`, must turn `flow_err_tests::the_removal_command_names_the_key_ssh_refused` red (its red run failed on test data: the saved IPv6 host needs brackets, now fixed); `changed_key_file` without `take_while` must turn its unit test red.
7. Snapshots once: expected only `s5_details_edited_en_80x24` and `s5_details_edited_vi_80x24`.
8. `cargo test -p vr-ide --locked --test ssh_sources --test remote_guard`. `ssh_sources.rs:1063` counts the `ssh-keygen` literals (attempt.rs 3, ssh_dialogs.rs 2 and the `strip_prefix`); the literals were not changed.
9. Format only the changed files, guard, then Self-review, Rule compliance (`rule-checks.sh notes-table`), Failure cases updated to the test names below.

### Red run (`qa-artifacts/FIX5-key/red.log`, before any code)
`702 passed; 14 failed; 2 ignored`. Failed for their own reason: flow_err_tests `a_connect_over_the_limit_keeps_the_name_of_the_server_that_failed`, `a_failed_connect_names_the_server_it_tried`, `every_end_of_an_edited_connect_names_the_server_it_tried`, `a_key_kept_in_another_file_gives_no_removal_command`, `a_typed_secret_of_a_removed_connection_is_not_kept`, `an_edit_during_a_connect_says_so_and_connect_uses_it`, `a_reconnect_refused_for_another_sign_in_says_edited_only_after_an_edit`, `a_reconnect_stopped_by_an_edit_says_so_and_offers_connect`, `remove_of_a_kept_place_names_who_shares_the_server_it_is_on`; lifecycle_tests `a_stop_shows_nothing_of_the_stop_before_it`; ssh_dialogs_tests `a_hint_that_is_not_a_checked_command_gives_no_command`, `keygen_command_quotes_a_port_and_refuses_a_bad_host`; ssh_form_tests `a_secret_of_an_entry_removed_during_the_save_is_not_kept`. The 14th is `the_removal_command_...` (test data, see 6).

### For the report
- With `$HOME` different from the account's home folder ssh uses the account's, so no command is shown: the safe side.
- When the pending list itself cannot be written, the notice still says "deleted at the next start": same limit as Remove today.
- Nothing is left running. No mutation or debug line stands in the tree.
- agent 3: notes read; steps 1-3 of HANDOVER 2 now.
- agent 3: steps 1-4 done (F2 = actions.rs::same_server), cargo check clean; now the related run (green1.log).
- agent 3: related run 713 passed, 3 failed: two attempt_tests held the old rule of O5 (NeedsInput, now Edited, changed), one is the expected snapshot. Now mutations; originals are qa-artifacts/FIX5-key/*.rs.orig (cp back, cmp).
- agent 3: mutation A run and undone; mutation B (attempt.rs alias fallback, master.rs take_while) running.
- agent 3: mutations A and B red for their reason, files restored and compared equal. Now fmt, snapshots once, final runs (green2, remote-lib, guards, clippy .log).
- agent 3: green2 749 passed, 1 failed (typed_secret_is_stored_...): its rig never wrote the entry to the store file, so take_back rightly deletes; test fixed (save_entry). ssh_sources: KNOWN_HOSTS allow list needs the new read-only lines. remote_guard, vr-remote lib, clippy green.
- agent 3: final runs green, notes complete, DONE.
- red seen (qp1-red1.log, qp1-red2.log), code written (master.rs NamesReader, registry.rs on_up), docs line added; final runs qp1-*.log.
- N1 fixed: `crates/vr-remote/src/ssh/master.rs`, `NamesReader`: the `hostname` of `ssh -G` is read in lower case. Lowered where it is read, not in `changed_key_hint`, because ssh's prompts use the lower-case name too: before, the password prompt and the unknown-key question of an upper-case IPv6 host did not match vr-ide's own name for it. HostKeyAlias is left as `ssh -G` prints it, which is lower case already.
- N2 fixed: `registry.rs::on_up`: after a write with no sure answer (`Timeout`, `Other`) the store file is read; an entry it no longer lists gives `take_back` and `Stored::Removed`, as in the form. An entry still listed is held for this run as before.
- Docs: one sentence after the command in `docs/remote.md`.
- Tests: `master::tests::a_host_name_is_read_in_lower_case_as_ssh_uses_it` (new); `attempt_tests::changed_key_hint_names_the_host_as_ssh_stores_it` and `flow_err_tests::a_typed_secret_of_a_removed_connection_is_not_kept` extended; `attempt_tests::secret_the_keyring_refused_is_held_reused_and_dropped_on_rejection` also runs with `Timeout` and a listed entry (guards against taking back too much; green before and after).
- Red before the code: `qp1-red1.log` (left "2001:DB8::1"), `qp1-red2.log` (command with "2001:DB8::1"; no delete of the late secret).
- Final, after the last edit: `qp1-lib.log` `438 passed; 0 failed; 2 ignored` (ssh_conn, ssh_dialogs); `qp1-sources.log` `15 passed`; `qp1-remote.log` vr-remote lib `122 passed` and `--test master` `45 passed` (the changed reader's own tests); fmt and clippy exit 0 (`qp1-clippy.log`). remote_guard not run again (final gate).
- Limit: a late write that lands after the delete would stay; the form has the same limit.
- Rule table: no status changes; the evidence for this round is above. Nothing left running.
