# T4b Keep the Team session kind through switch, restore, restart and fallback (worktree team-t4b, base ead0689)

## Progress
- [start] notes created; read board row, spec AC-T3/T7, plan §3, threat model SEC-T8/T9/T11, T4a notes + review riders, T3 contract.
- [design] team_start's single `Option<Pending>` became a `Vec<Pending>`, each with a `Then` (New, Restart, Switch, Restore). Added `AiSession.team`, session kind, switch `Phase::Ensuring`.
- [code+tests] done and compiling; new tests in ai_team_tests.rs, ai_switch_tests.rs, session_tests.rs.
- [red] red.sh: 9 mutations, all red, all RESTORED (red.log).
- [replay] USER-7 replay OK (replay.log).
- [related] 582 passed.
- [crate+guard] whole crate exit 0, guard exit 0 (crate.log, guard.log).

## Summary
- **Kind kept at runtime**: `AiSession.team` (ai/mod.rs). `spawn_kind` sets it only for `Kind::Team` of the tool named claude (SEC-T12).
- **Every re-spawn checks the copy off the UI thread**: `team_start::check(app, Then)` starts the "team-ensure" thread running `team::ensure_locked`. `team_start::poll` takes each answer in turn and dispatches it with `Result<&Path, String>`:
  - `Then::New` → the new tab (T4a flow, unchanged).
  - `Then::Restart{serial}` → `ai::restart_team` → `restart_in(i, Kind::Team)`.
  - `Then::Switch{serial}` → `switch::ensured` → `switch::run(.., Kind::Team)`.
  - `Then::Restore(Reopen)` → `restore::reopened` → `restore::reopen(.., Kind::Team)`, then moves the tab to its saved place.
  The lock (`TeamLock`) is dropped right after the dispatch returns, so after the spawn or after the failure. Neither the path nor the lock is stored anywhere (T3 contract). A failed check gives one notice per path: the T4a text for Enter-restart, `AI: switch to <acct> failed: <text>` for a switch, `Not reopened: claude (<text>)` for a restore.
- **Enter-restart** (mod.rs `restart`): an ordinary tab runs `restart_in(.., Ordinary)` as before. A team tab queues `Then::Restart`. A second Enter while that check waits gives "already starting". `restart_in` returns early if the tab is running again or a switch owns it. The start choice (by id / continue / new, plus the fresh restart after a refused id) is unchanged, so the prompt goes only on `Start::Mode(New)` (`kind_args`).
- **Switch** (switch.rs): when the old run has exited, a team tab moves to `Phase::Ensuring{to, lock}` (the target hold stays) and queues `Then::Switch`. `ensured` then runs the start, or fails like any failed switch start: both holds go, one notice. `ending()` also counts `Ensuring`, so a limit event is not taken as new while the check waits. Resume by id keeps `--plugin-dir` and has no prompt. With no id (fallback to new) the start is New with `--plugin-dir` and the prompt. Nothing is typed into the new run, as for any switch to a new conversation.
- **Restore** (restore.rs): a saved tab with `kind = "team"` and tool claude passes the usual checks (tool, account, folder), then waits for its copy check. Meanwhile `capture` writes it back unchanged at its place, so a save before the answer does not lose it. On the answer it reopens with `Kind::Team` and is moved to its saved index (`active` and `picker.back` shift with it). The panel shows when only team tabs wait. A failed check gives one notice, and the tab is not written back (same rule as any other tab that cannot reopen).
- **Session file** (session.rs): `AiSession.kind: String` (`skip_serializing_if` empty), with `AI_KIND_TEAM = "team"`. `sanitize_ai` clears any other value (SEC-T9). Unknown fields such as a hand-written `plugin_dir`/`args` were never read (no `deny_unknown_fields` → ignored) and are dropped on write-back.
- **Riders**:
  1. `kind_args` pushes `--` before `/vr-team:dev-team`, only on a new conversation (no `--` on resume).
  2. app_workspace.rs:489: the replace-nested rebuild calls `Picker::build_for(.., team)`.
  3. `+ Add account…` in the team picker: the login tab takes focus, so the picker cannot wait for it. The notice says `Account <n> created: <hint>, then run /team @<n>` (en/vi key `team.account_added`).
  4. "Starting" notice: a check that has not answered after 300 ms shows `AI: Start Team: checking the team copy…` once, however many checks wait (`team.starting`, en/vi). The busy test now expects it.

