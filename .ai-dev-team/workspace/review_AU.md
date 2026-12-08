# Review AU — code + security (by reading)
Diff: `git -C .claude/worktrees/ws2-au show HEAD` (5a27227 over d428c35). No cargo run (USER-20).
Tools available: Read, Bash (read-only git/grep), Write (this file only), Skill.

## Findings

### [major] ai/mod.rs:1581-1590 + ai/usage_sync.rs:133-136 — a tab's own unchanged re-report beats or blocks the account's newer reading (AC-U1)
`read_usage` stamps `s.usage_at = wall` on **every** read of the report file, and decides "changed" by comparing with `s.usage`, which `apply` may now have filled with another session's record. claude's helper rewrites the report on every statusLine run (`usage.rs::helper` → `commit_report`, new mtime/inode → `Poll::check` reads it), and claude re-runs the statusLine without a new API answer (`/model`, permission-mode or vim-mode change, re-render) carrying its **last-known** `rate_limits`.
- Revert: tab A (window 1) last answered at t=100 → 50 %. Window 2's session reports 70 % at t=500; sync puts 70 % on tab A (`usage_at=500`). At t=520 the user presses shift+tab in tab A → report 50 % again → `s.usage(70) != u(50)` → tab A shows 50 % with `usage_at=520`, so `apply` refuses the 70 % record (500 < 520) until window 2's windows change again. Tab label, menu top rows, `/ai usage` and the menu's account row (own wins on newer `usage_at`) all show the old number as current. (`limits::on_report`'s `usage_recorded` dedupe, limits.rs:1786, keeps the shared record itself from being overwritten, so the switch choice stays right.)
- Block: tab A at 50 % (own). Window 2 records 70 % at t=300. Before the next sync tick (≤10 s), tab A's statusLine re-runs with the same 50 % at t=302 → no change, but `usage_at=302` → the 70 % record is never applied while window 2 stays at 70 %. AC-U1 fails in this state.
Fix: keep the tab's own last report separately (e.g. `AiSession::own_report: Option<Usage>`); in `read_usage` compare a new report with `own_report` (plus `!run_reported`), and set `s.usage` and `usage_at` only when the own content changed. Unchanged rewrites then touch neither. Add a test: apply a newer record, then feed the tab's previous report again → the record stays; and: an unchanged own rewrite after a newer record was written → the record is applied on the next tick.

### [major] ai/usage_sync.rs:133-155 (readers ui/ai_view.rs:492, usage.rs:512 `show`, tab_menu.rs:219) — record numbers shown without their age (AC-U2)
`apply` now puts another session's record into `s.usage`, including into a tab with no usage yet (`(None, _) => true`) whatever the record's age: a new tab on an account last reported 4 h ago shows `wk 40%` in its tab label, the menu's top rows and `/ai usage` with no time. Only the menu's account rows and the welcome block add `(as of HH:MM)`. AC-U2 says each shown number carries its age; README (new Usage paragraph) also says "a reading ten minutes old or more carries its time" and "`/ai usage` says it".
Fix: in `usage::show` and the tab menu's top rows add `as of HH:MM` when `now - s.usage_at >= OLD_AFTER` (reuse the clock helper, see below); for the tab label, either a short age mark or do not fill an empty tab from a record older than `OLD_AFTER`. Test each reader with a record 20 min old.

### [minor] ai/accounts.rs:324-327 — the exclusive probe can refuse a concurrent hold in another window
`in_use` takes `LOCK_EX|LOCK_NB` for a moment, per account, each time the remove list opens or a remove is asked. A `hold()` (`LOCK_SH|LOCK_NB`, session start mod.rs:1172, restart mod.rs:1994, switch target switch.rs:936/981) or `share_history`'s `hold_exclusive` in another window in that instant fails: "account is busy" error on a start, or `Skip::Busy` so an auto-switch passes over a free account. No data is lost; the window is microseconds, and the same property already exists for `history.rs:352`. TOCTOU on delete is safe: `answer_remove_account` re-checks and `accounts::remove` re-takes the lock exclusively under the index lock before deleting; `take_hold` re-checks the inode after locking.
Fix (cheap): in `take_hold`, retry `WOULDBLOCK` a few times over ~50 ms before reporting busy (the post-lock inode/folder check already handles a real removal).

