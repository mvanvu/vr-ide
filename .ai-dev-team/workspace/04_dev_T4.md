# T4 Docs for run 7's local features (README.md, docs/keymap.md)
- Worktree: .claude/worktrees/t4 (branch t4-task, base 36deb30). Docs only; no code touched.
- Files changed: README.md, docs/keymap.md (docs/commands.md, docs/languages.md untouched: no command-list change needed).
- Tests added: none (docs). Facts were checked against master code: keymap.toml (`shift+f1` = workspace.add_workspace, `ctrl+f12` = ai.new), welcome.rs (`+ Add workspace`, `+ AI session`, `No folder open`), app_workspace.rs (`Add Workspace` picker, `Add workspace: …`, Replace question, `Replacing closes …`, `workspace: replaced a with b`), folder_picker.rs (`private folder: not listed`, `cannot read: permission denied`, ctrl+o / ctrl+t), commands NO_FOLDER text.

## Progress
- read common.md, board row, existing diff (README +218/-, keymap +60/-): already covers --session / zero-folder start (T1), Add workspace + AI buttons (T1, T2), folder picker (T5), AI folder step (T2), nested Replace (T9), AI tab menu + accounts (T7, A1: named accounts only, switch at once, no default row, Remove account…), terminal/AI theme (T6), keys (T8), disk usage (T10).
- spot-checked strings above against code: all match.
- auto-switch-on-limit paragraph left as is (A2 owns it).
- guard run once (below).

## Commands run
- `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` in the worktree: see GUARD below.

## Deviations / out of scope
- none; remote (R32), calendar, Vietnamese not described.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status` in worktree: only README.md, docs/keymap.md modified |
| BASE-2 | pass | docs describe the T1/T2/T5/T7/T9 behaviour as coded; strings checked by grep (see Tests added) |
| BASE-3 | n-a | docs-only task, no behaviour to test |
| BASE-4 | pass | guard output under GUARD |
| BASE-25 | pass | guard run as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` |
| BASE-38 | pass | no formatter run on files; docs edited with Edit |
| BASE-19 | pass | this file, progress lines |
| AC-7 | pass | README.md "Starting without a folder", "Folder picker", "Choosing the folder" sections |
n-a: BASE-5..BASE-18, BASE-20..BASE-24, BASE-26..BASE-37, BASE-39..BASE-51 (no code, dependency, commit, UI, fixture or experiment in this task; no commit made, nothing staged) · COST-1..COST-22 (no heavy run beyond the one guard; no server, watcher or browser started; no worktree target deletion)

GUARD: fmt --check ok; clippy --workspace --all-targets -D warnings exit 0 ("Finished dev profile in 4m 48s"; one pre-existing vr-remote manifest warning, not mine). Log: qa-artifacts/T4-guard.log