## Files changed (repo-relative, vs ead0689)
- crates/vr-ide/src/ai/team_start.rs: `Then`, `Reopen`, `Pending` Vec, `check`, `waits_for`, `poll` dispatch + starting notice, `start_new`, `team_tool` pub(crate)
- crates/vr-ide/src/ai/mod.rs: `AiSession.team`, `AiPanel.team_start: Vec`, `spawn_kind` sets team, `restart` → `restart_team`/`restart_in`, add_account team notice
- crates/vr-ide/src/ai/switch.rs: `Phase::Ensuring`, `Pending::take_phase`, `start` → `ensured`/`run`, `ending()`
- crates/vr-ide/src/ai/restore.rs: capture writes `kind` and the waiting team tabs; restore queues team tabs; `waiting`, `reopen`, `reopened`
- crates/vr-ide/src/ai/spawn.rs: `--` before the prompt
- crates/vr-ide/src/session.rs: `AiSession.kind`, `AI_KIND_TEAM`, sanitize
- crates/vr-ide/src/app_workspace.rs: rebuild keeps team
- crates/vr-ide/src/i18n/en.toml, vi.toml: `team.starting`, `team.account_added`
- tests: crates/vr-ide/src/ai_team_tests.rs, ai_switch_tests.rs, session_tests.rs

## Tests added
- ai_team_tests.rs: team_argv_puts_the_prompt_after_a_double_dash_so_a_variadic_option_cannot_take_it; enter_restart_of_a_team_tab_keeps_the_plugin_dir_and_sends_the_prompt_only_when_fresh (by id: plugin-dir, no prompt; fresh after a refused id: plugin-dir + prompt; off-thread; second Enter ignored; lock free); enter_restart_of_an_ordinary_tab_gets_no_plugin_dir; enter_restart_of_a_team_tab_with_an_unsafe_copy_gives_one_notice; restore_reopens_a_team_tab_with_the_plugin_dir_and_by_id_without_the_prompt (order kept, kind "x" and gemini "team" → ordinary, kept in capture while waiting); restore_of_a_team_tab_without_an_id_falls_back_to_new_with_the_prompt; restore_of_a_team_tab_with_an_unsafe_copy_gives_one_notice; a_rebuilt_team_picker_stays_a_team_picker; add_account_from_the_team_picker_says_how_to_start_the_team_on_it. Updated: the new-argv test (`--`), slash_team… (ends `|--|prompt|`), busy test (starting notice), `team_start` Vec accessors.
- ai_switch_tests.rs: a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt; a_team_tab_switching_without_an_id_starts_a_new_team_conversation_with_the_prompt; a_team_tab_switch_with_an_unsafe_copy_fails_with_one_notice.
- session_tests.rs: the_ai_kind_loads_only_as_team_or_ordinary_and_no_path_is_read (old file without kind, kind "x", plugin_dir/args fields); a_team_tab_is_saved_with_its_kind_only (round-trip: `kind = "team"` only, no plugin/vr-team/dev-team/path).

## Commands run (trimmed)
- related: `cargo test -p vr-ide --lib -- ai_team ai session` → `test result: ok. 582 passed; 0 failed; 0 ignored; ... 1079 filtered out; finished in 14.79s` (qa-artifacts/T4b-team/related.log)
- red proofs: qa-artifacts/T4b-team/red.sh → red.log. Each file copied, mutated, tested, restored with cp, cmp → `RESTORED`:
  - switch-ordinary → 3 switch team tests FAILED
  - restart-ordinary → enter_restart_of_a_team_tab… FAILED
  - restore-ignores-kind → 3 restore team tests FAILED
  - no-double-dash → 2 argv tests FAILED
  - kind-not-cleared → the_ai_kind_loads… FAILED
  - capture-no-kind → restore + switch tests FAILED
  - picker-loses-team → a_rebuilt_team_picker… FAILED
  - add-account-message → add_account_from_the_team_picker… FAILED
  - prompt-on-id-resume → restore/restart/switch by-id tests FAILED
