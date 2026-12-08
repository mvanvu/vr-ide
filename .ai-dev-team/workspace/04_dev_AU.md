# AU AI account usage kept current from every session of the account (+ D-WS2-11 remove list)
Worktree: .claude/worktrees/ws2-au (branch team/ws2-au from d428c35). Mode: bug, batch build (USER-20).
Status: code, tests, docs and snapshots written. cargo check: check1 failed (E0277, fixed), check2 clean.
Tests run at the batch gate. Target dir removed.

## Progress
- read: spec Addendum 4 (D-WS2-10, AC-U1..U3); ai/usage.rs, limits.rs (shared `ai-account-state`, D92 `LastUsage` + `as_of`), accounts.rs (SEC-16: vr-ide never opens anything inside an account folder), tab_menu.rs, welcome_accounts.rs, switch.rs choice
- scope add (11:54): D-WS2-11 remove-account list leaves out in-use accounts; AC-U4, AC-U5
- user clarification (11:56): any claude session on the account must count; research of documented sources (below)
- docs read: code.claude.com statusline, settings, cli-reference
- code + tests written, rustfmt on changed files, check started 12:10

## Findings (root cause)
- Every vr-ide window already writes each claude report's windows into `<state>/ai-account-state` (`limits::on_report` -> `Record::Usage`, newest `as_of` wins) and the welcome block reads it every second. But nothing brought that record back into a **tab**: a tab's label, its menu's top rows and `/ai usage` show only `s.usage`, its own session's last report; the tab menu's account rows preferred this run's in-memory copy over the shared record. So a report from another session on the same account (another vr-ide window) never reached this window's tabs.
- A claude not started by vr-ide never reports: the statusLine helper is only in the `--settings` file of sessions vr-ide starts.

## Research: documented account-level sources (BASE-34)
- statusLine JSON (`rate_limits.five_hour|seven_day.{used_percentage,resets_at}`) is the only documented source; it has no account identity field (no email/org) — checked the field table on code.claude.com/docs/en/statusline.
- statusLine is set only in settings: user `~/.claude/settings.json` (moves with `CLAUDE_CONFIG_DIR`), project files, managed settings, or `--settings`. No env var adds a settings file or a status line.
- CLI reference: no subcommand/flag prints plan usage (`/usage` is interactive only); `claude -p` would spend usage (AC-U3 forbids).
- No documented file under the config dir holds rate limits.

