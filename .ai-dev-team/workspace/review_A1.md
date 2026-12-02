# Review A1 — AI accounts: picked account runs, no default row, Remove account row, no login window

Mode: code + security. Scope: `git -C .claude/worktrees/a1-accounts diff master...HEAD -- . ':!*.snap'` (A1 commits 561a79e + cb0e092).
Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/src/ai/{accounts,login,mod,picker,switch,tab_menu}.rs — read
- crates/vr-ide/src/{ai_account_tests,ai_switch_tests,ai_tests,cli,main}.rs — read (diff)
- crates/vr-ide/src/commands/{dialog,terminal}.rs — read
- crates/vr-ide/src/ui/ai_view.rs, ui/tests/ai_view_tests.rs — read (diff)
- crates/vr-ide/tests/login_helper.rs — read (diff)
- Cargo.toml, crates/vr-ide/Cargo.toml, scripts/install.sh, README.md — read
- Cargo.lock — skipped (lockfile; only removals: wry/tao/url tree). No dependency added, so no audit was run.
- *.snap — skipped (brief excludes them)
- Callers and contracts followed: ai/restore.rs (restore/check), ai/spawn.rs (again, new_without_id, account_env), ai/history.rs (stray_vars), commands/terminal.rs (spawn_sized, without_stray_vars), commands/completion.rs (`/ai <tool> @`), session.rs (terminal tabs are restored as shells, so the login tab is never re-run without its env)

## Findings

[major / medium] crates/vr-ide/src/ai/mod.rs:1290 — CWE-367 SEC-37: an account can be removed while its login tab runs on it
Data path: `add_account` → `login_tab` starts `claude` (or `codex login`) with `CLAUDE_CONFIG_DIR`/`CODEX_HOME=<accounts>/<name>` but takes no `accounts::hold`. `account_busy` (mod.rs:1330) counts only AI-panel sessions, and `accounts::remove` refuses only when someone holds the lock.
Scenario: add `gamma` → login tab opens → before or after `/login`, picker `del` on gamma (or tab menu → Remove account… → gamma) → Remove → the folder is deleted under the running tool. Its `/login` then writes the token into a folder claude recreates itself: not in the index, not created by `accounts::create` (no 0700 or SEC-16 checks), and in the way of a later add of the same name. The removed login window held `ai-login/claude-<name>.lock` for this reason. README says removal "is refused while a session on it is open", but the login tab is such a session.
Fix: in `login_tab`, take `accounts::hold(state, name)` before the spawn and keep the `AccountLock` with the terminal tab (e.g. an `Option<AccountLock>` field on `TermTab`, dropped when the program exits or the tab closes). Make `account_busy` also name the open login tab. Add a test: add account → remove → `Err` "in use".

[major] crates/vr-ide/src/commands/completion.rs:432 — D63: `/ai <tool> @` completion still offers `@default` first
Scenario: `/ai claude @` + `tab` fills `@default` (first candidate) → `enter` → "/ai: account name: … reserved". `open_tool` now refuses `@default`. The default choice was removed from the picker and the menu but is still suggested here, and README:449 points users to this completion.
Fix: drop `std::iter::once(DEFAULT)` and complete only `accounts::for_tool`. Update the comment and add a completion test.

[major — leader/user decision] crates/vr-ide/src/ai/restore.rs:141 — sessions saved on the tool's own config still reopen there when the tool has accounts
Scenario: before A1 the picker preselected `default`, so the user's saved tabs are likely on `default` (`account = ""`). After the upgrade, `vr-ide --session` reopens them on `~/.claude`, the old first-signed-in account, with no notice. `enter` on such an exited tab (`restart`) stays there too. The user keeps seeing the D63 symptom in exactly those tabs. Picker, `/ai` and auto-switch can no longer reach `default` once accounts exist, so restore and restart are the last way in.
Fix (pick one): (a) in `check`, when `account == ""` and `accounts::for_tool` is non-empty, do not reopen; give the notice "claude in <folder>: ran on claude's own config; pick an account (@a, @b)", the same shape as `open_tool`'s refusal; or (b) keep it and document it in README + spec AC-12 as intended. Either way add a test.

[minor] crates/vr-ide/src/ai/switch.rs:627 — dead store
`u.session_id = None` on `s.usage` is overwritten two lines later by `s.usage = None`. Remove the block.

[minor] crates/vr-ide/src/ai/tab_menu.rs:183, 30 — `Row::Account { name: None }` is never built now
`unwrap_or(accounts::DEFAULT)` and the doc's `None` case are dead. Make `name: String`, or leave it and say why.

