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

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-10 related tests + mapped guards only | pass | commands above |
| BASE-14 no sleep/poll; long runs in background | pass | run.sh as background task |
| BASE-15 stop only own processes | pass | no servers started |
| BASE-16 reuse first | pass | Reuse table |
| BASE-17 no SDK install | pass | none |
| BASE-19 notes + progress lines | pass | this file |
| COST-9 nothing left running | pass | background run finished |
| TDD red→green | pass | red-compile.txt, 115 green |
| SWEEP (web screens) | n-a | TUI, snapshots at 3 sizes instead |