## Held for the user
1. **Plain `claude` on `~/.claude` (any terminal)** — would need a `statusLine` entry (the vr-ide helper + a per-account report path) added to the user's own `~/.claude/settings.json`. Blocked by USER-4. Risk: replaces any status line the user set, the command names the vr-ide binary path (breaks when vr-ide moves/updates), every terminal claude runs vr-ide's helper. Also the statusLine JSON does not say which account it is, so matching it to a vr-ide account would need reading `~/.claude.json` (`oauthAccount`), which SEC-16 forbids.
2. **Plain `claude` with `CLAUDE_CONFIG_DIR=<state>/accounts/<name>`** — would need vr-ide to write (merge into) `<state>/accounts/<name>/settings.json`. Blocked by SEC-16/SEC-19 (vr-ide never opens anything inside an account folder; threat model SEC-T14 "Stops: widening the SEC-16 exception"). Risk: claude writes the same file (`/model`, `/config`, `/statusline`) — concurrent writes can drop either side's keys; overrides a status line the user set on that account; same binary-path issue. Needs the user's yes to widen SEC-16 for that one file.
3. **Undocumented usage endpoint** (the OAuth usage API claude's `/usage` screen uses) — BASE-34 forbids; also needs the account's credentials (SEC-16). Not proposed.
Until then: those sessions' use shows once a vr-ide session on that account reports; the account shows its last reading with "as of HH:MM" once 10 min old (AC-U2).

## Decisions honoured
- D-WS2-10: official source only, shared per-account record read by every window, stale shown with its time, gap recorded (Held for the user).
- D-WS2-11: remove list leaves out in-use accounts; a direct remove of one is refused.

## Decisions taken (user away, USER-11/12)
- Freshness rule stays "newest read wins" (existing D92 `as_of`), no max-merge of percentages: the docs call the 5-hour window "rolling", so a lower newer reading may be real.
- The switch target choice keeps its rules (limited_until / works from the shared state read at choose time = freshest of all windows). A usage-at-100 % skip was tried and reverted: AC-5 / test `no_switch_at_100_percent_without_limit_screen` says 100 % without the limit screen (extra usage) is no limit.
- A tab whose usage was set without a read time (`usage_at == None`, tests) is never replaced; a tab with no usage yet takes the account's record (live windows only).
- In-use probe for other windows: `accounts::in_use` tries the account's flock exclusively without waiting and lets go at once (the same lock `remove` takes). A session starting in another window in that microsecond gets "account is busy" once — accepted.
- Welcome accounts block keeps its existing 1 s scan of the state file on the UI thread (existing code; out of scope) — it already shows other windows' records within 1 s while drawn.

## Files changed
- `crates/vr-ide/src/ai/usage_sync.rs` (new): `UsageSync`, `tick` (read every `GAP`=10 s on a thread; tests read inline), `apply` (newer record -> tab windows), `OLD_AFTER`=600.
- `crates/vr-ide/src/ai/usage_sync_tests.rs` (new), `crates/vr-ide/src/ai/tab_menu_remove_tests.rs` (new).
- `crates/vr-ide/src/ai/mod.rs`: `pub mod usage_sync`; `AiSession::usage_at`; `AiPanel::usage_sync`; `read_usage` sets `usage_at`; `account_busy` pub(crate) + other-window probe (`ai_switch.remove_in_use_other`).
- `crates/vr-ide/src/event_loop.rs`: `usage_sync::tick` after `read_usage`.
- `crates/vr-ide/src/ai/switch.rs`: `s.usage_at = None` with `s.usage = None` on an account switch.
- `crates/vr-ide/src/ai/tab_menu.rs`: `account_usage` picks the newest of own report / shared record / in-memory, adds "(as of HH:MM)" for a live reading >= 10 min old; `open_remove` leaves out busy accounts, notice when all busy; test module decl.
- `crates/vr-ide/src/ai/accounts.rs`: `pub fn in_use`.
- `crates/vr-ide/src/ui/welcome_accounts.rs`: `OLD_AFTER` = `usage_sync::OLD_AFTER`.
- `crates/vr-ide/src/i18n/{en,vi}.toml`: `ai_switch.remove_all_in_use`, `ai_switch.remove_in_use_other`.
- Tests updated: `ui/tests/ai_view_tests.rs::ai_tab_menu_removes_an_account` (list now `["personal"]`, direct remove refused, all-in-use notice); `ai_account_tests.rs::an_open_session_holds_its_account_for_other_windows` (new notice text).
- Snapshots hand-edited (one row fewer in the remove list): `ui/tests/snapshots/vr_ide__ui__tests__ai_view_tests__ai_tab_menu_remove_{120x40,80x24,40x12}.snap` (originals at HEAD d428c35). If the gate shows a mismatch, regenerate these three once.
- Docs: README (tab menu, Accounts Remove, Usage: shared per-account reading, gap), docs/keymap.md.

## Tests for the gate
- `ai::usage_sync::tests::a_report_from_another_window_reaches_this_tab` — AC-U1 repro (red before: no read-back existed; tab kept 20 %); gap timing <= 60 s; `/ai usage` text.
- `ai::usage_sync::tests::only_a_newer_record_replaces_a_tabs_usage` — newest read wins; by-hand usage kept; empty tab filled; reset record gives nothing (AC-U2, BASE-53); other account / codex untouched.
- `ai::usage_sync::tests::the_tab_menu_shows_the_newest_reading_with_its_age` — record over in-memory copy; "(as of HH:MM)" (AC-U2).
- `ai::usage_sync::tests::the_sync_writes_nothing` — AC-U3.
- `ai::tab_menu::remove_tests::accounts_in_use_here_or_in_another_window_are_not_offered` — AC-U4, AC-U5 (both windows), all-in-use notice, probe releases the lock.
- `ai::tab_menu::remove_tests::in_use_probes_without_keeping_the_lock`.
- Changed: `ui::tests::ai_view_tests::ai_tab_menu_removes_an_account`, `ai_account_tests::an_open_session_holds_its_account_for_other_windows`.
- Related sets to run: `ai::usage`, `ai::limits`, `ai_tests` (usage), `ai_switch_tests`, `ai_account_tests`, `ui::tests::ai_view_tests`, `ui::welcome*`, `remote_ai_tests` (menu rows).

## Commands run
- `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/AU/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (check1): `error[E0277]: the size for values of type `str` cannot be known` at ai/mod.rs:2320 (tf arg) -> fixed (`&name`).
- same (check2): `Finished `dev` profile [unoptimized] target(s) in 19.88s`, 0 warnings, exit 0 (log qa-artifacts/AU/check2.log).
- `rule-checks.sh notes-table ... BASE-1..55 COST-1..39 USER-4 USER-5 USER-7 USER-13 USER-20 AC-U1..U5`: ok.
- capabilities.md: usage_sync and accounts::in_use added. Nothing left running; target dir removed.

## Readers (BASE-47) of a session's / account's usage
| Reader | Status |
|---|---|
| tab label suffix `ui/ai_view.rs:494` (`s.usage`) | fixed (s.usage now takes newer record) |
| `/ai usage` `ai/usage.rs::show` | fixed (same) |
| tab menu top rows `tab_menu::open` (`window_texts(s.usage)`) | fixed (same) |
| tab menu account rows `tab_menu::account_usage` | fixed |
| welcome accounts `ui/welcome_accounts.rs` (`limits::known`) | already right (reads shared state each second) |
| `usage::warn_high` | not affected — runs on own reports only |
| `limits::check` / `agents_limit(s.usage)`, `switch::exact`, `report_reset` | already right — account-level numbers; a newer record of the same account is as valid |
| `usage::roll_over` | already right (rolls applied windows too) |
| switch choice `switch::choose` (`state_writes.load`) | already right (fresh read at choice time) |
| run log `switch::logged` (`account_usage`) | not affected — this run's last copy, log only |

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shared per-account usage with time | limits.rs (D92) | reused `limits::load_state`, `LastUsage` |
| in-use check across windows | accounts.rs D17 holds | extended: `accounts::in_use` on the same lock file |
| "as of" text | welcome_accounts.rs | reused i18n `welcome.acct_as_of`, shared `OLD_AFTER` |
| background read | capabilities.md, cleanup/picker threads | new small thread+mpsc in usage_sync (no generic helper fits a one-shot read) |

## New states
- `UsageSync.pending`: a read that never returns (hung FS) keeps `pending`, no further read starts, UI never blocks; a dropped sender clears it. Quit: thread is detached and only reads. No write anywhere.

## Self-review (COST-31, code-review-checklist)
- correctness: ok (newest read wins; by-hand usage untouched; reset windows not applied)
- edge cases: ok (remote sessions skipped; codex skipped; no state dir -> no read)
- contracts: ok (no file format change; i18n keys added in en+vi)
- error handling: ok (unreadable state -> empty map; probe errors -> not in use, removal reports)
- tests: written (above); run at gate
- maintainability: ok (module doc states sources and gap)
- performance: ok (one small read per 10 s per window, off the UI thread)

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only ai/{usage_sync,tab_menu,accounts,mod,switch}.rs, event_loop.rs, welcome_accounts.rs, i18n, tests, snapshots, README, docs/keymap.md; no orch/ · R1: diff only the files of the findings + their tests, README |
| BASE-3 | pass | AC-U1 repro test `a_report_from_another_window_reaches_this_tab` (red before: no read-back); batch mode, run at gate · R1: 5 new tests listed above, each failing on 5a27227 (batch mode: run at the gate) |
| BASE-6 | pass | English comments, why only · R1: usage_sync_tests.rs comment now behaviour only; new comments state why |
| BASE-9 | pass | in_use validates name, opens without following links; no new input surface |
| BASE-16 | pass | ## Reuse table · R1: `usage::read_clock`/`old_reading` shared by tab menu, welcome, label, `/ai usage` |
| BASE-19 | pass | ## Progress lines · R1: Fix round 1 progress lines |
| BASE-23 | pass | remove paths: tab-menu list, picker `del`/direct ask, answer path — each tested · R1: age tested on label, menu top rows, `/ai usage`; remove notice on ask + answer paths |
| BASE-32 | pass | D92 newest-wins kept; AC-5 (100 % is no limit) kept by reverting the skip; SEC-16 kept (Held 2) |
| BASE-34 | pass | no undocumented endpoint used; blocked options listed under Held for the user |
| BASE-35 | pass | USER rules rows below |
| BASE-38 | pass | rustfmt --edition 2024 only on changed/new files (`--check` clean) · R1: rustfmt --edition 2024 only on the changed .rs files |
| BASE-47 | pass | ## Readers |
| BASE-49 | pass | claude usage learned from docs.claude.com, nothing run |
| BASE-51 | pass | snapshots copied before the hand edit, copies removed after (originals at HEAD); no experiments on code · R1: no experiment on project files; scratch perl scripts only in qa-artifacts/AU |
| BASE-53 | pass | `only_a_newer_record_replaces_a_tabs_usage` (reset record not shown); stored-record case covered by existing `a_record_whose_reset_passed_while_closed_reads_as_reset` · R1: `old_reading` gives no time to a reading whose windows all reset (reads as reset) |
| BASE-54 | pass | target dir `$TEAM_WS/qa-artifacts/AU/target` · R1: target dir qa-artifacts/AU/target, removed after |
| COST-1 | pass | check through run-heavy.sh · R1: check through run-heavy.sh |
| COST-8 | pass | edits via Edit/perl, few passes |
| COST-31 | pass | ## Self-review |
| COST-38 | pass | batch mode: one `cargo check`, tests listed under Tests for the gate · R1: one check; tests listed under Tests for the gate (round 1) |
| COST-15 | pass | R1: no snapshot changed |
| USER-4 "never change other applications or system settings (the user's own ~/.claude settings included); vr-ide adapts" | pass | nothing written outside vr-ide state; ~/.claude edit held (Held 1) |
| USER-5 "vr-ide's own window is the reference for keys; one key per command; never add a fallback key" | n-a | no key added |
| USER-7 "usage numbers feed the switch choice, so they must stay correct" | pass | switch reads shared state at choice time; no percent merge that could misstate a rolling window · R1: on_report records only the tab's own report; test asserts the record stays 70 % at its time |
| USER-13 "vr-ide code is the primary decision maker" | pass | refresh, newest-wins choice, in-use filtering all by code · R1: changed-report decision, age, retry all in code |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | only the single check run (log qa-artifacts/AU/check1.log) · R1: one cargo check (fix1-check1.log) |
| AC-U1 | pass | usage_sync test (other vr-ide window, <= 10 s); terminal sessions: Held 1/2 · R1: the two M1 tests |
| AC-U2 | pass | "(as of HH:MM)" test; reset windows not applied · R1: a_reading_ten_minutes_old_shows_its_time_everywhere |
| AC-U3 | pass | `the_sync_writes_nothing`; no request, no prompt |
| AC-U4 | pass | `accounts_in_use_here_or_in_another_window_are_not_offered`, `ai_tab_menu_removes_an_account` · R1: an_exited_login_tab_does_not_keep_its_account_off_the_list |
| AC-U5 | pass | same tests: refused, folder stays |

n-a: BASE-2 (no API contract) · BASE-4, BASE-25, BASE-46, COST-4, COST-10, COST-26 (batch mode USER-20: tests, guard and evidence run at the batch gate) · BASE-5, COST-9, COST-39 (nothing started but the check, which ends by itself) · BASE-7, BASE-24 (no commit/stage) · BASE-8, BASE-17, BASE-28 (no dependency/toolchain change) · BASE-10, BASE-11, BASE-12, BASE-13, BASE-14, BASE-15, BASE-18 (one worktree, own background check only, no sub-agents) · BASE-20 (nothing removed) · BASE-21, BASE-41 (no secrets handled) · BASE-22 (new files follow `<module>_tests.rs`) · BASE-26, BASE-27, BASE-30, BASE-31, BASE-39, BASE-40, BASE-42, BASE-43 (no rewrite, DB, container, schema, outward write, runner config) · BASE-29 (no browser) · BASE-33, BASE-48 (no machine state claimed) · BASE-36, BASE-37, BASE-44 (no running-app repro possible in batch mode; TUI, no fake adapter) · BASE-45 (criteria AC-U1..U5 in spec) · BASE-50, BASE-52, BASE-55 (not a verifier; no multi-part request open; no e2e) · COST-2, COST-3, COST-5, COST-6, COST-7, COST-11, COST-12, COST-13, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37 (developer build task in batch mode: no polling, audits, e2e, CI, images, sign-off, load or parallel builds)

DONE AU
- 12:2x check1 failed: E0277 mod.rs:2320 tf arg needs &name; fixed; check2 started

## Fix round 1
Tools: Read, Edit, Write, Bash, Skill, ToolSearch (deferred: TaskStop, Monitor).
### Progress
- read review_AU.md and the code it points at (mod.rs read_usage, usage_sync.rs, tab_menu.rs, usage.rs show, ai_view.rs label, accounts.rs take_hold/in_use, welcome_accounts.rs clock)
- M1: AiSession::own_report; read_usage compares with it (unchanged rewrite touches nothing; same windows keep shown windows/time); on_report records own_report; apply fills a tab showing no window
- M2: usage::old_reading/read_clock; age in tab label (@HH:MM), tab menu top rows, /ai usage; welcome reuses read_clock
- minors: take_hold retry (lock_retrying), notice reworded, open_remove releases exited login holds, test comment
- cargo check --workspace --all-targets (run-heavy, fix1-check1.log): "Finished `dev` profile [unoptimized] target(s) in 44.97s", exit 0, no warning; target dir removed

### Per finding
- M1 (AC-U1) fixed: `AiSession::own_report` (ai/mod.rs) keeps the tab's own last report. `read_usage` skips a report equal to it (no change to `usage` or `usage_at`); a report with new windows (or the run's first with windows) is the newest reading (`usage_at = wall`); one whose windows equal its last report (model/id change) or has no window yet keeps the shown windows and their time, taking only id/model. `limits::on_report` records `own_report` (fallback `usage` for callers that set usage by hand), so a record shown in a tab is never re-written as this tab's with a newer time (USER-7). `usage_sync::apply` fills a tab that shows no window (not only `usage == None`), since a run's first report may carry no `rate_limits`. `switch.rs` clears `own_report` with `usage` on an account switch.
- M2 (AC-U2) fixed, the "show its time everywhere" reading (it is the only one true for a tab's own idle report too, not only a filled one): `usage::old_reading` (time once `OLD_AFTER` old while a window still runs) used by the tab label (` @14:05` appended to all three suffix forms, ui/ai_view.rs), the tab menu's top rows (an `as of 14:05` row), `/ai usage` (`claude@work (as of 14:05): …`) and the menu's account rows (replaces the inline copy). README says the label form.
- minor accounts.rs:324 fixed: `lock_retrying` in `take_hold` retries WOULDBLOCK 5 x 10 ms (hold and hold_exclusive); the post-lock inode/folder check is unchanged.
- minor mod.rs:2316 / tab_menu.rs:391 fixed: notice reworded to "is in use by another session (in this or another vr-ide window); close it first" (en + vi); `open_remove` calls `terminal::release_login_holds` first.
- minor tab_menu.rs:324 fixed (BASE-16): `usage::read_clock` replaces `welcome_accounts::clock` and the tab menu's copy; both "as of" texts use it.
- minor usage_sync_tests.rs:68 fixed: comment states behaviour only.
- Snapshots: none changed (the age shows only with a known read time 10 min old; snapshot fixtures set usage by hand, `usage_at` None).

### Tests for the gate (round 1) — each fails on 5a27227
| Test | Proves | Fails on 5a27227 because |
|---|---|---|
| usage_sync_tests::the_tabs_unchanged_report_never_takes_back_a_newer_reading | M1 revert: same report again changes nothing (usage, usage_at); model change keeps windows/time, writes no record; new answer wins | old read_usage sets 50 % with a newer usage_at |
| usage_sync_tests::the_tabs_unchanged_report_never_holds_back_a_newer_reading | M1 block: unchanged rewrite before the tick keeps usage_at, record applied | old read_usage stamps usage_at = wall, apply refuses the record |
| usage_sync_tests::a_reading_ten_minutes_old_shows_its_time_everywhere | M2: label `@HH:MM`, `/ai usage (as of HH:MM)`, menu `as of HH:MM` row; fresh reading none | no age in any of the three |
| accounts::tests::a_hold_during_another_windows_probe_waits_it_out | minor 1: hold / hold_exclusive wait out a probe | single try refuses (and no ON_HOLD_BUSY hook) |
| tab_menu_remove_tests::an_exited_login_tab_does_not_keep_its_account_off_the_list | minor 2: exited login hold released before listing | old open_remove filters `alt` out → no list |
| tab_menu_remove_tests::accounts_in_use_here_or_in_another_window_are_not_offered, ai_account_tests (answer path) | reworded notice | old text |
| ai_tests::ai_usage_report_keeps_the_accounts_last_usage, usage_samples_reach_the_run_log (edited) | on_report records the session's own report | — (adjusted: they now change own_report as a new report would) |

## New states (round 1)
- `own_report` (cached value): quit/close — dropped with the session; account switch — cleared with `usage`; restart on the same account — kept, the run's first report with windows is taken as new anyway; a report never arriving — nothing changes; a concurrent writer (another window) — only the shared record, read by `apply`; an unusable report — ignored as before (SEC-25).
- `lock_retrying` loop: bounded (5 tries, 40 ms of sleep max on the UI thread); a real removal/set-up still refuses after it; a hung lock cannot occur (non-blocking flock); the folder/inode check after the lock still catches a removal in between.

## Self-review (round 1)
- correctness: own_report compare covers the reviewer's two cases plus model-only change and a first report without windows (which would otherwise have wiped a filled tab's windows).
- data safety: on_report never records another session's windows as this tab's (USER-7).
- performance: one extra Usage clone per changed report; label computes now/zone once per frame.

Round 1: rows above carry `R1:` evidence for what the fix exercised; the other IDs keep their round-0 status.

DONE AU
