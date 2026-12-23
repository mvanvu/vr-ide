# FIX5-SC SSH reconnect asks first (AC-5), process count (AC-8)

Worktree: `.worktrees/fix5-sc`. Logs, copies: `$TEAM_WS/qa-artifacts/FIX5-sc/` (round 1: `r1/`).

## State: DONE (round 1 verified, quick pass 1 written and verified); nothing is left
Round 1 is commit faa3d402. Quick pass 1 is uncommitted in the worktree.

## Files changed
Commit 362925b0:
- crates/vr-remote/src/supervisor.rs, tests/reconnect.rs
- crates/vr-ide/src: remote/lifecycle.rs, remote/mod.rs, commands/dialog.rs, commands/ssh_dialogs.rs, commands/explorer.rs, ssh_conn/{lifecycle,registry,model,askpass,actions}.rs, places.rs, i18n (en, vi)
- docs/remote.md; tests: remote_lifecycle_tests.rs, ssh_conn/flow_err_tests.rs, ssh_conn/lifecycle_tests.rs

Commit faa3d402 (part 2 and round 1):
- product: remote/lifecycle.rs, remote/mod.rs, app.rs (`mouse_held`), event_loop.rs, place_jobs.rs (`held`); comments only: ssh_conn/registry.rs, commands/explorer_ssh.rs; docs/remote.md
- tests: media_reconnect_tests.rs, remote_lifecycle_tests.rs, remote_terminal_tests.rs, ssh_conn/{flow_err,flow_tab,lifecycle}_tests.rs, two `s5_details_offline` snapshots, vr-ide/tests/ssh_e2e.rs, vr-remote/tests/{e2e_drop,e2e_install,reconnect}.rs
- test harness: vr-remote/src/testkit.rs (`ServerHandle::cut_answers`)
- `dist` in the worktree is a link to the main tree's `dist`; not part of the task.

## How it works
- vr-remote: a drop leaves the link `Stalled` until `Supervisor::retry()`. One yes starts one cycle; answers queued during a cycle are dropped. `retry()` also works after `Failed(GaveUp | Connect | Login)`.
- `Stalled` always means down: the session kills its transport before it reports it, and a silence shorter than `stall_after` changes no state. So a short silence shows nothing and asks nothing, and the status row says "disconnected" (it said "not responding").
- vr-ide: on `Stalled` the notice says the connection is lost, the Explorer section goes offline and `Life::ask` is set. `lifecycle::tick` opens the question [Reconnect, Not now], Not now preselected, 500 ms guard, when no dialog, form, menu, picker or palette is open and nothing was typed or clicked and no mouse button was held for 1 s (`QUIET`). One question at a time.
- Reconnect runs one cycle of the own link of the place (`retry_place`), never a new connect (round 1). Not now and Esc run nothing; the row shows `offline · Retry`, and Retry asks nothing more.
- The question closes when its place goes away, comes up or already reconnects. If another dialog replaces it, it is asked again later.