- USER-7 replay: `python3 qa-artifacts/T4b-team/replay.py target/debug/vr-ide` → replay.log. Worktree debug build, `vr-ide --tui --session`, throwaway HOME/XDG/VR_IDE_STATE_DIR with two accounts (alpha, beta), fake claude `qa-artifacts/T4b-team/fakebin/claude` (A4a/qp fake plus "bye" to end a run, argv joined by `|`), keys through a pty:
  ```
  == /team @beta (new)
    --settings | <settings> | --plugin-dir | <T>/state/team/c82695e5351dbaa8/vr-team | -- | /vr-team:dev-team
  == switch beta -> alpha (resume by id)
    --settings | <settings> | --plugin-dir | <T>/state/team/c82695e5351dbaa8/vr-team | --resume | 11111111-2222-4333-8444-555555555555
  == --session restore
    --settings | <settings> | --plugin-dir | <T>/state/team/c82695e5351dbaa8/vr-team | --resume | 11111111-2222-4333-8444-555555555555
  == Enter-restart
    --settings | <settings> | --plugin-dir | <T>/state/team/c82695e5351dbaa8/vr-team | --resume | 11111111-2222-4333-8444-555555555555
  starts: 4
  == session file after run 1 ([ai] part)
    [[ai.sessions]] tool = "claude" account = "alpha" folder = "<T>/proj" label = "team"
    session_id = "11111111-2222-4333-8444-555555555555" kind = "team"
  got lines: [beta] 'do the task' / [alpha] 'Continue where you left off.' / [alpha] 'bye'
  starts by account: beta, alpha (switch), alpha (restore), alpha (Enter-restart)
  left running under <T>: none
  ```
  The first prompt was never typed into a terminal and never sent again after the first start. The session file holds no path.

## Deviations
- SEC-T11 "restore without an id ends with the prompt": this holds when the restore falls back to New (claude with named accounts, or codex). claude **without** accounts and without an id keeps `--continue` (D5, unchanged `spawn::again`): no prompt, because it continues that folder's last conversation. Tested: restore_of_a_team_tab_without_an_id_falls_back_to_new_with_the_prompt (with accounts).
- Board file list: I also touched app_workspace.rs (rider 2), i18n en/vi (riders 3 and 4), ai/team_start.rs, ai/spawn.rs (rider 1), and session_tests.rs/ai_switch_tests.rs/ai_team_tests.rs (tests).

## New states
- `team_start` Vec of waits (New / Restart / Switch / Restore):
  - quit: the window drops `Pending` → rx drops → the worker's send fails and the lock drops with it.
  - tab closed while its Restart/Switch check waits: `restart_team`/`ensured` find no serial → nothing; the target hold in `Phase::Ensuring` drops with the session.
  - second Enter: "already starting".
  - the tab got a run of its own meanwhile: `restart_in` returns when it is running or a switch owns it.
  - a switch dropped meanwhile: `ensured` acts only on `Phase::Ensuring`.
  - error halfway: one notice per path (tests with a symlinked team folder for restart, switch, restore).
  - a check that never returns (hung FS): the tab stays waiting (switch busy, Enter → "already"). The "checking" notice says so after 300 ms. There is no timeout, as in T4a's launch.
- Restore wait: the session file keeps the tab while it waits (`capture` inserts it). A failed check drops it like any refused tab.

## Out of scope noticed
- None new.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| off-thread copy check + lock lifetime | ai/team_start.rs (T4a launch), team::ensure_locked (T3) | generalised `launch` into `check(app, Then)`; same thread, mpsc, poll |
| argv for a team run | spawn::kind_args (T4a) | reused unchanged apart from `--` |
| restart / switch / restore start logic | mod.rs restart, switch.rs start, restore.rs restore | split out `restart_in`, `run`, `reopen` with a `kind` parameter; no copy of the logic |
| switch test harness | ai_switch_tests.rs Env/AGENT | added `Env::open_team` |
| fake claude with a limit screen | qa-artifacts/A4a/qp/fakebin/claude | copied to qa-artifacts/T4b-team/fakebin, with "bye" and `|`-joined argv |
| pty replay | qa-artifacts/T4a-team/replay.py | adapted into qa-artifacts/T4b-team/replay.py |

