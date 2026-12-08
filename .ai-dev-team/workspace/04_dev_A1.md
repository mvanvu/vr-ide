# A1 Bug: AI accounts — picked account must run, remove Default, Remove account row, drop the browser login popup

Worktree: .claude/worktrees/a1-accounts (branch a1-accounts, base 152d99c).

## Progress
- read brief, common.md, board row, D63–D65
- repro harness: qa-artifacts/A1/fakebin/claude (fake claude printing CLAUDE_CONFIG_DIR)
- before-build started (qa-artifacts/A1/build-before.full); repro driver qa-artifacts/A1/repro.py written; TEAM_BIN now plugin 1.0.46
- before repro run (qa-artifacts/A1/repro.py, t-before/): vr-ide passes the right CLAUDE_CONFIG_DIR on picker start and menu switch; but the busy question appeared (Cancel preselected) and the no-id switch used `--continue`
- red tests written (ai_switch_tests, ai_account_tests, ui/tests/ai_view_tests, ai_tests); base copies in qa-artifacts/A1/*.base
- code in progress: switch.rs done (order without default, to_account D65); next: tab_menu.rs, picker.rs, mod.rs, login.rs shrink, cli.rs, main.rs, history.rs, commands/dialog.rs, Cargo, README

## Handover state (14:5x)
Root cause (vr-ide side, "picking X still runs the old account" = the tool's own config `default`, i.e. ~/.claude, the first-signed-in account):
1. Auto-switch order (`switch::order_after`) put `default` first among targets: a limit on a named account moved the tab to ~/.claude's login.
2. The picker listed `default` first and preselected it (also after add/remove via `rebuild_picker`); Enter started ~/.claude.
3. Tab-menu switch of a busy agent opened "Switch account?" with Cancel selected: Enter kept the old account (repro t-before: question asked; real claude repaints while working).
4. A switch without a known id ran `--continue`, which with the shared history picks the folder's latest conversation of any tab/account.
5. Add account depended on the embedded login window; when it failed, claude fell back to the URL in the system browser, which signs in whatever claude.ai account the browser is logged into (likely the old one) — the account folder then holds the old account's token. Not verifiable without reading account folders (forbidden); user can check with /status per account.
Plan / remaining: see Progress; tests define the behaviour (menu_switch_of_a_busy_agent_switches_at_once, menu_switch_without_an_id_starts_new_on_the_chosen_account, menu_lists_named_accounts_only, picker_groups_accounts_per_tool, add_account_creates_the_folder_and_starts_on_it (now: terminal login tab), sessions_on_accounts_get_their_own_variable_only (/ai claude refused with accounts), ai_tab_menu_removes_an_account, claude_gets_no_browser_from_vr_ide, switch.rs next_account_order_and_skips).
Login window removal plan: login.rs keeps only legacy launcher shim (DIR, BIN_DIR, LAUNCHER_PREFIX, TOOLS, tool_ok, account_ok, is_helper_browser, opener_command, run_launcher -> system opener); drop --login-window, Cargo feature login-window + wry/tao/url deps, tests/login_helper.rs window tests, AiPanel.login_display/login_warned, mod.rs login_browser/login_hint.

## Full handover (15:1x) — code NOT yet compiled; nothing running
Base copies of every file before my edits: qa-artifacts/A1/*.base (switch.rs, mod.rs, login.rs, ai_tests.rs, ai_switch_tests.rs, ai_account_tests.rs, ai_view_tests.rs) and qa-artifacts/A1/{ai_view.rs,tab_menu.rs,cli.rs,main.rs} (pre-edit copies). Delete them before hand-back (BASE-46).

### Repro (BASE-37)
- before: `python3 qa-artifacts/A1/repro.py qa-artifacts/A1/bin-before/vr-ide before` (--tui, 120x40, throwaway state in qa-artifacts/A1/t-before/, fake claude qa-artifacts/A1/fakebin/claude, starts in t-before/starts.log). Result: picker rows `default, alpha, beta, + Add account…` (default first/preselected); alpha started with CCD=<T>/state/accounts/alpha; tab menu listed `default, ● alpha, beta, Rename…, Close`; choosing beta -> `question asked: True` ("Switch account?", Cancel selected); after Switch: started with CCD=.../beta `--continue` (no id). Driver bug: step "picker again -> beta" clicked the tab label `claude@beta` instead of the picker row (fix `click()` to search rows below the tab bar, e.g. `find("   beta")`).
- after: build `cargo build -p vr-ide` via run-heavy (background), copy to qa-artifacts/A1/bin-after/, rerun repro with label `after`; expect: no default row, menu has `Remove account…`, no question, beta starts with `--resume`/New + notice, never `--continue`.
- window: no input-injection tool on this machine (no xdotool; BASE-17 forbids installing) -> mark the window replay not-run with that reason; window and --tui share `event_loop::run` / `App::handle_mouse` (as T7 noted).

### Files changed so far (worktree .claude/worktrees/a1-accounts)
- crates/vr-ide/src/ai/switch.rs: `order_after` named accounts only (default never an auto-switch target); `Pending.shared`; `to_account` D65: no refusal for unshared history, id kept only if shared+resumable, target hold+ready inline, unshared target allowed; `start()`: no id -> `Start::Mode(New)` (never `spawn::again`/--continue), `s.shared = p.shared`, New clears usage.session_id, manual New notice `"{target}: new conversation; the old one stays on {from}"`; unit test `next_account_order_and_skips` updated. `take()` still used by auto-switch.
- crates/vr-ide/src/ai/tab_menu.rs: no default row; `Row::Remove` ("Remove account…", const REMOVE) after the accounts when any; `Row::RemoveAccount(String)`; `choose`: Account -> switch at once (no dialog), Remove -> `open_remove` (menu titled REMOVE_TITLE "Remove account" listing named accounts), RemoveAccount -> `super::ask_remove_account(app, tool, name)`; removed SWITCH/ask_switch/answer_switch and ConfirmDialog/DialogAction/CANCEL imports (check unused imports at compile).
- crates/vr-ide/src/ui/ai_view.rs: render_menu draws Remove/RemoveAccount; add-field hint "create + sign in".
- crates/vr-ide/src/ai/picker.rs: tool with accounts -> Header + named + Add (no default); tool that can take accounts but has none -> `Choice{None, single:true}` + Add; docs updated.
- crates/vr-ide/src/ai/mod.rs: removed AiPanel.login_display/login_warned, `login_browser`, `login_hint`, BROWSER env in start_program; `open_tool`: `@default` refused (validate Reserved), no account while the tool has accounts -> "/ai: claude has accounts; name one: @alt, @work"; `add_account` -> `login_tab` (new terminal tab running the tool with `accounts::login` words, CLAUDE_CONFIG_DIR/CODEX_HOME of the account, PATH absolute, VR_IDE_* removed, history linked first) + close_picker + notice "Account X created: <hint>, then pick tool@X in the AI panel"; `ask_remove_picked` (picker Delete) + `pub(crate) ask_remove_account(app, tool, name)` (dialog text no longer mentions the login window); rebuild_picker comment.
- crates/vr-ide/src/ai/accounts.rs: new `login(tool)` fixed map (claude: [] + "type /login in its terminal tab (the browser signs in the account it is logged in to)"; codex: ["login"] + "sign in in its terminal tab (...)"). SEC-37 removal of old ai-login data unchanged (uses login::DIR/TOOLS/BIN_DIR/LAUNCHER_PREFIX).
- crates/vr-ide/src/ai/login.rs: rewritten as a legacy shim (constants, tool_ok, account_ok, is_helper_browser, opener_command, target_ok, run_launcher -> system opener) + 3 tests. Removed: window module, allow-list (allowed/login_start/decide/label/Throttle), display_*, data_dir, lock, launcher_path, browser_env, prepare/launch/spawn_window, run_helper/run_window/show and their tests.
- crates/vr-ide/src/cli.rs: removed LOGIN_WINDOW_FLAG, login_window() and test login_window_flag_form; launcher doc updated (login_launcher kept).
- crates/vr-ide/src/main.rs: removed the --login-window handling; launcher comment updated.
- crates/vr-ide/src/commands/terminal.rs: `reveal` made pub(crate).
- Tests edited: ai_switch_tests.rs (menu_switch_of_a_busy_agent_switches_at_once, menu_switch_without_an_id_starts_new_on_the_chosen_account, menu_lists_named_accounts_only; removed menu_switch_asks_while_the_agent_is_busy, menu_switch_answered_after_the_run_changed, ask_busy_switch; restarts test now switches back to work), ai_account_tests.rs (picker_groups_accounts_per_tool, add_account_creates_the_folder_and_starts_on_it -> login terminal tab incl. codex `login`, term_wait helper, sessions_on_accounts_* without default, remove test without default), ui/tests/ai_view_tests.rs (menu rows, keys, scroll test, ai_picker, new ai_tab_menu_removes_an_account with snapshots ai_tab_menu_remove_{120x40,80x24,40x12}), ai_tests.rs (login-window tests replaced by claude_gets_no_browser_from_vr_ide).

### Left to do (exact next steps)
1. crates/vr-ide/src/commands/dialog.rs: remove `DialogAction::SwitchAiAccount` and its arm calling `tab_menu::answer_switch` (grep SwitchAiAccount; also capabilities.md entry).
2. crates/vr-ide/src/ai/history.rs: stray_vars still uses `super::login::is_helper_browser` (kept) — fine; check the test at history.rs:1018 still passes.
3. Cargo: crates/vr-ide/Cargo.toml drop feature `login-window`, deps `url`, `wry`, `tao` (default = ["window"]); root Cargo.toml drop url/wry/tao workspace entries + comment (no other crate uses them); Cargo.lock updates on build. scripts/install.sh: drop --no-login-window and the WebKitGTK check (features always default). README.md: remove the WebKitGTK requirement (lines ~36-47) and the #login-window section; describe adding an account = terminal tab with the tool's login; line ~462 remove sentence.
4. tests/login_helper.rs: delete window tests (`launcher_exits_1_for_a_login_without_a_display` -> now a login URL goes to the opener: assert exit 7 + ARG=START; delete `login_window_flag_with_wrong_arguments_prints_usage`, `window_process_exits_1_without_a_window`); keep opener/option/one-argument tests.
5. Compile + run: `cargo test -p vr-ide ai` (covers ai_tests, ai_switch_tests, ai_account_tests, ui::tests::ai_view_tests, ai::*), `cargo test -p vr-ide --lib cli::`, `cargo test -p vr-ide --test login_helper`, history tests; fix fallout (e.g. other ai_switch_tests that relied on `default` as auto-switch target or `open(None,..)` with accounts: `e.open(None, ...)` via spawn_session still allowed — spawn_session does not refuse None).
6. Snapshots once at the end (COST-15): `INSTA_UPDATE=always`/`cargo insta accept` for ai_view_tests (+10 stale render_empty_project/ai_view snaps from T10's DSK row).
7. Red proof by mutation (BASE-51, copy to qa-artifacts/A1 first): e.g. put `std::iter::once(None)` back in order_after; make choose() call the old dialog path; restore via cp + cmp.
8. Repro after (above), guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy (rustfmt only changed files, BASE-38).
9. AC changes to list in notes: AC-12 "restarts that tab on it with its continue arguments" -> resumes by id when possible, else New + one-line notice (D65), no busy question (D14 superseded by D65), no default row (D63); AC-13 unchanged except account rows are named accounts only. AC-9 (login window) superseded by D64.
10. Notes: `## Reuse`, `## Rule compliance` (D63, D64, D65, AC-12, AC-13, every BASE and COST once), BASE-20 removal list (above), out-of-scope: leftover `<state>/ai-login/claude-default` web data not cleaned (only per-account removal deletes it); credentials possibly of the old account in example/example_* folders (user should run /status in each; re-login after signing out of claude.ai in the browser).

## Continue (opus, 2nd developer)
- read common.md, notes, D63–D65; worktree at 42510ce (wip 561a79e + master merge)
- left-to-do 1: DialogAction::SwitchAiAccount + arm removed (commands/dialog.rs)
- left-to-do 3: login-window feature, url/wry/tao removed (Cargo.toml, crates/vr-ide/Cargo.toml); scripts/install.sh option + WebKitGTK check removed; README WebKitGTK item, #login-window section, Add/Remove bullets and the auto-switch order line updated
- accounts.rs login_tests: login::data_dir/lock replaced by local test helpers (old-version data); obsolete "window after removal" assertion dropped
- left-to-do 4: tests/login_helper.rs window tests removed; login without display -> launcher_hands_a_login_to_the_system_opener (exit 7, ARG=START)
- left-to-do 5: compiled clean on first check; first `cargo test -p vr-ide ai`: 352 pass / 10 fail (5 snapshots, 5 tests still expecting `default`) -> tests updated to D63 (below); cli::, login_helper, install tests green
- rustfmt on the 16 A1 .rs files only (BASE-38); snapshots regenerated once (COST-15); related runs green
- red proof by 3 mutations (BASE-51) red, restored via cp + cmp
- after build + repro (BASE-37) done; guard green; base copies, mutation copies and bin-before deleted (BASE-46); bin-after kept for qc

### Root cause (final)
"Picking account X still runs the old account" had four vr-ide causes and one outside cause:
1. `switch::order_after` put `default` (the tool's own `~/.claude`, the first-signed-in account) first among auto-switch targets.
2. The picker listed `default` first and preselected it (also after add/remove); Enter started `~/.claude`.
3. The tab-menu switch of a busy agent asked "Switch account?" with Cancel preselected: Enter kept the old account (claude repaints while working, so it is almost always "busy").
4. A switch with no known conversation id ran `--continue`, which with the shared history resumes the folder's latest conversation of any tab/account.
5. Outside vr-ide (not code): an account added while the login window failed signed in through the system browser, which signs in whichever claude.ai account the browser is logged into — the account folder may hold the OLD account's token. vr-ide cannot verify this without reading account folders (forbidden). User hint: in a session on each account run `/status`; for a wrong one, sign out of claude.ai in the browser (or use a private window), then `/login` again in that account's terminal tab.

### Tests updated in this round (behaviour changed by D63)
- ai_account_tests::add_account_creates_the_folder_and_starts_on_it: the plain tool prints `ARGV:|` (printf with no args), assertion fixed.
- ai_account_tests::named_sessions_share_the_tools_history: `open_tool("claude")` with accounts is now refused (asserted `is_err`); indices shifted.
- ai_switch_tests::{all_limited_notifies_and_keeps_session, no_usable_account_names_each_reason}: `claude:` (default) no longer among the reasons (never a target).
- ai_tests::f12_opens_the_empty_picker_with_installed_tools_and_hides_again: claude without accounts is one choice row + Add (3 rows, was 4 with `default`).
- accounts.rs login_tests: removed `login::data_dir`/`login::lock` replaced by local helpers that build an earlier version's `ai-login/` data; the "window opened after removal" tail dropped.
- tests/login_helper.rs: window tests removed; `launcher_hands_a_login_to_the_system_opener` (an old launcher now hands a claude login URL to xdg-open, exit 7).

### Files changed (task diff vs master ae09b2f, 29 files, +859 / -3658)
crates/vr-ide/src/ai/{accounts,login,mod,picker,switch,tab_menu}.rs, crates/vr-ide/src/{ai_account_tests,ai_switch_tests,ai_tests,cli,main}.rs, crates/vr-ide/src/commands/{dialog,terminal}.rs, crates/vr-ide/src/ui/ai_view.rs, crates/vr-ide/src/ui/tests/ai_view_tests.rs + 8 changed / 3 new snapshots (ai_tab_menu_remove_{120x40,80x24,40x12}), crates/vr-ide/tests/login_helper.rs, Cargo.toml, crates/vr-ide/Cargo.toml, Cargo.lock (wry/tao/url and their GTK/WebKit tree gone), scripts/install.sh, README.md.

### Commands + trimmed output (final code)
- `cargo test -p vr-ide ai` (qa-artifacts/A1/test-ai2.out): `test result: ok. 362 passed; 0 failed; ... 885 filtered out` (+ integration targets 0 matched, ok)
- `cargo test -p vr-ide --lib ui::tests` (test-ui.out): `ok. 100 passed; 0 failed; 2 ignored`
- `cargo test -p vr-ide --lib history::` (test-hist.out): `ok. 20 passed; 0 failed`
- `cargo test -p vr-ide --lib cli::` (test-cli.out): `ok. 10 passed; 0 failed`
- `cargo test -p vr-ide --test login_helper` (test-login.out): `ok. 4 passed; 0 failed`
- `cargo test -p vr-remote install_without_zig` (test-install.out, install.sh changed): `ok. 4 passed; 0 failed`
- `INSTA_UPDATE=always cargo test -p vr-ide --lib ui::tests::ai_view_tests` once (snap-update.out): `ok. 22 passed`
- Red proof (mut/run.sh, outputs mut/m{1,2,3}.out; each restored with cp, `cmp` clean):
  - m1 `order_after` with `default` first again -> FAILED: ai::switch::tests::next_account_order_and_skips, ai_switch_tests::all_limited_notifies_and_keeps_session, no_usable_account_names_each_reason
  - m2 no-id switch -> `spawn::again` (`--continue`) -> FAILED: menu_switch_without_an_id_starts_new_on_the_chosen_account
  - m3 account row does not switch (old "Cancel kept the account" outcome) -> FAILED: menu_switch_of_a_busy_agent_switches_at_once, menu_switch_restarts_the_tab_on_the_chosen_account, menu_switch_without_an_id_starts_new_on_the_chosen_account, menu_switch_of_an_exited_tab_and_a_refused_target
- Guard as written `cargo fmt --all --check && run-heavy cargo clippy --workspace --all-targets -- -D warnings` (guard.out): exit 0, `Finished dev profile ... in 3m 34s`. Cargo printed manifest-level `unused dependency` warnings (vr-ide: vr-remote; vr-remote/vr-server crates) — cargo's own lint, not clippy, not from A1.

### Repro BASE-37 (--tui 120x40, fake claude qa-artifacts/A1/fakebin/claude, throwaway state t-<label>/; never ~/.claude)
Driver fix: step "picker again -> beta" now clicks below the tab bar (`min_row=2`); new step 08 adds account `gamma`.
- BEFORE (build 152d99c, t-before/result.txt):
  picker rows: `default new`, `alpha new`, `beta new`, `+ Add account…` (default first)
  menu rows: `default`, `● alpha`, `beta`, `Rename…`, `Close`
  `question asked: True`
  starts.log: `start CCD=<T>/state/accounts/alpha ARGS=--settings …` ; `start CCD=<T>/state/accounts/beta ARGS=--settings … --continue`
- AFTER (worktree a1-accounts at 42510ce + uncommitted A1 diff, debug build qa-artifacts/A1/bin-after/vr-ide, t-after/result.txt):
  picker rows: `alpha new`, `beta new`, `+ Add account…` (no default)
  menu rows: `● alpha`, `beta`, `Remove account…`, `Rename…`, `Close`
  `question asked: False`; notice `claude@beta: new conversation; the old one stays on claude@alpha`
  after adding gamma: terminal tab `FAKE-CLAUDE CCD=<T>/state/accounts/gamma`, notice `Account gamma created: type /login in its terminal tab (the browser signs in the account it is logged in to), then pick claude@gamma in the AI panel`
  starts.log:
    `start CCD=<T>/state/accounts/alpha ARGS=--settings <T>/state/ai-usage/…json`
    `start CCD=<T>/state/accounts/beta ARGS=--settings …json`   (menu switch: New, no --continue)
    `start CCD=<T>/state/accounts/beta ARGS=--settings …json`   (picker beta)
    `start CCD=<T>/state/accounts/gamma ARGS=`                  (add account: the tool's own login, no settings)
  `ps` after the run: no process from qa-artifacts/A1 left.
- Window replay: not-run — no input-injection tool on this machine (no xdotool; installing one is forbidden, BASE-17). Window and --tui share `event_loop::run` / `App::handle_mouse` (T7 notes), so the --tui replay exercises the same handlers.

### Criteria changes to write into the spec (leader; BASE-45)
- AC-12 (adapted by D65, D63): "choosing an account restarts that tab on it with its continue arguments" -> "choosing an account switches that tab to it at once, busy or not, with no question; the conversation is resumed by id when the tool can resume it there, else a new conversation starts with the one-line notice `<tool>@<to>: new conversation; the old one stays on <tool>@<from>`; never the continue arguments". Account rows are named accounts only (no `default`); a `Remove account…` row follows them. Rest unchanged (label, other tabs untouched, window and --tui).
- AC-13: unchanged except the account rows are named accounts only.
- D14's busy question is superseded by D65 (no question). D15, D58 kept (usage rows; scroll offset test still green).
- Added by D63/D64: picker without `default` (a tool with no accounts is one choice + Add); `/ai claude` with accounts refused, naming them; Add account = terminal tab with the tool's own login on the account folder (no login window, no BROWSER from vr-ide); auto-switch never targets `default`.

### Out of scope / notes
- `<state>/ai-login/claude-default` web data of earlier versions is not cleaned (only per-account removal deletes `ai-login/claude-<name>`); a later task could remove `ai-login/` entirely.
- crates/vr-remote/src/builds.rs install tests still write a stand-in `pkg-config` that install.sh no longer calls (harmless; other crate).
- README: besides the login-window parts, the auto-switch order line was corrected (`default` is never a target) because it described changed behaviour; the "Use" bullet's "never on `default`" text kept.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| terminal tab for the login | capabilities.md, `grep -n reveal commands/terminal.rs` | reused terminal tab creation + `commands::terminal::reveal` (made pub(crate)) |
| account removal from the tab menu | capabilities.md (SEC-37 `accounts::remove`, picker Delete dialog) | reused the picker's removal question via `ai::ask_remove_account` |
| switch without dialog | ai/switch.rs `to_account` | reused, D65 changes inside it |
| old login data cleanup | accounts.rs `hold_login_data` / `remove_login_data` | kept as is (old versions' data) |
| repro harness | qa-artifacts/A1 (previous developer) | reused repro.py + fakebin, fixed one click |

## Capability index additions
Written to $TEAM_STATE/capabilities.md: login.rs entry rewritten (shrunk shim), new "Add account by the tool's own login (A1, D64)" line, tab menu line updated (Row::Remove/RemoveAccount, SwitchAiAccount removed).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| D63 | pass | picker/menu without default (snapshots ai_picker_120x40, ai_tab_menu_*; tests menu_lists_named_accounts_only, picker_groups_accounts_per_tool); Remove account row (ai_tab_menu_removes_an_account + ai_tab_menu_remove_* snaps); auto-switch never default (next_account_order_and_skips, m1 red); login popup removed (Cargo.toml, login.rs) ; repro after |
| D64 | pass | add_account_creates_the_folder_and_starts_on_it (terminal tab, CCD/CXH of the account, codex `login`); claude_gets_no_browser_from_vr_ide; repro step 08 (`CCD=<T>/state/accounts/gamma ARGS=`) |
| D65 | pass | menu_switch_of_a_busy_agent_switches_at_once, menu_switch_without_an_id_starts_new_on_the_chosen_account (m2, m3 red); repro after `question asked: False` + notice |
| AC-12 | pass (adapted) | changes listed in "Criteria changes"; menu_switch_restarts_the_tab_on_the_chosen_account, label `claude@beta` in repro t-after/07 |
| AC-13 | pass (adapted) | ai_tab_menu_lists_usage_and_accounts + snapshots; named accounts only |
| BASE-1 | pass | diff limited to A1 files listed above; out-of-scope items in notes |
| BASE-2 | pass | no plan contract changed beyond D63–D65; AC deltas listed for the leader |
| BASE-3 | pass | red tests by previous developer (Progress) + 3 mutations red (mut/m*.out) |
| BASE-4 | pass | trimmed outputs above, full logs qa-artifacts/A1/*.out |
| BASE-5 | pass | tests/build/clippy through run-heavy.sh; nothing left running |
| BASE-6 | pass | code/comments/notes English; comments explain why |
| BASE-7 | pass | no commit (leader commits) |
| BASE-8 | pass | no dependency added; wry/tao/url removed |
| BASE-9 | pass | login tab: absolute PATH, VR_IDE_* removed, account name validated by accounts::create; removal keeps SEC-37 no-follow deletes |
| BASE-10 | pass | related tests only (ai filter, ui::tests, history::, cli::, login_helper, vr-remote install_without_zig) |
| BASE-11 | pass | own worktree only; no stash/checkout/restore |
| BASE-12 | pass | nothing written outside the repo (scratch only in $TEAM_WS/qa-artifacts/A1) |
| BASE-13 | pass | deleted only team-created files (base copies, mutation copies, bin-before) |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | stopped nothing of others; repro killed only its own child |
| BASE-16 | pass | `## Reuse` table |
| BASE-17 | pass | nothing installed; window replay not-run for that reason |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | Progress + Continue lines per step |
| BASE-20 | pass | grep of SwitchAiAccount/answer_switch/login_window/LOGIN_WINDOW/login-window/wry/tao/url:: across crates, scripts, README before removal; history/login shim kept for is_helper_browser |
| BASE-21 | pass | no secrets in outputs (fake claude only; START URL test value) |
| BASE-22 | pass | new test/snapshot names follow ai_view_tests/login_helper neighbours |
| BASE-23 | pass | switch via tab menu (keys + mouse), picker, auto-switch, `/ai` command each tested; add via picker (claude, codex) |
| BASE-24 | pass | no git index/history commands |
| BASE-25 | pass | guard as written, exit 0 (guard.out) |
| BASE-26 | n-a | no rewrite into another stack |
| BASE-27 | n-a | no shared database/stack; tests on tempdirs |
| BASE-28 | n-a | no third-party code changed |
| BASE-29 | n-a | user's browser not used |
| BASE-30 | n-a | no shared app records created |
| BASE-31 | n-a | no containers |
| BASE-32 | pass | D14 superseded by D65 (user), D15/D58 kept (tests green), D63–D65 implemented |
| BASE-33 | n-a | no other system's state relied on |
| BASE-34 | n-a | no blocked step except the window replay (not-run, reason given) |
| BASE-35 | pass | USER-5 keys unchanged (Enter/Esc/arrows in menu); USER-4: no system change (install.sh no longer checks GTK); USER-2/3 n-a (no mockup) |
| BASE-36 | pass | within vr-ide AI panel scope |
| BASE-37 | pass | before/after --tui replay above; window replay not-run (no input injection, BASE-17) |
| BASE-38 | pass | rustfmt on the 16 A1 .rs files only |
| BASE-39 | n-a | no schema |
| BASE-40 | n-a | no outward writes |
| BASE-41 | pass | no credentials read; account folders never opened (fake claude, throwaway state) |
| BASE-42 | n-a | no test settings changed |
| BASE-43 | n-a | no access rule |
| BASE-44 | pass | fake claude (repro) and ENV_AGENT test agent run the changed flows (switch, add-login tab) |
| BASE-45 | pass | AC-12/13 deltas written above for the leader to put into 01_spec.md (spec owned by the leader) |
| BASE-46 | pass | after-repro ran on the final runtime code (only notes/capabilities changed after); base copies deleted |
| BASE-47 | n-a | no computed value changed |
| BASE-48 | pass | repro states quoted from result.txt / starts.log |
| BASE-49 | pass | no program probed with --help |
| BASE-50 | n-a | developer role |
| BASE-51 | pass | mutations from copies in qa-artifacts/A1/mut, restored with cp, `cmp` clean ("m1/m2/m3 restored", restored-ok) |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no sleep/pgrep loops |
| COST-4 | pass | no full suite |
| COST-5 | pass | repro vr-ide and fake claude ended (ps check empty) |
| COST-6 | pass | no audit; screens checked = AI picker/menu only |
| COST-7 | pass | terminal replay, no browser |
| COST-8 | pass | batched reads/edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes ai_view_tests, history::, login_helper, vr-remote install tests (install.sh) |
| COST-11 | n-a | no e2e |
| COST-12 | n-a | leader rule |
| COST-13 | pass | scripts in qa-artifacts/A1 (repro.py, after.sh, mut/run.sh) |
| COST-14 | n-a | no CI/deploy wait |
| COST-15 | pass | snapshots regenerated once after the code was final |
| COST-16 | pass | full outputs in qa-artifacts/A1/*.out, trimmed in context |
| COST-17 | n-a | no image merge |
| COST-18 | n-a | no full run |
| COST-19 | n-a | qc rule |
| COST-20 | n-a | qc rule |
| COST-21 | n-a | qc rule |
| COST-22 | pass | worktree target/ kept until merge (leader) |

Counts: 78 rows (D63, D64, D65, AC-12, AC-13, BASE-1..51, COST-1..22): pass 56 (2 of them adapted: AC-12, AC-13), n-a 22, fail 0. Nothing left running.

DONE

## Fix round 1
Input: $TEAM_WS/review_A1.md (CHANGES_REQUESTED) + D71, D72. QC was PASS.

| # | Finding | Reply | Change | Test (red by mutation -> green) |
|---|---|---|---|---|
| 1 | [major, SEC-37] login tab holds no account | fixed | `TermTab.login: Option<(String, AccountLock)>` (commands/terminal.rs); `login_tab` takes `accounts::hold` after the history link and keeps it on the tab (ai/mod.rs); `release_login_holds` drops it when the program exits (every `terminal::refresh`, and before ask/answer remove); a closed tab drops it; `account_busy` refuses with `Not removed: the login of <name> runs in terminal tab N; finish it or close the tab first` | ai_account_tests::remove_is_refused_while_the_login_tab_runs (refused twice, folder kept; exit by EOF -> removed; closed tab -> removed). m1 (no hold kept) red |
| 2 | [major, D63] `/ai claude @` completes `@default` | fixed | commands/completion.rs: only `accounts::for_tool` | completion_tests::ai_completes_the_accounts_of_the_tool (`["@alt","@work"]`, codex fills `@cx`, `/ai claude @d` nothing). m2 (DEFAULT back) red |
| 3 | [major, D71] own-config saved tabs reopen on ~/.claude | fixed | ai/restore.rs: once a tool has accounts, its `account = ""` tabs are skipped; one warning after the loop: `Not reopened: claude in <folder> ran on claude's own config; pick an account: @a, @b` (tools joined by `; `); `ai::named_accounts(app, tool)` helper (also used by `open_tool`) | ai_account_tests::restore_reopens_on_the_same_account_or_not_at_all (claude + codex own-config tabs -> one notice; only work/alt reopen). m3 (skip off) red |
| 4 | [note, D72] no id -> `--continue` with accounts | fixed | ai/spawn.rs: `again(tool, id, with_accounts)`, `new_without_id(tool, with_accounts)` = continue-mode && (codex or with accounts); restart (ai/mod.rs) and restore pass `!named_accounts(..).is_empty()`; the existing "conversation id not known; started a new conversation" notice follows | ai::spawn::tests::resume_by_id_takes_only_a_canonical_uuid (`again(claude, None, true) == New`), restore test (`ARGV:--settings|<file>|` with no `--continue`). m4 (with_accounts ignored) red in both |
| 5a | [minor] switch.rs dead `u.session_id = None` | fixed | removed (s.usage = None follows, and `session_id()` reads usage) | covered by menu_switch_* tests (green) |
| 5b | [minor] tab_menu dead DEFAULT fallback | fixed | `Row::Account { name: String }`; `label()` removed; `account_usage(name: &str)`; ai_view, ai_view_tests, ai_switch_tests adapted | ai_view_tests (snapshots unchanged), ai_switch_tests green |
| 5c | [minor] README lag | fixed | Accounts intro: own config no longer offered once a tool has accounts, `/ai claude` refused naming them, own-config saved tabs not reopened; new Switch bullet (right-click, at once, no question, resume by id when shared, else `new conversation; the old one stays on …` notice; no-id restart never `--continue`); Remove bullet: tab menu `Remove account…`, refused while the login tab runs | n-a (docs) |

New state (round 1): the login hold on a terminal tab.
- quit: tabs drop with the app, the flock goes with the fd.
- the login exits: released on the next refresh (exit sets the tab's output flag, which wakes the loop) and again right before any removal.
- tab closed: dropped with the tab (close_later drops the rest of the TermTab).
- second login for the same account: shared lock, allowed (two tabs hold it; removal refused while either runs).
- removal in another window: the shared flock makes `accounts::remove` refuse with "in use in another window".
- hung program: the hold stays until the tab is closed, which is what the user does (the notice says so).
- hold not available (account being removed): `login_tab` returns the error, so no tab starts.

Files changed this round: crates/vr-ide/src/commands/{terminal,completion}.rs, crates/vr-ide/src/ai/{mod,restore,spawn,switch,tab_menu}.rs, crates/vr-ide/src/ui/ai_view.rs, tests (ai_account_tests, ai_switch_tests, completion_tests, ui/tests/ai_view_tests), README.md. No snapshot changed. rustfmt on the changed .rs files only.

Commands (final code, logs qa-artifacts/A1/):
- `cargo test -p vr-ide ai` (f1-test-ai.out): 362 passed, 1 failed (restore test expected notices in emit order; the panel lists infos before errors) -> expectation fixed; rerun of the 4 fix tests: `ok. 4 passed; 0 failed`
- `cargo test -p vr-ide --lib completion` (f1-test-compl.out): `ok. 24 passed`
- `cargo test -p vr-ide --lib terminal` (f1-test-term.out): `ok. 123 passed`
- `cargo test -p vr-ide --lib ui::tests` (f1-test-ui.out): `ok. 100 passed; 2 ignored` (snapshots unchanged, so none regenerated)
- Red proof mut/f1/run.sh (BASE-51; copies in mut/f1, restored with cp, `cmp` clean, "all-restored"): m1 -> remove_is_refused_while_the_login_tab_runs FAILED; m2 -> ai_completes_the_accounts_of_the_tool FAILED; m3 -> restore_reopens_on_the_same_account_or_not_at_all FAILED; m4 -> resume_by_id_takes_only_a_canonical_uuid + restore test FAILED.

Repro on the rebuilt binary (qa-artifacts/A1/bin-after/vr-ide, debug build of the worktree with the round-1 diff; repro-after-f1.out, screens t-after-f1/):
- steps 01–08 as before: no default row, `question asked: False`, beta New (no `--continue`), gamma login tab `CCD=<T>/state/accounts/gamma ARGS=`
- step 09 (new) remove gamma from the tab menu while its login runs: `Not removed: the login of gamma runs in terminal tab 1; finish it or close the tab first`; `gamma folder still there: True`; no dialog
- phase 2 (new) `--tui --session` with a saved own-config claude tab + an alpha tab: only `claude@alpha` reopens (`start CCD=<T>/state/accounts/alpha ARGS=--settings …`, no `--continue`, notice `claude@alpha: conversation id not known; started a new conversation`), and the queued warning `Not reopened: claude in <T>/proj ran on claude's own config; pick an account: @alpha, @beta, @gamma`
- `ps` after: no process from qa-artifacts/A1 left. Window replay still not-run (no input injection, BASE-17).
- Guard as written (guard-f1.out): `cargo fmt --all --check` clean, clippy `-D warnings` exit 0, `Finished dev profile … in 10.85s`.
- Mutation copies deleted (mut/f1 keeps run.sh + m*.out). Capabilities: login hold, `named_accounts`, `again(.., with_accounts)` added.

### Criteria changes (round 1, for the spec; BASE-45)
- AC-12 (adds D71/D72): a restart or restore without a known id on a tool that has accounts starts a new conversation (notice), never `--continue`; saved tabs on the tool's own config are not reopened once it has accounts (one notice naming them and the accounts).
- Account removal is also refused while that account's login terminal tab runs (SEC-37).

## Rule compliance (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| D63 | pass | completion no `@default` (ai_completes_the_accounts_of_the_tool, m2 red); own-config saved tabs not reopened; earlier evidence unchanged |
| D64 | pass | login tab unchanged + holds the account (remove_is_refused_while_the_login_tab_runs); repro step 08 |
| D65 | pass | menu_switch_* green; repro `question asked: False` |
| D71 | pass | restore test (one notice, claude + codex), m3 red; repro phase 2 notice |
| D72 | pass | spawn test `again(claude, None, true) == New`, restore test no `--continue`, m4 red; repro phase 2 start without `--continue` |
| AC-12 | pass (adapted) | round-0 rows + D71/D72 additions listed above |
| AC-13 | pass (adapted) | named accounts only; ai_view snapshots unchanged |
| SEC-37 | pass | login hold + refusal (test, m1 red, repro step 09); old login data removal unchanged |
| BASE-1 | pass | only the review's files + README |
| BASE-2 | pass | no contract change beyond D71/D72 (leader decisions) |
| BASE-3 | pass | 4 mutations red (mut/f1/m*.out) |
| BASE-4 | pass | trimmed outputs above, logs f1-*.out |
| BASE-5 | pass | tests/build/clippy via run-heavy |
| BASE-6 | pass | English, why-comments |
| BASE-7 | pass | no commit |
| BASE-8 | pass | no dependency |
| BASE-9 | pass | removal guarded on the new entry point (login tab); names from the validated listing |
| BASE-10 | pass | related tests only (ai, completion, terminal, ui::tests) |
| BASE-11 | pass | own worktree; no stash/checkout |
| BASE-12 | pass | nothing outside the repo except qa-artifacts |
| BASE-13 | pass | deleted only my own mutation copies |
| BASE-14 | pass | long runs in background, turn ended. One slip: a shell command with a stray `python3 -` waited on stdin, was moved to the background and I stopped it with TaskStop (it had written nothing) |
| BASE-15 | pass | stopped only my own task bfu20d1sm via TaskStop |
| BASE-16 | pass | reused accounts::hold/AccountLock, account_busy, named_accounts helper replaces inline code |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | progress lines + this section |
| BASE-20 | pass | DEFAULT completion / label() callers grepped before removal (completion_tests, ai_view, ai_view_tests, ai_switch_tests) |
| BASE-21 | pass | no secrets |
| BASE-22 | pass | names follow neighbours |
| BASE-23 | pass | removal via picker Delete and tab menu (both through ask/answer_remove_account, tested + repro); restore and restart paths for D72 tested |
| BASE-24 | pass | no git index changes |
| BASE-25 | pass | guard as written exit 0 |
| BASE-26 | n-a | no rewrite |
| BASE-27 | n-a | no shared data |
| BASE-28 | n-a | no third-party code |
| BASE-29 | n-a | no user browser |
| BASE-30 | n-a | no shared app records |
| BASE-31 | n-a | no containers |
| BASE-32 | pass | D63–D65, D71, D72 honoured; D15/D58 tests green |
| BASE-33 | n-a | no other system |
| BASE-34 | n-a | no blocked step (window replay not-run, reason kept) |
| BASE-35 | pass | USER-5 keys unchanged; USER-4 no system change |
| BASE-36 | pass | AI panel scope |
| BASE-37 | pass | repro on the rebuilt binary incl. the two new cases; window not-run (BASE-17) |
| BASE-38 | pass | rustfmt on the round's .rs files only |
| BASE-39 | n-a | no schema |
| BASE-40 | n-a | no outward writes |
| BASE-41 | pass | no credentials read; throwaway state only |
| BASE-42 | n-a | no test settings |
| BASE-43 | n-a | no access rule |
| BASE-44 | pass | fake claude runs the login tab and restore flows |
| BASE-45 | pass | criteria deltas listed for the leader |
| BASE-46 | pass | rebuild + repro ran after the last runtime change (rustfmt ran before the build); mutation copies deleted |
| BASE-47 | n-a | no computed value |
| BASE-48 | pass | states quoted from repro-after-f1.out / starts.log |
| BASE-49 | pass | nothing probed with --help |
| BASE-50 | n-a | developer |
| BASE-51 | pass | mutations from copies, cp back, cmp clean (all-restored) |
| COST-1 | pass | run-heavy |
| COST-2 | pass | developer tests only |
| COST-3 | pass | no polling loops |
| COST-4 | pass | no full suite |
| COST-5 | pass | repro processes ended (ps empty) |
| COST-6 | pass | no audit |
| COST-7 | pass | terminal replay |
| COST-8 | pass | batched edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: completion_tests (completion.rs), terminal tests (terminal.rs), ai tests, ui::tests |
| COST-11 | n-a | no e2e |
| COST-12 | n-a | leader |
| COST-13 | pass | scripts in qa-artifacts/A1 |
| COST-14 | n-a | no CI |
| COST-15 | pass | no snapshot changed, none regenerated |
| COST-16 | pass | logs in qa-artifacts, notes kept current |
| COST-17 | n-a | no image merge |
| COST-18 | n-a | no full run |
| COST-19 | n-a | qc |
| COST-20 | n-a | qc |
| COST-21 | n-a | qc |
| COST-22 | pass | target/ kept until merge |

Counts (round 1): 81 rows; pass 59 (AC-12, AC-13 adapted), n-a 22, fail 0. Nothing left running.

DONE
