# A3 Bug: AI account added in the AI panel shows only in the workspace it was added from
Worktree: .claude/worktrees/a3 (branch a3-task from master 6d9a1e7). Mode BUG, side fe.

## Progress
- start: notes created; reading code (ai/accounts.rs, ai/mod.rs, tab_menu.rs, ui/ai_view.rs), A1 notes, D63/D64.
- read: storage is global (`<state_dir>/accounts/` + `<state_dir>/ai-accounts`, state_dir = vr_config::state_dir(), same for every window); tab menu, /ai completion read it live on open; the picker (`ai::picker::Picker`) copies the account rows at build time and is only rebuilt on ai.new / ctrl+F12 / hide of the empty state — hypothesis: other windows keep a stale picker.
- before build started (qa-artifacts/A3/build-before.out); repro driver qa-artifacts/A3/repro.py (two --tui windows, one throwaway state, fake claude qa-artifacts/A3/fakebin/claude copied from A1)
- before repro (qa-artifacts/A3/t-before/result.txt): ws1 adds gamma -> index `gamma claude`; ws2's open picker (empty state) still `claude / + Add account…` after 2.5 s (no gamma); after Esc + F12 in ws2 gamma shows; ws2 picker tab (next to claude@gamma) after ws1 adds delta: still only gamma. Confirmed: the open picker is a snapshot.
- red test: ai_account_tests::an_open_picker_follows_accounts_of_other_windows fails `left: ["own", "+"] right: ["work", "+"]` (empty state). base copy qa-artifacts/A3/ai_account_tests.rs.base
- code: ai/picker.rs `StoreStamp`, `store_stamp(state)`, `STORE_CHECK` (1 s), `Picker::{stamp, checked}`, `sync(app, now)`; event_loop.rs background_pass calls `ai::picker::sync`. Red test now green; `cargo test -p vr-ide ai` 383 passed.
- after build + repro + event_loop tests running in background (qa-artifacts/A3/{build-after.out,repro-after.out,test-event-loop.out})
- after repro (qa-artifacts/A3/repro-after.out, t-after/): ws2 shows gamma with no key pressed: True (before: False); ws2 picker tab shows delta with no key: True (before: False); event_loop:: 17 passed.
- guard + whole package running in background (qa-artifacts/A3/{guard.out,test-pkg.out})
- guard exit 0; `cargo test -p vr-ide` (run-heavy) exit 0. Cleanup: pre-edit copies and bin-before deleted; bin-after kept for qc.

## Root cause
Accounts were already stored globally: `<state_dir>/accounts/<name>/` + the `<state_dir>/ai-accounts` record, `state_dir` = `vr_config::state_dir()` for every window (crates/vr-ide/src/app.rs:404,428). The tab menu and `/ai @` completion read it each time they open. The AI picker (`ai::picker::Picker`) copies the account rows once, in `Picker::build`, and nothing rebuilt it except actions in its own window (ai.new / ctrl+F12, hiding the empty state, add/remove inside that window). An account added (or removed) in another window, i.e. another workspace, never reached a picker that was already open there — the empty-state picker shown in the panel or a picker tab next to sessions stays as it is for as long as the panel lives. So the account looked like it existed only in the workspace it was added from.