## Whole crate + guard
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` (crate.log): lib `1654 passed; 0 failed; 7 ignored`. desktop_cli 3, login_helper 4, remote_guard 7, statusline_helper 4, team_content 3: all ok. `crate exit=0`.
- Guard exactly as given: `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` (guard.log) → `Finished dev profile ... in 52.73s` / `guard exit=0`.
- rustfmt ran only on the 10 changed .rs files. git status after: only the 12 task files are modified.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (pack) | pass | scope = T4b row + its riders; notes kept from the start with progress lines (BASE-19); red proofs with cp/cmp restore, `RESTORED` ×9 (BASE-51, red.log); formatter only on my files (BASE-38); guard run exactly as given (BASE-25); long runs in the background with no wait loop (BASE-14); stopped nothing but my own vr-ide child in the replay, no pkill (BASE-15); no sub-agents (BASE-18); no installs (BASE-17); reuse table + capabilities.md entry (BASE-16); one test per entry path: switch, restore, Enter-restart, fallback-to-new, fresh (BASE-23); no staging, no commits |
| BASE-54 | pass | scratch only in qa-artifacts/T4b-team/; builds in the worktree's own target; tests use tempdirs; the replay uses a throwaway HOME/XDG/VR_IDE_STATE_DIR under qa-artifacts; the real state dir and real claude were never used |
| COST (pack) | pass | related run direct (582 tests, 15 s); whole crate once and guard once via run-heavy; no snapshot changes (COST-15 n-a); scripts are files, no python heredocs (COST-8); fake under qa-artifacts, nothing written to $TEAM_TOOLS (COST-13); nothing left running (replay: "left running under <T>: none") |
| AC-T3 | pass | argv proofs per path: switch (a_team_tab_switches_with_the_plugin_dir…, replay start 2), restore (restore_reopens_a_team_tab…, replay start 3), Enter-restart (enter_restart_of_a_team_tab…, replay start 4), fallback-to-new (a_team_tab_switching_without_an_id…, restore_of_a_team_tab_without_an_id…), fresh (enter_restart… third run). The skill call in a real claude is T6 |
| AC-T7 | pass | enter_restart_of_an_ordinary_tab_gets_no_plugin_dir; restore test tabs 0/2/3 (ordinary, kind "x", gemini "team") get no `--plugin-dir`; the existing ordinary switch/restore tests pass in the crate run |
| SEC-T8 | pass | the path comes only from `ensure_locked` on every start (`team_start::finish` → `&Path` to the dispatch); never stored or read from the file: the_ai_kind_loads… (hand-written plugin_dir/args ignored and dropped); each replay start shows exactly one `--plugin-dir <state>/team/<hash>/vr-team` pair |
| SEC-T9 | pass | session.rs `kind` + sanitize; a_team_tab_is_saved_with_its_kind_only (round-trip, no path/flag/prompt); the_ai_kind_loads… (old file → ordinary, "x" → ordinary); replay session file holds only `kind = "team"` |
| SEC-T11 | pass | prompt only for Start::Mode(New): by-id switch/restore/restart have no prompt (tests + replay starts 2–4); fallback-to-new and fresh have the prompt; red prompt-on-id-resume; `--` rider: team_argv_puts_the_prompt_after_a_double_dash… (red no-double-dash). claude without accounts and without an id keeps `--continue` (D5), see Deviations |
| USER-7 | pass | replay.py on the worktree debug build, fake claude with claude 2.1.332's limit screen (A4a fake): /team → limit → switch → `--session` restore → Enter-restart (replay.log) |

Counts: 10 pass, 0 n-a, 0 fail. Nothing left running.
- [r1] fix round 1: restore_pos ordering, busy retry/keep, tests for waiting-check guards added; compiling

## Fix round 1 (review_T4b-team.md, base dfbf5b8)
1. [major] waiting-check guards untested: **fixed**. New tests:
   - closing_a_team_tab_while_its_restart_check_waits_starts_nothing (ai_team_tests). Two tabs; the team lock is held so the check waits; the team tab is closed. Result: nothing starts (start log stays at 2), the ordinary tab now at its place is untouched, the lock is free.
   - closing_a_team_tab_while_its_switch_check_waits_starts_nothing (ai_switch_tests). Result: no "start personal"; work and personal can both be held exclusively; the team lock is free.
   - a_late_restart_answer_never_replaces_a_running_team_run (the same pid).
   - a_late_switch_answer_leaves_a_switch_in_another_phase_alone (`ensured` during Phase::Starting: the watch goes on, the continue prompt is typed once, no second run).
   - dropping_the_waiting_checks_frees_the_team_lock (team_start cleared as quit does → the worker lets the lock go, nothing starts).
2. [minor] restore order: **fixed**. `AiSession.restore_pos` holds each restored tab's place in the saved list. A team tab that lands later goes in before the first tab saved after it; tabs opened since come last. `capture` puts waiting and kept entries back by the same rule. `Reopen.index` became `pos`. Test: restored_team_tabs_keep_their_saved_order_whatever_order_their_checks_answer_in. Saved [a team, b team, c], b answers first (`team_start::finish_first`, cfg(test)): the tabs are [b, c] and the save is [a, b, c]; after a lands, the tabs are [a, b, c].
3. [minor] Busy at restore: **fixed**. A Busy answer re-runs the check once (`Reopen.tries`, `BUSY_TRIES = 2`). A second Busy keeps the entry in `AiPanel.restore_kept`, which `capture` writes back at its place. One warning: "Not reopened: claude (another vr-ide is removing old team copies); kept in the session for the next start". Tests: a_saved_team_tab_whose_check_stays_busy_is_kept_for_the_next_start, a_saved_team_tab_reopens_when_its_second_check_is_no_longer_busy.

### New states (round 1)
- `restore_kept`: written back on every save while the window lives. It is never retried in this window (the next `--session` start retries). Quit: nothing to stop.
- The busy retry is one more check thread with the same lifetime rules as any other (quit drops it, which drops the lock). A tab closed meanwhile does not apply: the restore has no tab yet.
- `restore_pos`: set only by restore; `None` for tabs opened later.

### Files changed in round 1
crates/vr-ide/src/ai/mod.rs (`AiSession.restore_pos`, `AiPanel.restore_kept`), ai/restore.rs (capture order, `reopen` -> bool, `reopened` busy/order), ai/team_start.rs (`Reopen.pos/tries`, busy flag to `reopened`, cfg(test) `finish_first`), ai_team_tests.rs, ai_switch_tests.rs.

### Commands (trimmed)
- Red proofs: qa-artifacts/T4b-team/r1/red.sh → r1/red.log. Each file was copied to r1/, restored with cp and checked with cmp (`RESTORED` ×7):
  - restart-team-uses-active → closing_a_team_tab_while_its_restart_check_waits_starts_nothing FAILED
  - ensured-no-phase-check → a_late_switch_answer_leaves_a_switch_in_another_phase_alone FAILED
  - restart-in-no-running-guard → a_late_restart_answer_never_replaces_a_running_team_run FAILED
  - restore-order-by-index → restored_team_tabs_keep_their_saved_order… FAILED
  - busy-not-kept → a_saved_team_tab_whose_check_stays_busy… FAILED
  - busy-no-retry → a_saved_team_tab_reopens_when_its_second_check… FAILED
  - kept-not-written → a_saved_team_tab_whose_check_stays_busy… FAILED
- Related: `cargo test -p vr-ide --lib -- ai_team ai session` → `ok. 590 passed; 0 failed` (r1/related.log)
- Whole crate: `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` → lib `1662 passed; 0 failed; 7 ignored`, all integration tests ok, `crate exit=0` (r1/crate.log)
- Guard: `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` → `Finished dev profile ... 6.74s`, `guard exit=0` (r1/guard.log)
- rustfmt ran only on the 5 changed .rs files.

### Rule compliance (rows touched)
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | one test per guard path; red ×7 RESTORED (BASE-51, r1/red.log); guard exact (BASE-25); long runs in the background (BASE-14) |
| COST | pass | related run direct; crate and guard once via run-heavy; nothing left running |
| AC-T3 | pass | restore keeps team tabs through a busy start and in saved order (tests above) |
| SEC-T8 | pass | late or orphaned answers spawn nothing (close / late tests); lock freed when checks are dropped |
| SEC-T9 | pass | kept entries write back the saved entry unchanged (kind only) |

## Copy fix (after round 1 approval)
- The Busy-restore warning no longer blames another vr-ide. At a `--session` start the usual cause is this window's own cleanup. Before this fix the warning was a hard-coded English `format!` in ai/restore.rs, not a catalog entry. It is now the catalog key `team.restore_kept`:
  - en: "Not reopened: {who} (old team copies are being removed); kept in the session for the next start"
  - vi: "Chưa mở lại: {who} (các bản sao nhóm cũ đang được xóa); được giữ trong phiên cho lần khởi động sau"
- Test updated: a_saved_team_tab_whose_check_stays_busy_is_kept_for_the_next_start asserts the new en text.
- Files: crates/vr-ide/src/ai/restore.rs, i18n/en.toml, i18n/vi.toml, ai_team_tests.rs. rustfmt ran on restore.rs only.
- `cargo test -p vr-ide --lib -- ai_team` → `test result: ok. 27 passed; 0 failed` (qa-artifacts/T4b-team/r1/copy-related.log). Extra: `-- i18n` → `ok. 30 passed` (catalog en/vi key parity).
- Guard: `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` → `Finished dev profile ... 3.78s` / `guard exit=0` (r1/copy-guard.log).
