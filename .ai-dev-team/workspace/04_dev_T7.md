# T7 AI tab right-click: switch account + full usage

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-aba021e741a8ed6f1, branch worktree-agent-aba021e741a8ed6f1 (fast-forwarded b90dac5 -> 711d74e master, it was 17 commits behind).

## Progress
- read: started
- read: switch.rs, ai/mod.rs, ui/ai_view.rs, explorer_menu (menu pattern), usage.rs (/ai usage), tests helpers — done
- red tests written: ui/tests/ai_view_tests.rs (4 ai_tab_menu_* tests), ai_switch_tests.rs (3 menu_switch_* tests)
- code: ai/tab_menu.rs (new), ai/switch.rs (to_account, take, manual Pending), ai/usage.rs (reports_usage, window_texts), ai/mod.rs (menu/account_usage fields, routing, right-click), commands/dialog.rs (SwitchAiAccount), ui/ai_view.rs (render_menu); first green run started
- guard rerun after ENOSPC: started (leader freed space)
- first guard run died with ENOSPC (disk full) while compiling `gtk`; leader freed space; full evidence run (qa-artifacts/T7/run.sh) rerun — all green
- notes written; nothing left running

## Files changed
- `crates/vr-ide/src/ai/tab_menu.rs` (new): AI tab right-click menu — `Row::{Info, Rule, Account{name,current,usage}, Rename, Close}`, `Menu`, open/keys/mouse, switch confirm while the agent is busy.
- `crates/vr-ide/src/ai/switch.rs`: `pub fn to_account(app, i, to: Option<String>, now) -> Result<(), String>` (manual switch through the automatic switch's steps), manual `Pending`.
- `crates/vr-ide/src/ai/usage.rs`: `reports_usage(tool)`, `window_texts(&Usage, now, &Zone)` (shared with `/ai usage`).
- `crates/vr-ide/src/ai/mod.rs`: `AiPanel.menu: Option<tab_menu::Menu>`, `AiPanel.account_usage: BTreeMap<String, Usage>`, key/mouse routing, right-click on a tab.
- `crates/vr-ide/src/commands/dialog.rs`: `DialogAction::SwitchAiAccount`.
- `crates/vr-ide/src/ui/ai_view.rs`, `crates/vr-ide/src/ui/mod.rs`: `render_menu`.
- Tests: `crates/vr-ide/src/ui/tests/ai_view_tests.rs` (`ai_tab_menu_lists_usage_and_accounts`, `ai_tab_menu_usage_has_reset_times`, `ai_tab_menu_tools_without_usage_or_accounts`, `ai_tab_menu_keys_and_mouse`), snapshots `ai_tab_menu_{120x40,80x24,40x12}.snap`; `crates/vr-ide/src/ai_switch_tests.rs` (`menu_switch_restarts_the_tab_on_the_chosen_account`, `menu_switch_asks_while_the_agent_is_busy`, `menu_switch_of_an_exited_tab_and_a_refused_target`).

## Commands (via run-heavy.sh; full logs in qa-artifacts/T7/)
- `cargo test -p vr-ide --lib -- ai_tests:: ai_account_tests:: ai_switch_tests:: ai_view_tests::` → `test result: ok. 115 passed; 0 failed; 0 ignored; 1103 filtered out` (related exit 0)
- `cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings` → Finished, exit 0
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → Finished in 45.33s, exit 0
- Only manifest-level `cargo::unused_dependencies` warnings remain (vr-fs, vr-git, vr-ide, vr-proto, vr-remote, vr-server, vr-term); pre-existing — T7 changes no Cargo.toml. Out of scope.
- Red phase evidence: qa-artifacts/T7/red-compile.txt.

## Reuse
| Need | Reused | Notes |
|---|---|---|
| Menu pattern | explorer context menu | same open/keys/mouse shape |
| Switch steps | `ai::switch` automatic switch | `to_account` drives the same steps |
| Usage text | `ai::usage` (`/ai usage`) | `window_texts` extracted and shared |
| Confirm dialog | `ui::dialog::ConfirmDialog` | busy-agent confirm |

- red proof done: M1 -> menu_switch_asks_while_the_agent_is_busy FAILED, M2 -> menu_switch_restarts_the_tab_on_the_chosen_account FAILED; restored, cmp identical, 3/3 green
- related set completed from `rule-checks.sh related-tests T7` (qa-artifacts/T7/related-tests.txt): related2.sh green
- compliance table rewritten per the DONE gate (2026-11-28 13:35:51)
- ID check: 51 BASE + 21 COST + AC-12 + AC-13 each listed once (74); `rule-checks.sh guard-line` -> `BASE-25 ok`; nothing left running

## Red proof of the menu switch (BASE-3, BASE-51) — qa-artifacts/T7/mutate.sh
Each mutation was made on the project file after `cp` to `qa-artifacts/T7/<file>.copy`, undone with `cp` back, then `cmp`; the copies were deleted afterwards (BASE-46, no source copies kept in qa-artifacts; the earlier `switch.rs.orig` copy was deleted too).
- M1 `crates/vr-ide/src/ai/tab_menu.rs:314` `if !busy {` -> `if true {` (never ask): `menu_switch_asks_while_the_agent_is_busy ... FAILED` — `panicked at crates/vr-ide/src/ai_switch_tests.rs:1837:33: a busy agent asks`; `test result: FAILED. 2 passed; 1 failed` (mut1 exit 101). `cmp crates/vr-ide/src/ai/tab_menu.rs qa-artifacts/T7/tab_menu.rs.copy` -> identical.
- M2 `crates/vr-ide/src/ai/switch.rs:501` `if s.running() {` -> `if false {` (old run not ended): `menu_switch_restarts_the_tab_on_the_chosen_account ... FAILED` — `timed out: switch; ... log ["start work", "start work"]`; `test result: FAILED. 2 passed; 1 failed` (mut2 exit 101). `cmp crates/vr-ide/src/ai/switch.rs qa-artifacts/T7/switch.rs.copy` -> identical.
- Restored: `cargo test -p vr-ide --lib -- ai_switch_tests::menu_switch_` -> `test result: ok. 3 passed; 0 failed` (restored exit 0).
- Original red phase (tests before code): qa-artifacts/T7/red-compile.txt — `error[E0432]: unresolved import crate::ai::tab_menu`, 13x `no field menu on type ai::AiPanel`, `no field account_usage`.

## Related set (COST-10) — `rule-checks.sh related-tests T7`
- Run: ai_view_tests, ai_switch_tests (+ ai_tests, ai_account_tests) -> 115 passed (related.full); `ui::tests::ai_changes_view_tests::`, `ui::tests::preview::` -> `19 passed; 0 failed`; `--test desktop_cli --test login_helper --test statusline_helper` -> 3 + 6 + 4 passed (related2.full, both exit 0). Snapshots `ai_tab_menu_*.snap` are checked by ai_view_tests.
- Not run: `crates/vr-git/tests/{bench,read,security,worker}.rs`, `crates/vr-term/tests/*.rs` — listed only because they contain the common words `mod` / `usage` / `switch` / `dialog` (the stems of the changed files); vr-git and vr-term do not depend on vr-ide, so no T7 change can reach them.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-12 | pass | `ai_switch_tests::menu_switch_restarts_the_tab_on_the_chosen_account` (tab resumes by id `--resume <ID>` on the chosen account, label `claude@personal`, tab bar ` 1 claude@personal`, other tab's pid and account unchanged, back to default too); `menu_switch_asks_while_the_agent_is_busy` (D14 ask, Cancel keeps, Switch moves); `menu_switch_of_an_exited_tab_and_a_refused_target`; mouse: `ai_view_tests::ai_tab_menu_keys_and_mouse` and the `right_click_tab` helper (ai_view_tests.rs:755, a right-click on the drawn tab) — window and --tui both feed `App::handle_mouse` through the shared `event_loop::run` (event_loop.rs:318) |
| AC-13 | pass | `ai_view_tests::ai_tab_menu_lists_usage_and_accounts` (tab usage at top, accounts with current mark and last known usage), `ai_tab_menu_usage_has_reset_times` (both windows, percent, reset times via `usage::window_texts`, the same function `/ai usage` uses), `ai_tab_menu_tools_without_usage_or_accounts` (codex: "does not report usage"); snapshots `ai_tab_menu_{120x40,80x24,40x12}.snap` |
| BASE-1 | pass | diff = 8 modified + 1 new file under `crates/vr-ide/src/{ai,commands,ui}` and their tests (Files changed); pre-existing unused-dependency warnings left, noted as out of scope |
| BASE-2 | pass | D14/D15 followed as written: menu rows Info/Rule/Account/Rename/Close, switch through the automatic switch's steps (`switch::to_account`, switch.rs:470); no contract changed |
| BASE-3 | pass | red-compile.txt (tests before code) + mutation red proof M1/M2 above |
| BASE-4 | pass | trimmed output in Commands, Red proof and Related set |
| BASE-5 | pass | every test/clippy run through run-heavy.sh (run.sh, mutate.sh, related2.sh); no server, watcher or browser started |
| BASE-6 | pass | code, comments and notes in English; comments explain why (e.g. switch.rs:484 "Another account reads the shared history only…") |
| BASE-9 | pass | menu input bounded to drawn rows; a target that cannot be held is refused before the run is touched (`menu_switch_of_an_exited_tab_and_a_refused_target`, SEC-28 path); account names come only from `accounts::for_tool` (switch.rs:493 "no such account") |
| BASE-10 | pass | only the related set + profile guard ran; no whole-suite run |
| BASE-11 | pass | own isolated worktree; no stash/checkout/restore/reset; mutations undone by `cp` (Red proof) |
| BASE-14 | pass | run.sh, mutate.sh, related2.sh each ran as one background task; turn ended until notified; no sleep/Monitor |
| BASE-15 | pass | no process killed; only own background tasks, all finished by themselves |
| BASE-16 | pass | `## Reuse` table; capabilities.md gained the T7 line |
| BASE-17 | pass | nothing installed; ENOSPC reported to the leader, who freed space |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress lines above, one per step |
| BASE-23 | pass | entry paths: right-click on the tab (`right_click_tab`, `ai_tab_menu_keys_and_mouse`), keys inside the menu (`ai_tab_menu_keys_and_mouse`), idle / busy / exited tab (three `menu_switch_*` tests); window and --tui share one event path (event_loop.rs:318) |
| BASE-24 | pass | `git diff --cached --stat` empty; no git add/commit/stash |
| BASE-25 | pass | profile guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> Finished in 45.33s, `guard exit 0` (guard.full) |
| BASE-32 | pass | D14 (ask while busy, same path as auto switch, no rows for tools without accounts) and D15 (usage on top, account usage, one row for tools without usage) — tests in the AC-12 / AC-13 rows |
| BASE-46 | pass | runs made after the last code change on the uncommitted tree on top of 711d74e; qa-artifacts holds logs and scripts only, source copies deleted |
| BASE-51 | pass | mutate.sh: `cp` copy before each mutation, `cp` back, `cmp` identical for tab_menu.rs and switch.rs (mut1.full, mut2.full) |
| COST-1 | pass | heavy runs via run-heavy.sh; related runs named test modules / `--test` targets |
| COST-3 | pass | no polling; background tasks with completion notification |
| COST-4 | pass | no full-suite run |
| COST-8 | pass | edits with Edit/Write (new files) and `sed -i` on one line of one file only inside mutate.sh; no `python3 -` heredocs |
| COST-9 | pass | nothing left running: every background task finished |
| COST-10 | pass | `rule-checks.sh related-tests T7` output in qa-artifacts/T7/related-tests.txt; all vr-ide hits run (Related set) |
| COST-13 | pass | scripts and logs under qa-artifacts/T7/ (run.sh, mutate.sh, related2.sh) |
| COST-15 | pass | ai_tab_menu snapshots generated once after the code was final; listed for the reviewer: `ai_tab_menu_{120x40,80x24,40x12}.snap` |
| COST-16 | pass | full output in qa-artifacts/T7/*.full; only summary lines read |

n-a: BASE-7 (no commit in this task) · BASE-8 (no dependency change; no Cargo.toml touched) · BASE-12 (nothing written outside this repo) · BASE-13 (no untracked file deleted except own copies listed above; no shared environment, no .env) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new secret/env/table/route/config name) · BASE-26 (not a rewrite) · BASE-27 (tests use temp state folders, no shared data) · BASE-28 (no third-party code) · BASE-29 (no browser session) · BASE-30 (no browser/flow check on a shared app) · BASE-31 (no container) · BASE-33 (no other system relied on) · BASE-34 (no step blocked except a refused heredoc command; rewritten with Write, same effect not forced) · BASE-35 (no USER rule applies: no new keybinding or mockup; menu keys only inside the open menu) · BASE-36 (stays in vr-ide's AI panel scope) · BASE-37 (not a runtime defect fix) · BASE-38 (no formatter run; fmt --check only) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no credentials) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no fake data adapter in this TUI) · BASE-45 (AC-12, AC-13 in 01_spec.md:57-58 as briefed — verifier rule) · BASE-47 (not a fix of a computed value) · BASE-48 (no machine state claimed) · BASE-49 (no program probed with --help) · BASE-50 (verifier rule) · COST-2 (developer ran only its own tests) · COST-5 (no browser/server/emulator started) · COST-6 (no audit; snapshots of the changed menu only) · COST-7 (no API/DOM read) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI/deploy wait) · COST-17 (no merge conflict in snapshots) · COST-18 (no full-suite run) · COST-19 (no qc check set yet: first round) · COST-20 (no re-check) · COST-21 (qc rule)
- quick pass 1: started (answer_switch/answer_close run-changed notice; D58 scroll offset)
- quick pass 1: red tests written (menu_switch_answered_after_the_run_changed, menu_close_answered_after_the_run_changed, ai_tab_menu_scrolls_to_the_selected_row_on_a_short_screen); red run started
- quick pass 1: code done (answer_switch/answer_close by serial + notice; CloseAiSession{serial,pid}; Menu.top + visible(); render skip(top)); green run started
- quick pass 1: green (61 passed), guard exit 0, no snapshot changed; notes written (2026-11-28 14:07:24); nothing left running

## Quick pass 1
Two minors from the leader's quick pass, each with a test seen red first.

### 1. Switch / Close answered after the run changed
- `crates/vr-ide/src/ai/tab_menu.rs` `answer_switch`: finds the session by serial; a run that replaced the one asked about (running, other pid) -> notice `<label>: its run changed; not switched`; a run that simply ended -> switched (an exited tab needs no asking, as `ask_switch`); a closed session -> nothing.
- `crates/vr-ide/src/ai/mod.rs` `answer_close(app, serial, pid)`: same treatment, notice `<label>: its run changed; not closed`, an ended run is closed. `close_asking` now sends `DialogAction::CloseAiSession { serial, pid }` (`crates/vr-ide/src/commands/dialog.rs`; only producer and consumer, grep done).
- Tests (`crates/vr-ide/src/ai_switch_tests.rs`): `menu_switch_answered_after_the_run_changed`, `menu_close_answered_after_the_run_changed` (helpers `rerun` = hang up + Enter restart with a new pid, `ask_busy_switch`).

### 2. D58 — the menu scrolls on a short screen
- `Menu.top` + `Menu::visible()`; `Menu::place` scrolls so `selected` is always among the drawn rows; `row_at` adds `top` (the pointer picks the drawn row); `crates/vr-ide/src/ui/ai_view.rs` `render_menu` draws `rows.skip(top).take(visible)`.
- Test (`crates/vr-ide/src/ui/tests/ai_view_tests.rs`): `ai_tab_menu_scrolls_to_the_selected_row_on_a_short_screen` — 40x12, five claude accounts (default, alpha, beta, personal, work), Down x12: each step the selected row is drawn and highlighted, all of default/alpha/beta/personal/Rename…/Close reached; hovering each drawn row selects that row.

### Red (qa-artifacts/T7/qp1-red.full)
`env -u BROWSER cargo test -p vr-ide --lib -- ai_switch_tests:: ai_view_tests::` (via run-heavy.sh):
- `menu_switch_answered_after_the_run_changed ... FAILED` — ai_switch_tests.rs:1928, notices `[]`
- `menu_close_answered_after_the_run_changed ... FAILED` — ai_switch_tests.rs:1959, notices `[]`
- `ai_tab_menu_scrolls_to_the_selected_row_on_a_short_screen ... FAILED` — `step 5: Close not drawn: [..., "● work 5h 63% · wk 41%", "Rename…"]`
- `test result: FAILED. 58 passed; 3 failed` (exit 101)

### Green (qa-artifacts/T7/qp1-green.full, qp1-guard.full)
- same command -> `test result: ok. 61 passed; 0 failed; 0 ignored; 1160 filtered out` (exit 0)
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> `Finished`, `guard exit 0`
- Snapshots: the three `ai_tab_menu_*` snapshots still match (the first account is selected on open, so `top` stays 0); no `.snap.new`, nothing to regenerate.
- capabilities.md: the `CloseAiSession` entry updated to `{serial, pid}`.

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-12 | pass | the three earlier `menu_switch_*` tests + `menu_switch_answered_after_the_run_changed` green (qp1-green.full) |
| AC-13 | pass | `ai_tab_menu_*` tests and snapshots green; D58 test shows every row on a 40x12 screen |
| BASE-1 | pass | only tab_menu.rs, ai/mod.rs, commands/dialog.rs, ui/ai_view.rs and the two test files changed in this pass |
| BASE-2 | pass | `CloseAiSession` producer/consumer only inside vr-ide (grep: ai/mod.rs, commands/dialog.rs) |
| BASE-3 | pass | Red section above |
| BASE-4 | pass | Red / Green sections |
| BASE-5 | pass | runs through run-heavy.sh (qp1.sh, qp1-guard.sh) |
| BASE-6 | pass | English why-comments (`Menu.top`, `answer_switch`, `answer_close`) |
| BASE-10 | pass | only the command the leader gave + guard |
| BASE-14 | pass | each run one background task, turn ended until notified |
| BASE-19 | pass | Progress lines for start, red tests, code, green |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-32 | pass | D58 kept: selected row always drawn, no hidden selectable row (D58 test) |
| COST-1, COST-3, COST-4 | pass | run-heavy.sh, no polling, no full suite |
| COST-9 | pass | nothing left running |
| COST-15 | pass | snapshots checked once on the final code; none changed |
| COST-16 | pass | full logs in qa-artifacts/T7/qp1-*.full, summary lines read |

n-a (this pass): every other BASE / COST ID keeps its reason from the main table above (no commit, no dependency, no outward write, no browser, no schema, no fake adapter, no qc check set) · BASE-51 (no experiment edit in this pass: tests written before the code)