## Fix
- crates/vr-ide/src/ai/picker.rs: `StoreStamp` / `store_stamp(state)` (symlink_metadata of the `ai-accounts` record and the `accounts/` folder: dev, inode, size, mtime, ctime; nothing inside account folders is read, SEC-16); `Picker::{stamp, checked}` (stamp taken in `build` before the rows are read); `STORE_CHECK` = 1 s; `sync(app, now)`: at most once per STORE_CHECK, when the stamp changed the rows are rebuilt with `Picker::build`, the selected row (same tool + account, or the same Add row; else the first start of that tool), the add-account name field, the folder step, the second step and `back` are kept. Returns true when the rows changed (redraw).
- crates/vr-ide/src/event_loop.rs: `background_pass` calls `ai::picker::sync` each loop pass (the loop wakes every 50 ms at least), so the TUI and the window frontend both get it.
- Not touched: ai/mod.rs, switch.rs, limits.rs, attention.rs, spawn.rs (A2's files), tab_menu.rs, ui/ai_view.rs (both already read the store on open).
- Cost: two `lstat` calls a second, only while a picker exists.

## Tests
- Added `ai_account_tests::an_open_picker_follows_accounts_of_other_windows` (+ helper `claude_rows`): the empty-state picker shows an account created through the store only (as another window does) after a loop pass ≥ 1 s later and not at 0.5 s; a picker tab next to a session with the codex add field open (text "x") takes in an account added and one removed elsewhere, keeps selection on codex's Add row, the field text and `back`; when the last account is removed elsewhere claude's own config row comes back (D63).
- Red before the code: `assertion left == right failed: empty state  left: ["own", "+"]  right: ["work", "+"]`.
- Green: `cargo test -p vr-ide --lib an_open_picker_follows` → 1 passed.

## Commands run + results (trimmed)
- `cargo test -p vr-ide ai` → `test result: ok. 383 passed; 0 failed` (lib), other targets 0 tests.
- `cargo test -p vr-ide --lib event_loop::` → `ok. 17 passed; 0 failed` (qa-artifacts/A3/test-event-loop.out).
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` → lib `ok. 1301 passed; 0 failed; 7 ignored`, integration targets ok (3, 4, 4 passed), exit 0 (qa-artifacts/A3/test-pkg.out).
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile ... guard exit 0` (qa-artifacts/A3/guard.out).
- `rustfmt --edition 2024` on the three changed files only.

## Repro on a real build (BASE-37)
Driver `qa-artifacts/A3/repro.py <bin> <label>`: two `vr-ide --tui` processes (workspaces ws1, ws2) in PTYs 120x40, one throwaway state (VR_IDE_STATE_DIR, HOME, XDG_* under t-<label>/), fake claude on PATH (qa-artifacts/A3/fakebin/claude). Both open F12; ws1 adds `gamma` via + Add account…; ws2 looked at after 2.5 s with no key; ws2 Esc + F12; ws2 starts claude@gamma + ctrl+F12 picker tab; ws1 adds `delta`; ws2 looked at after 2.5 s with no key.
| step | before (bin from master 6d9a1e7, t-before/) | after (bin-after, t-after/) |
|---|---|---|
| ws2 open empty-state picker shows gamma, no key | False | True |
| ws2 after Esc + F12 shows gamma | True | True |
| ws2 open picker tab shows delta, no key | False | True |
Screens: t-{before,after}/w2-03-picker-no-key.txt, w2-07-picker-tab-after-delta.txt; result.txt per run. Both vr-ide processes quit by ctrl+q/SIGTERM and were reaped by the driver.

## Deviations
- The brief's guessed files (tab_menu.rs, ui/ai_view.rs, ai/mod.rs) needed no change; the cause is in ai/picker.rs, wired from event_loop.rs.

## Out-of-scope noticed
- An open tab right-click menu is a snapshot too, but it is rebuilt on every right-click and closes on any other action, so it is not stale in practice; not changed.
- An open second/folder step for an account removed elsewhere stays until Enter, which then fails with the existing "account not recorded; add it again" error (ready() check) — no data risk.

## New states
- `Picker.checked` / `stamp` (cached value). Quit/Esc: the picker is dropped as before. A second window writing at the same time: the record is written under the index lock with a rename, so a read sees the old or new record; a missed change in between is caught by the next check (stamp taken before the rows). Hung file system: `lstat` of the state folder (local, the same folder the app already reads on every picker build) — not a new kind of call. Input changing: the name field text and selection are kept (test).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| account list for a tool | capabilities.md (A1/T8), ai/accounts.rs | reused `accounts::for_tool` through `Picker::build` (unchanged) |
| rebuilding the picker | ai/mod.rs `rebuild_picker` | not reused: it drops the add field / steps and lives in A2's file; `sync` keeps them and stays in picker.rs |
| store paths | accounts.rs | reused `accounts::INDEX_FILE`, `accounts::accounts_dir` |
| per-pass hook | event_loop.rs `background_pass` | reused (same place as limits::check / switch::tick) |
| PTY repro | qa-artifacts/A1/repro.py | adapted into a two-window `Win` class (qa-artifacts/A3/repro.py); fake claude copied from A1 |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | git diff --stat: ai/picker.rs, ai_account_tests.rs, event_loop.rs only |
| BASE-3 | pass | red output above before picker.rs/event_loop.rs changed; then green |
| BASE-4 | pass | trimmed outputs above; logs in qa-artifacts/A3/ |
| BASE-5 | pass | builds and the package run via run-heavy.sh; the ai filter and event_loop:: runs direct as the brief says; nothing left running |
| BASE-6 | pass | English; comments say why (picker.rs STORE_CHECK/StoreStamp/sync docs), no bug history |
| BASE-7 | pass | no commit (brief: no git commit/stage) |
| BASE-9 | pass | no new input; stat only of the record and folder, account folders' contents never read (SEC-16) |
| BASE-10 | pass | related: ai filter, event_loop::, whole package once at the end as the brief asks |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-13 | pass | only my own qa-artifacts/A3 copies removed (pre-edit copies, bin-before) |
| BASE-14 | pass | builds/guard/package ran as background tasks; turn ended while waiting |
| BASE-15 | pass | no process stopped other than the two vr-ide the driver started (ctrl+q, SIGTERM, waitpid) |
| BASE-16 | pass | ## Reuse table; capabilities.md line added |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first; progress lines after each step |
| BASE-22 | pass | names follow neighbours (`STORE_CHECK` like `JOB_WAIT`, `sync` like `limits::check`/`switch::tick`) |
| BASE-23 | pass | both picker forms covered (empty state and picker tab), in the test and the real-build repro |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard exactly as written, exit 0 |
| BASE-32 | pass | D63 kept (own config offered only without accounts — last assertion of the test); D64 add flow unchanged (login tab started in ws1 in the repro, starts.log); D79/A2 files untouched |
| BASE-35 | pass | USER-7 is about auto switch at limits, not touched; no AI-panel USER rule broken |
| BASE-37 | pass | before/after table above, two windows on a real build |
| BASE-38 | pass | rustfmt on the 3 changed files only |
| BASE-46 | pass | evidence from the final code: after build made from the final diff (only test assertion added after it, re-run in the package run) |
| BASE-51 | pass | no mutation/experiment on project files (red came from the test written before the code); no copies to restore |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no sleep loops; repro driver uses select timeouts |
| COST-4 | pass | whole package run once, at the end |
| COST-5 | pass | both vr-ide and their fake claude exited (ps shows none of A3's) |
| COST-8 | pass | edits batched; Edit tool for code edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | `grep -rl picker\|event_loop` tests: ai_account_tests, ai_tests, ai_folder_tests, ui ai_view tests are in the `ai` filter; event_loop tests run |
| COST-13 | pass | scripts in qa-artifacts/A3 |
| COST-16 | pass | full outputs in qa-artifacts/A3/*.out |
| D63 | pass | test `an_open_picker_follows_accounts_of_other_windows` last step: own config row only when no named accounts |
| D64 | pass | add account still opens the tool's own login tab (repro ws1: FAKE-CLAUDE CCD=…/accounts/gamma, "Account gamma created: type /login…") |
n-a: BASE-2 (no API contract) · BASE-8 (no dependency) · BASE-12 (no other repo) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-26..31, 33, 34, 36, 39..45, 47..50 (no rewrite, shared DB, browser, container, schema, outward write, credentials, test runner settings, access rule, fake adapter, new AC, computed value, real-machine state, unknown tool, verifier role) · COST-2, 6, 7, 11, 12, 14, 15, 17..22 (no UI sweep/browser/API/e2e/CI/goldens/qc/leader items in this task)