[minor] README.md:440, 452 — docs lag the behaviour
"`default` is the tool's own config … The picker lists each tool's accounts under it" does not say that with accounts the tool's own config is no longer offered and `/ai claude` (no `@`) is refused, naming the accounts. The Remove bullet names only picker `del`, not the tab menu's Remove account… row. The no-question switch with its "new conversation; the old one stays on …" notice (D65) is not documented anywhere in README.

Note (not A1's change, scope only): `restart`/`restore` for claude with no id still use `--continue` (D5, spawn.rs:164). After a manual switch to New, `s.usage = None`, so a run that exits before its first report restarts with `--continue` and may open the conversation just left on the other account. The tool's account is still the right one. A one-line guard (`fresh` when the last start was a manual-switch New) would close it if the leader wants.

Checked and fine: auto-switch `order_after` never yields `None`. The picker has no default row once a tool has accounts. The tab menu switches at once with no dialog, and `SwitchAiAccount`/`answer_switch` are gone. A no-id or unshared switch → `Start::Mode(New)` (never `spawn::again`). The tab-menu Remove goes through `ask_remove_account` → `account_busy` + SEC-17 dialog → `accounts::remove`, which validates the name, takes the exclusive flock and uses `statat(NOFOLLOW)`/`unlinkat` on symlinks. The login tab's env is PATH (absolute) + that account's variable only: `VR_IDE_*` is removed, and the inherited `CLAUDE_CONFIG_DIR`/`CODEX_HOME` into accounts and old `BROWSER` launchers are stripped by `spawn_sized` → `without_stray_vars`. A restored terminal tab is a plain shell. No references to wry/tao/url/`--login-window`/`login-window` remain in code, manifests or install.sh. The old launcher shim hands one argument to `xdg-open` without `BROWSER`, and a leading `-` is refused. Developer evidence (guard.out, test-ai2.out, mut/m1–m3 red, t-after/result.txt) exists and matches the notes.

## Rule check A1
| Rule | Result | Evidence |
|---|---|---|
| D63 | fail | picker/menu/auto-switch have no default (picker.rs:105, tab_menu.rs:226, switch.rs:192; tests + t-after rows), Remove account row present, login window removed; but `/ai … @` completion still offers `@default` (completion.rs:432) and saved default sessions reopen there (restore.rs:141) |
| D64 | pass | `login_tab` runs the tool's own login (`accounts::login`: claude `[]`, codex `["login"]`) in a terminal tab with only that account's variable; t-after `CCD=<T>/state/accounts/gamma ARGS=`; no `BROWSER` set (ai_tests claude_gets_no_browser_from_vr_ide) |
| D65 | pass | tab_menu.rs `choose` → `switch_now` with no dialog; switch.rs `start` none-id → `Start::Mode(New)` + notice; m2/m3 red; t-after `question asked: False` |
| AC-12 (revised) | pass | at once, resumed by id only when shared + `resume_words`, else New + one-line notice, never continue args; named rows + Remove row (snapshots ai_tab_menu_remove_*) |
| AC-13 (revised) | pass | account rows from `for_tool` only; usage rows unchanged (ai_tab_menu_lists_usage_and_accounts) |
| SEC-37 | fail | removal path reused and still no-follow/flock; but the new login tab holds no account lock, so removal is not refused while the account is in use (mod.rs:1290) |
| SEC-38 | pass | login tab spawn passes `without_stray_vars` (terminal.rs:1020) + `internal_vars` |
| BASE-1 | pass | diff limited to the board's files plus the manifests/README/install.sh that D63 requires |
| BASE-3 | pass | red tests + 3 mutations red (mut/m1–m3.out) |
| BASE-4 | pass | trimmed outputs match qa-artifacts/A1/*.out |
| BASE-9 | fail | see SEC-37: the account's in-use guard does not cover the new entry point |
| BASE-16 | pass | reuses `ask_remove_account`, `terminal::reveal`, `spawn::account_env`, `to_account` |
| BASE-20 | pass | grep of removed symbols across crates/scripts/README: none left (the `@default` completion is a behaviour leftover, filed under D63) |
| BASE-23 | fail | entry points: picker, menu, `/ai` and auto-switch are tested; the `/ai @` completion and restore of default sessions are not (findings 2–3) |
| BASE-25 | pass | guard.out: fmt + clippy as written, `Finished … 3m 34s` |
| BASE-37 | pass | before/after --tui replay (t-before, t-after); window replay n-o (no input injection), same handlers |
| BASE-38 | pass | rustfmt on changed files only (notes); diff shows no unrelated formatting |
| BASE-45 | pass | AC-12/AC-13 revised lines present in 01_spec.md:59–60 |
| BASE-46 | pass | base/mutation copies gone from qa-artifacts/A1 |
| COST-15 | pass | snapshots regenerated once (snap-update.out) |

CHANGES_REQUESTED

---

# Re-review A1 — fix round 1

Scope: `git -C .claude/worktrees/a1-accounts diff` (uncommitted on cb0e092). Notes: 04_dev_A1.md `## Fix round 1`. Decisions D71, D72.

## Files read
- crates/vr-ide/src/ai/{mod,restore,spawn,switch,tab_menu}.rs — read
- crates/vr-ide/src/commands/{terminal,completion}.rs — read
- crates/vr-ide/src/ui/ai_view.rs — read
- crates/vr-ide/src/{ai_account_tests,ai_switch_tests,completion_tests}.rs, ui/tests/ai_view_tests.rs — read (diff; the new login-hold test read in full)
- README.md — read
- Followed: accounts.rs `take_hold` / `open_account_lock` (the lock fd is opened with `OFlags::CLOEXEC`, so the login child does not inherit the hold), terminal.rs `close_tab` / `close_later` (the TermTab is dropped, `login` with it)

## Earlier findings
| # | Result | Evidence |
|---|---|---|
| 1 SEC-37 login tab hold | fixed | `login_tab` takes `accounts::hold` after `share_history` (which needs the account exclusively) and before the spawn. A failed spawn drops the local hold. On success the hold is stored in `TermTab.login`. `account_busy` refuses while a login tab runs, naming the tab. |
| 2 D63 `@default` completion | fixed | completion.rs lists only `accounts::for_tool`; completion_tests updated |
| 3 D71 own-config restore | fixed | restore.rs skips `account == ""` tabs of a tool with named accounts before `check`, then warns once naming the tabs and `@accounts` |
| D72 no-id `--continue` | fixed | `new_without_id(tool, with_accounts)`; restart and restore pass `!named_accounts(..).is_empty()`; spawn unit test covers both values |
| minors (dead store, `Row::Account` None, README) | fixed | the dead store is removed and `Row::Account { name: String }` with `label()` is gone. README now has the Accounts intro, a Switch bullet and the Remove bullet with the tab menu row and the login-tab refusal. |

## The hold: leaks and deadlocks
- A program that exits, crashes or is killed makes `running()` false. The hold is then dropped on the next `terminal::refresh`, and again by `release_login_holds` at the start of `ask_remove_account` and `answer_remove_account`. A removal therefore never meets a stale hold of an exited login.
- When the tab is closed (`close_tab`, or `close_later` in the test), the TermTab is dropped and the AccountLock with it. Quit and a workspace switch drop the tabs the same way.
- With `CLOEXEC` on the lock fd, a login child or grandchild that outlives the tab keeps no flock.
- There is no deadlock. Every flock is non-blocking (`hold` shared, `remove` exclusive). The in-process check comes first: `release_login_holds` and then `account_busy` run before `accounts::remove`, so no exclusive lock is attempted while this window's own running login holds the account. A login in another window makes `remove` fail at once with "in use in another window".
- A program that hangs keeps its hold until the tab is closed. This is the intended behaviour, and the refusal notice tells the user to close the tab.

No new findings. The rest of the round's diff is limited to the files these fixes need. The repro (step 09, phase 2), the guard, the four mutations m1–m4 that went red, and the f1-*.out test logs are present as the notes describe.

## Rule check A1 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| D63 | pass | no default in picker, menu, auto-switch or completion (completion.rs); own-config tabs are not reopened |
| D64 | pass | login tab unchanged, now carrying the hold |
| D65 | pass | unchanged; menu_switch_* green per notes |
| D71 | pass | restore.rs own_config skip + one warning; restore test, m3 red |
| D72 | pass | spawn.rs `new_without_id(.., with_accounts)`; spawn test, m4 red |
| AC-12 (revised) | pass | as round 0 plus D71/D72 |
| AC-13 (revised) | pass | `Row::Account` holds named accounts only |
| SEC-37 | pass | login hold + `account_busy` refusal; remove_is_refused_while_the_login_tab_runs, m1 red |
| SEC-38 | pass | login tab env path unchanged |
| BASE-9 | pass | the removal guard covers the login tab |
| BASE-23 | pass | completion and restore entry points now tested |
| BASE-25 | pass | guard-f1.out, exit 0 per notes |
| BASE-51 | pass | mut/f1 restored with cp and `cmp` clean, per notes |

APPROVED