### [minor] ai/mod.rs:2316-2320, ai/tab_menu.rs:391-404 — holds of this window reported as "another vr-ide window"; exited login holds not released
`in_use` cannot tell this window's holds from others'. Holds here that `account_busy` does not see first: a switch target held while the old run ends (`switch.rs:307-318`, `s.account` is still the old account), a team's holds (orch/accounts.rs), an exited login tab not yet released. Removing such an account says "in use by a session in another vr-ide window; close it there first" — wrong place to look. Also `open_remove` does not call `term::release_login_holds` (both `ask_remove_account` and `answer_remove_account` do), so an exited login tab's hold can drop the account from the list (or give "every claude account is in use") until the next terminal refresh.
Fix: call `term::release_login_holds(app)` at the top of `open_remove`; word the notice without the place ("is in use by another session (this or another vr-ide window)"), or name the switch / team holds first.

### [minor] ai/tab_menu.rs:324-327 — BASE-16: date/clock choice copied from `welcome_accounts::clock`
The "date once a day back" logic duplicates `ui/welcome_accounts.rs:167` `clock`. Make that function `pub(crate)` (or move it beside `usage::reset_clock`) and call it from both, so the two "as of" texts cannot drift.

### [minor] ai/usage_sync_tests.rs:68-72 — BASE-6 / user rule: comment narrates bug history
"Before D-WS2-10 nothing read the shared record back into a tab: it kept 20 % until its own claude reported again." and "(the user's report, 11:53)" describe history. Keep the behaviour statement, drop the history.

### Checked, no finding
- Remove refused before confirm: `ask_remove_account` → `account_busy` → `in_use`; refused before the dialog; tested (tab_menu_remove_tests.rs, ai_account_tests.rs). Direct remove deletes nothing (AC-U5).
- `in_use`: name validated, `accounts/` opened `O_NOFOLLOW`, folder `statat` no-follow; the lock is never kept (unlock before fd close). Creates only `accounts/.<name>.lock` (vr-ide state).
- usage_sync thread: one read in flight, spawn failure retried after `GAP`, disconnected sender clears `pending`, unreadable state → empty map → nothing changes; `load_state` takes no lock and writes nothing; remote and codex sessions skipped; by-hand usage (`usage_at None`) kept; windows past reset not applied (`live_windows`), readers apply `u.at(now)`.
- `switch.rs:1407` clears `usage_at` with `usage` on account switch: the new account's record can fill it; correct.
- Snapshots: the three edits are consistent with the render (one row fewer, border moved up, the revealed `● Read(src/session.rs)` row is the pane content; every line keeps its width 122/82/42).
- No write outside vr-ide state; no request, no prompt (AC-U3).

## Files read
| File | Status |
|---|---|
| README.md | read |
| crates/vr-ide/src/ai/accounts.rs | read |
| crates/vr-ide/src/ai/mod.rs | read |
| crates/vr-ide/src/ai/switch.rs | read |
| crates/vr-ide/src/ai/tab_menu.rs | read |
| crates/vr-ide/src/ai/tab_menu_remove_tests.rs | read |
| crates/vr-ide/src/ai/usage_sync.rs | read |
| crates/vr-ide/src/ai/usage_sync_tests.rs | read |
| crates/vr-ide/src/ai_account_tests.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/ui/tests/ai_view_tests.rs | read |
| crates/vr-ide/src/ui/tests/snapshots/..._ai_tab_menu_remove_{120x40,80x24,40x12}.snap | read |
| crates/vr-ide/src/ui/welcome_accounts.rs | read |
| docs/keymap.md | read |
Callees followed: accounts.rs take_hold/remove/open_account_lock, limits.rs on_report/Record::apply/load_state, usage.rs helper/commit_report/Poll::check/show, commands/terminal.rs release_login_holds, switch.rs hold paths.