## Where the code differs from the first design
- No repair pass for `Connected, Stalled, Reconnected`: a `Reconnected` event is ignored while the link is `Stalled`, so the later drop keeps its own report. The pass over places with `ask && !down` stays for a link that dropped before its events were subscribed.
- `link_given_up` became `link_up` (`Connected` only): a section is live only while the link is up.
- The draft test "a second yes to one drop" was replaced by a deterministic unit test, `supervisor_runs_one_cycle_for_two_answers_to_one_drop`: the draft also passed without the rule.
- Answers of place jobs (a failed save's notice) are held while any dialog is open, so they come after the question is answered. That is existing behaviour of `place_jobs::drain`.

## Commands run
Final run, on the code of quick pass 1 (logs in `qp1/`):
- `cargo fmt --all --check`: exit 0. `cargo clippy --workspace --all-targets -- -D warnings`: exit 0 (`clippy.log`); it compiles `ssh_e2e`, `e2e_drop` and `e2e_install`, which did not run here (no sshd, CI runs them).
- `cargo test -p vr-ide --lib -- remote ssh_ media_reconnect explorer place_ i18n terminal_` (`lib.log`): `ok. 1283 passed; 0 failed; 3 ignored`.
- `cargo test -p vr-remote --lib --test reconnect` (`v-remote.log`): `ok. 120 passed; 0 failed`, `ok. 28 passed; 0 failed`.
- `cargo test -p vr-ide --test ssh_sources --test remote_guard` (`v-int.log`): remote_guard `ok. 36 passed; 0 failed; 1 ignored; finished in 740.29s`; ssh_sources `ok. 15 passed; 0 failed`.
- The same four commands were green on faa3d402 before the quick pass (`r1/v-remote.log`, `r1/v-int.log`, `r1/clippy.log`, `r1/fmt.log`).
- `rule-checks.sh comments` finds no task base for this task, so it reads uncommitted changes only: quick pass 1 gives 8 lines, all `[other]` (doc comments and one test comment, at most 3 lines, no history). The comments of the two commits were read by hand in `git diff edc4a0e0..HEAD`.
- `rule-checks.sh related-tests` has the same limit. A search of the test folders for the names of the changed files gave `ssh_sources.rs` and `remote_guard.rs`, both run.

Earlier runs:
- Red before the supervisor change (`red-sup.log`): 3 unit tests and 2 tests of reconnect.rs failed as expected (for example launches 1 instead of 0).
- `cargo test -p vr-remote --lib --test reconnect` (`t2r.log`): 120 passed; 28 passed; 0 failed.
- `cargo test -p vr-ide --lib -- remote_lifecycle_tests ssh_conn:: remote_terminal media_reconnect remote_connect remote_forget ssh_dialogs explorer place_ i18n` (`t1.log`): 853 passed, 46 failed. 45 are old tests (next section); 1 was a new test with a wrong wait, corrected since.
- New tests alone (`t4.log`): 8 passed, 1 failed: `a_drop_asks_once_and_not_now_leaves_everything_for_retry` read the file before the held save landed. The wait was corrected; it passes now (`t5.log`: 9 passed, 0 failed).

## Mutation run
The app tests were written after the app code, so they are proven red by mutation. Logs: `t5.log` (green), `mutA.log`, `mutB.log`.
- A: no quiet or modal check, `hold_question` forgets, `close_stale_question` off, no `ask` for an early drop, `Stalled => false` in `registry::retry`, no drain of queued answers. Expected red: keys_typed_for..., the_question_waits_for..., the_question_goes_away..., a_question_that..., a_link_that_dropped..., a_retry_after_a_drop..., supervisor_runs_one_cycle...
- B: the drop starts the reconnect by itself. Expected red: a_drop_asks_once..., a_drop_shows_as_disconnected..., two_dropped_places...
- Result: restored (cmp of all three files is clean). Green: 9 passed. A: exactly the 7 expected tests red. B: the 3 expected tests red, and 5 more that also need the drop to wait.

- Round 1, red before the fix (`r1-red.log`): `the_question_waits_for_the_end_of_a_mouse_drag` ("the button is held"), `remote_lifecycle_busy_counts_place_jobs` ("the answer waits for the dialog"), `reconnect_on_an_edited_connection_goes_back_to_the_server_that_dropped` ("host: the tab stays", 0 tabs instead of 1).
- Round 1, green (`r1-lib.log`, 00:44): `cargo test -p vr-ide --lib -- remote ssh_ media_reconnect explorer place_ i18n terminal_ reload_ status_bar pointer divider media_tests event_loop window_frontend`: 1425 passed; 0 failed; 3 ignored.
- Round 1, the three tests that were green at their first run, each red by a mutation (`r1/mut-C.log`, `r1/mut-D.log`; files restored with `cp`, `cmp` clean):
  - no `set_ask(app, id, false)` on `Reconnected`: red `a_drop_seen_together_with_its_reconnect_leaves_nothing_to_ask`.
  - no `mouse_held = None` on the loss of the focus: red `the_question_waits_for_the_end_of_a_mouse_drag` ("focus lost").
  - no arm for a `Reconnected` while `Stalled`: red `a_drop_during_the_reconnect_is_asked_about_again` (timed out waiting for the second question).
- Quick pass 1: `a_reconnect_stopped_by_an_edit_says_so_and_offers_connect` was red before the change (`qp1/red.log`), but its edit was then lost to a reload of the store file, so that red proves little. The test now edits through the store. Red again with the `Fail::Edited` line of `ssh_conn/lifecycle.rs` taken out (`qp1/mut.log`: the row reads "server asked for input"), green with it.

## Part 2: existing tests adapted
Read from the diff and checked one by one; no test lost its old point. Every one drops the link, checks that nothing started, gives the user's yes, then proves what it proved before.
| File | What changed |
|---|---|
| media_reconnect_tests.rs | `Way::Alone` is now `Way::Agree`: the link must be `Stalled`, then `retry_place`. All checks after the reconnect are the same. |
| remote_lifecycle_tests.rs | `agree` waits for the question and answers Reconnect. `drop_shows_only_in_own_tabs` now wants the dropped section offline and the other one live (it wanted both live), as the commit made it. |
| remote_terminal_tests.rs | `sup.retry()` before the wait for the link. |
| flow_err_tests.rs | `agree` also checks 0 launches and 0 ssh starts before the yes. Two tests lost "automatic" in their names. |
| flow_tab_tests.rs | The give-up helper answers the question and waits for `GaveUp` of the link itself, because the row is offline from the drop on. One test uses this helper instead of its own copy. |
| lifecycle_tests.rs | `drop_and_agree` checks 0 ssh starts before the yes; `until_stopped` looks at the link first, for the same reason. The state table maps `Stalled` to offline. |
| ssh_e2e.rs, e2e_drop.rs, e2e_install.rs | Wait for the drop, then the yes. `ssh_e2e` also checks that no new ssh master exists before it. Read with care, not run here: this machine has no sshd, CI runs them. |

- The two i18n failures came from a new test that named its texts by a variable; the scanner accepts literal keys only. The test now uses literals.
- The `s5_details_offline` snapshots (en, vi) show the new `b_offline` text of the commit. The vi one was read against the commit's text and accepted; no `.snap.new` is left.
- Product line added in part 2: a `Reconnected` event clears `ask`, for a drop and its reconnect that reach the window in one pass (test `a_drop_seen_together_with_its_reconnect_leaves_nothing_to_ask`).
- AC-8: test flow_tab_tests.rs::a_closed_tab_ends_its_shell_and_opening_again_reuses_the_connection. The closed tab's shell process is alive before and gone after; one connect, one master, one login, one helper are counted before and after a second tab opens. It counts the fake ssh masters and in-process helpers of the test; the shells are real processes. Counting real ssh processes is left to qc or `ssh_e2e`.

## Fix round 1
| Finding | Answer |
|---|---|
| major lifecycle.rs:473 | fixed: `answer_reconnect` always runs the cycle of the place's own link. An edit counts with the row's Retry or the next connect. Test for an edited host, an edited sign-in and a deleted entry: same place and target, no second connect planned, tab, unsaved text and terminal tab stay, the lost save lands. docs/remote.md says so. |
| minor 1, question during a drag | fixed: `App::mouse_held` follows the button. The question waits until the button was up for 1 s. A lost release ends with a motion without a button, a pointer off the window, or the loss of the focus. |
| minor 2, polling at 16 ms | fixed: `remote::busy` skips place jobs while a dialog, the palette or the folder picker holds their answers (`place_jobs::held`, also used by `drain`). It is not fast while a button is held either. |
| minor 3, S1-e | settled by D-FIX5-5: comment at explorer_ssh.rs corrected. |
| minor 4, fixed sleep | fixed: the test holds only the server's answers (`cut_answers`) and waits until the saved file is on the server, so all of the save went out. It then puts the old text back, so only sending the save again can land it. |
| minor 5, comments | fixed: all the listed places; `retry_place` got a shorter one. |

Known limit of the major fix: when the edit replaced the stored password, the old server can no longer be signed in to. The cycle then stops, everything stays open, the row shows `connection edited · Connect`, and Connect uses the edit.

## Quick pass 1
Base faa3d402.
| Finding | Answer |
|---|---|
| minor 1, wrong reason after an edit | fixed: new `Fail::Edited`, set in `ssh_conn/lifecycle.rs::follow_links` when a restart stops for lack of a secret and the live entry differs from the saved one in host, user, port or sign-in. Row: `connection edited · Connect` (narrow: `edited · Connect`), a click runs Connect. Details says the connection was edited, to choose Connect, and what happens to the old tabs. en and vi. docs/remote.md and these notes name Connect. |
| minor 2, wait ends before the resend | fixed: both tests wait for the "reconnected to" notice. `supervisor.rs` sends that event after `resend_lost_saves` returned. The race itself was not reproduced: that needs a change in the save path, which this pass must not touch. |

Files: commands/{explorer_ssh,ssh_dialogs,ssh_form}.rs, ssh_conn/{actions,lifecycle,model,registry}.rs, i18n/ssh/{en,vi}_{dialogs,explorer,form}.toml, docs/remote.md; tests ssh_conn/flow_err_tests.rs, explorer_tests.rs, ssh_dialogs_tests.rs, ssh_form_tests.rs; snapshots: 2 new `s5_details_edited`, 4 `ssh_s1i_host_key_check_failed` with one more row.

New state `Fail::Edited` (worked out on every pass from the link and the two entries, never saved):
- quit, Disconnect, Remove: as for every other failed row.
- the edit is taken back: the row shows the old "server asked for input" again; Connect works in both.
- edited after a stop for a real code prompt: the row changes to `connection edited`; Connect is right there too.
- a new edit of the name or folder only: not an edit of the link, nothing changes.

Left as it was, for the leader:
- The status row still says "SSH: login needed" in this state.
- A connection deleted while it was dropped, with its secret gone, still shows "server asked for input".
- A Reconnect of an edited connection that stops for another reason (rejected key, locked keyring) shows that reason's old Details; its text can name the edited host.

## New states (round 1)
`App::mouse_held` (memory only, never saved):
- quit, Esc: not affected; it only delays the question.
- release never seen: ended by the next motion, the pointer off the window or the loss of the focus (test, 4 cases).
- second button: the newest press counts; letting it go while the first is still held clears it until the next drag event. Then the question still waits 1 s.
- second drop meanwhile: `ask` stays set, one question.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| question dialog with a safe default and an input guard | capabilities.md, ui/dialog.rs | reused `ConfirmDialog::{starting_on, guarded}` and `HOST_KEY_GUARD` |
| start of a reconnect by the user | ssh_conn/registry.rs, actions.rs | reused `SshAction::Retry`, `retry_place`, `Supervisor::retry` |
| waiting behind another dialog | commands/ssh_dialogs.rs | its queue is keyed by connection id; reused only its `hold` hook |
| the name of a saved connection | remote/lifecycle.rs `segment` | taken out as `saved_name`, used by both |

## Failure cases
- nothing starts before the yes, each drop asks again: test reconnect.rs::reconnect_starts_nothing_after_a_drop_until_the_user_agrees_each_time; supervisor.rs::supervisor_on_a_dropped_link_runs_nothing_until_the_user_agrees
- two answers to one drop: test supervisor.rs::supervisor_runs_one_cycle_for_two_answers_to_one_drop
- window closes before the answer: test reconnect.rs::reconnect_starts_nothing_when_the_window_closes_before_the_answer
- drop during a save, Not now keeps the document, unsaved text and the held save, Retry lands it with no second question: test flow_err_tests.rs::a_drop_asks_once_and_not_now_leaves_everything_for_retry
- Esc: test remote_lifecycle_tests.rs::a_drop_shows_as_disconnected_and_esc_starts_nothing
- drop before the events were subscribed: test remote_lifecycle_tests.rs::a_link_that_dropped_before_the_window_listened_is_asked_about
- two places drop at once: test remote_lifecycle_tests.rs::two_dropped_places_are_asked_about_one_after_the_other
- a prompt or the palette is open: test remote_lifecycle_tests.rs::the_question_waits_for_an_open_dialog_and_palette (the SSH form, menus and folder picker go through the same `App::modal_open`)
- keys typed for something else: test remote_lifecycle_tests.rs::keys_typed_for_the_text_never_answer_the_question
- place disconnected, window quits, link closed while asked: test remote_lifecycle_tests.rs::the_question_goes_away_with_its_place_and_with_the_window
- another dialog replaces the question: test remote_lifecycle_tests.rs::a_question_that_another_dialog_replaced_is_asked_again
- entry edited while the drop waits: test lifecycle_tests.rs::a_retry_after_a_drop_with_an_edited_host_connects_there
- entry edited (host, or only the sign-in) or deleted, then Reconnect: test flow_err_tests.rs::reconnect_on_an_edited_connection_goes_back_to_the_server_that_dropped
- a button held when the question is due, its release outside the window: test remote_lifecycle_tests.rs::the_question_waits_for_the_end_of_a_mouse_drag
- a second drop during the cycle: test remote_lifecycle_tests.rs::a_drop_during_the_reconnect_is_asked_about_again
- drop and reconnect in one pass: test remote_lifecycle_tests.rs::a_drop_seen_together_with_its_reconnect_leaves_nothing_to_ask
- the edit left Reconnect without a secret (host or sign-in edited; without an edit the old text stays): test flow_err_tests.rs::a_reconnect_stopped_by_an_edit_says_so_and_offers_connect

## Self-review
- Known limit: a link that drops again right as its reconnect ends asks again but shows no second "lost" notice.
- Known limit: the question waits for 1 s without input, so it does not show while someone types without a pause; the notice, the status row and the Explorer row show the drop at once.
- An older defect in `supervisor.rs` around a save that landed just before the drop is traced in the review and belongs to FIX5-SAVE; not touched here.
- Quick pass 1: each finding re-read against the diff; the three things left as they were are listed there.
- Not checked: neither the question nor the new row was seen on a running app; the e2e tests were compiled, not run.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-5 | pass | flow_err_tests.rs, remote_lifecycle_tests.rs, reconnect.rs, see Failure cases; real ssh not run here (no sshd) |
| AC-8 | pass | flow_tab_tests.rs::a_closed_tab_ends_its_shell_and_opening_again_reuses_the_connection; fake masters counted, real ssh processes left to qc |
| BASE-1 | pass | Quick pass 1 file list; every hunk traces to a finding |
| BASE-2 | pass | no wire or public contract changed |
| BASE-3 | pass | Mutation run section: every new test seen red; the race of minor 2 not reproduced, reason in Quick pass 1 |
| BASE-4 | pass | Commands run section, logs in qa-artifacts/FIX5-sc/qp1/ |
| BASE-5 | pass | every cargo test and clippy through run-heavy.sh; nothing left running |
| BASE-6 | pass | rule-checks.sh comments on quick pass 1: 8 lines `[other]`; the two commits read by hand |
| BASE-11 | pass | no stash, checkout, restore or reset run |
| BASE-12 | pass | writes only in the worktree and the team workspace |
| BASE-14 | pass | long runs as background tasks, no sleep loop |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table; `registry::same_link` reused for `Fail::Edited` |
| BASE-19 | pass | these notes, kept across the hand-overs |
| BASE-20 | pass | `NeedsInput` and its texts stay in use; no reference removed |
| BASE-23 | pass | question, row Retry, row Connect and menu each tested: flow_err_tests.rs, lifecycle_tests.rs |
| BASE-24 | pass | no git index or history command |
| BASE-25 | pass | fmt --check exit 0, clippy exit 0 (qp1/clippy.log) |
| BASE-32 | pass | D-FIX5-4, D-FIX5-5, D-FIX5-6 hold: Reconnect still goes to the server that dropped |
| BASE-38 | pass | cargo fmt -p vr-ide on a tree that was clean before; only changed files differ |
| BASE-42 | pass | the two waits of minor 2 end on an event after the resend; no new fixed deadline |
| BASE-46 | pass | the final run is on the code handed back, faa3d402 plus the uncommitted diff |
| BASE-47 | pass | every match on `Fail` is exhaustive or read: explorer_ssh.rs, ssh_dialogs.rs, ssh_form.rs, actions.rs, registry.rs `stops_automation` |
| BASE-51 | pass | r1/mut/, qp1/lifecycle.rs; `cmp` clean, "restored" printed |
| BASE-56 | pass | one enum value and one condition; no option added |
| COST-1 | pass | run-heavy.sh on every cargo test and clippy |
| COST-3 | pass | notifications used, no polling |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads and edits |
| COST-10 | pass | lib filters plus ssh_sources and remote_guard, found by a name search |
| COST-13 | pass | scratch files under qa-artifacts/FIX5-sc/ |
| COST-15 | pass | 6 snapshots written once (qp1/snap.log), read, unchanged since; no .snap.new left |
| COST-16 | pass | output to logs, only summaries read |
| COST-26 | pass | only the runs named in the brief, plus targeted red runs |
| COST-31 | pass | Failure cases and Self-review sections |
| USER-21 "never name the user's other projects, hosts or accounts" | pass | only placeholders: host.example, moved.example, web-prod |
| USER-28 "developers run check after their last edit" | pass | clippy --all-targets ran after the last code edit |
| USER-29 "no sleep-and-tail polls" | pass | background tasks with notifications |

n-a: BASE-7 (no commit by the developer) · BASE-8, BASE-17 (no dependency or install) · BASE-9, BASE-21, BASE-41 (no input boundary changed, no secret in output) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-13 (nothing removed) · BASE-18 (no agent started) · BASE-22 (no external name) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data or container) · BASE-28 (no third-party code) · BASE-29, BASE-40 (no outward system) · BASE-33, BASE-48 (no claim about another system) · BASE-34 (no step blocked) · BASE-35, BASE-52 (leader) · BASE-36, BASE-55 (desktop app, no apps scope or screen suite) · BASE-37 (found by review, not on the running app) · BASE-39 (no schema) · BASE-43 (no access rule) · BASE-44 (no client app over a backend) · BASE-45 (criteria are in the spec) · BASE-49 (no unknown program used) · BASE-50 (not a verifier) · BASE-53 (no stored value) · BASE-54 (scratch in the given folder only) · COST-2 (developer role only) · COST-6, COST-7, COST-19, COST-20, COST-21, COST-24, COST-30, COST-32 (qc or audit) · COST-11, COST-28 (no e2e run, no flake) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-17 (no image) · COST-18 (no run failing for the environment) · COST-23 (no run near 30 minutes) · COST-25, COST-39 (no load generator or leftover process) · COST-37 (worktree target given by the brief) · COST-38 (per-task runs named by the brief)