## Rule check AU
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to board-row files + README/keymap |
| BASE-2 | pass | no file-format change; `ai-account-state` read only |
| BASE-6 | fail | history narration usage_sync_tests.rs:70-72 (minor) |
| BASE-7 | pass | author mvanvu, no AI trailer in 5a27227 |
| BASE-8 | pass | no dependency change |
| BASE-9 | pass | `in_use` validates name, NOFOLLOW opens; no new input surface |
| BASE-12 | pass | nothing outside the repo / vr-ide state |
| BASE-16 | fail | tab_menu.rs:324-327 duplicates welcome_accounts::clock (minor) |
| BASE-20 | pass | nothing removed |
| BASE-21 | pass | no secret handled or logged |
| BASE-22 | pass | new names follow `<module>_tests.rs`, `ai_switch.*` i18n keys in en+vi |
| BASE-23 | pass | tab-menu list, picker `del` (ask_remove_account), answer path each tested |
| BASE-25 | n-o | batch mode (USER-20): guard at the gate |
| BASE-32 | pass | D92 newest-wins, D17 holds, SEC-16 (no account-folder read), D-WS2-11 kept |
| BASE-35 | pass | USER rows below |
| BASE-36 | pass | in app scope |
| BASE-38 | n-o | rustfmt run claimed; not observable by reading |
| BASE-45 | pass | AC-U1..U5 present in 01_spec-ws2.md Addendum 4 |
| BASE-46 | n-o | runtime evidence at batch gate |
| BASE-47 | pass | `## Readers` table present; age gap in readers filed as AC-U2 |
| BASE-52 | pass | widened AC-U1 terminal part recorded under Held for the user |
| BASE-53 | pass | `live_windows` drops reset windows; readers use `u.at(now)` |
| BASE-55 | n-o | TUI; repo tests stand in |
| D-WS2-10 | fail | AC-U2 age not on tab label / top rows / `/ai usage` (F2) |
| D-WS2-11 | pass | open_remove filters `account_busy`; all-busy notice |
| AC-U1 | fail | normal path works (test a_report_from_another_window_reaches_this_tab); blocked by an unchanged own rewrite (F1); terminals held for user |
| AC-U2 | fail | F2 |
| AC-U3 | pass | usage_sync only reads; `the_sync_writes_nothing`; only lock file in `accounts/` |
| AC-U4 | pass | tab_menu.rs:401-411; tests list `["alt"]`, all-in-use notice |
| AC-U5 | pass | refused before dialog, folder stays (tests) |
| USER-4 | pass | no write to ~/.claude or account folders |
| USER-7 | pass | shared state not overwritten by stale re-report (limits.rs:1786 dedupe); switch::choose reads shared state |
| USER-13 | pass | refresh, newest choice, in-use filter all by code |
| USER-20 | pass | dev: one `cargo check`; reviewer ran no cargo |

CHANGES AU — blocker 0, major 2, minor 4, nit 0

## Re-check (fix round 1)
Diff: `git show 49a4249` (16 files). Read only, no cargo.

| Earlier finding | Result | Evidence |
|---|---|---|
| M1 own re-report reverts / blocks newer reading | fixed | mod.rs `read_usage`: `own_report` compared first, the same report again `continue`s (no `usage`/`usage_at` change); `usage_at` set only when own windows changed or first report; id/model-only change keeps shown windows; `limits::on_report` records `own_report` (limits.rs:1775); `switch.rs` clears `own_report` on account switch. Tests `the_tabs_unchanged_report_never_takes_back_a_newer_reading`, `..._never_holds_back_a_newer_reading` (real file rewrites through `read_usage`, record checked unchanged) |
| M2 age missing in readers | fixed | `usage::old_reading` used by tab label (` @HH:MM` on all three suffix forms, width taken from `text`), menu top rows (`as of` row), `/ai usage` (`who (as of …)`), account rows; `apply` fills a tab showing no window and carries `rec.as_of`. Test `a_reading_ten_minutes_old_shows_its_time_everywhere` (old → time in all three, fresh → none) |
| m probe vs concurrent hold | fixed | `lock_retrying` 5 × 10 ms in `take_hold` (hold, hold_exclusive); post-lock inode/folder check unchanged, so a real removal still refuses; test `a_hold_during_another_windows_probe_waits_it_out`. Worst-case UI stall 40 ms only when truly busy (exclusive holds: removal, first history migration) |
| m wording / login holds | fixed | notice "in use by another session (in this or another vr-ide window)" en+vi; `open_remove` calls `release_login_holds` first; test `an_exited_login_tab_does_not_keep_its_account_off_the_list` |
| m BASE-16 clock copy | fixed | `usage::read_clock` shared; welcome_accounts `clock` removed and calls it |
| m BASE-6 history comment | fixed | usage_sync_tests.rs:68-70 now states behaviour only |

New issues from the fix: none. Checked: a first report without windows keeps the shown (record) windows; `roll_over` rolls `usage` only, and a stale own rewrite with pre-reset numbers is skipped by the `own_report` compare; existing snapshots set usage without a read time, so no label changes.

Rule check updates: BASE-6 pass, BASE-16 pass, D-WS2-10 pass, AC-U1 pass (vr-ide windows; terminals held for the user), AC-U2 pass. Other rows unchanged.

APPROVED AU — blocker 0, major 0, minor 0, nit 0
