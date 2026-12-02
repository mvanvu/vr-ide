# Q1 — one quit question (D199)

Worktree: .claude/worktrees/q1 (team/q1). Progress: code done, tests edited, check green.

## What changed
- crates/vr-ide/src/commands/terminal.rs: the "what still runs" text moved out of `quit_allowed_for` into `running_message` (+ `unconfirmed_running_message`, which honours the one-shot Quit anyway flag). `quit_allowed_for` behaves as before (terminals-only question).
- crates/vr-ide/src/commands/app.rs `quit`: with unsaved files AND running terminals/AI sessions, ONE dialog (action `Quit`, buttons Save all / Discard / Cancel) whose message is the running text followed by the unsaved text. Terminals only, or unsaved only: unchanged. Unsaved files are never discarded without choosing Discard; `answer_quit`, `/q!` (QuitTerminalsDiscard) and the lifecycle Leave flow are untouched.
- i18n: no key added or changed (existing `terminal.quit_*`, `remote_term.quit_*`, `quit.unsaved` composed).

## Question text
- en: "1 remote terminal still running; quitting ends it. 1 unsaved file(s): a.txt. Discard keeps a copy in the recovery folder." (buttons Save all / Discard / Cancel)
- vi: "1 cửa sổ dòng lệnh trên máy chủ vẫn đang chạy; thoát sẽ kết thúc nó. <quit.unsaved vi>" (same composition; vi keys already exist)

## Tests changed (not run; gate runs them)
- remote_file_tests.rs (6 quit tests, first QuitTerminals answer removed): remote_file_quit_save_all_with_a_slow_save_quits_once_it_lands, ..._quits_after_the_server_save (asserts Quit dialog directly), ..._with_a_failed_server_save_stays_open, ..._failed_save_says_why_and_never_quits_later, the cut/heal two-tab test (~l.1436), the Save-All-per-place test (~l.1497). The board said 5; the sixth is the `quits_after_the_server_save` test, whose first answer used to answer the terminals.
- terminal_tests.rs `quit_guard_then_unsaved_files_still_ask`: now asserts one `Quit` dialog naming both, and again after Cancel.
- slash_tests.rs `q_bang_cancelled_leaves_no_discard_behind`: later `/q` opens the single Quit dialog directly.
- Unchanged and still valid: window_frontend/remote_lifecycle (conditional)/ai_tests/ssh_tests (no unsaved files).

## Snapshots
None expected to change (no .snap contains the quit text).

## Check
`run-heavy.sh cargo check --workspace --all-targets`: Finished, no errors. rustfmt on the 5 changed files.

## Merge note
Hunks: `quit()` in commands/app.rs, `quit_allowed_for` area in commands/terminal.rs, quit tests in remote_file_tests.rs only.

## Quick pass 1
- remote_file_tests.rs `remote_file_quit_save_all_with_a_failed_server_save_stays_open`: asserts the `Quit` dialog before the answer and a non-empty notice after settle.
- commands/terminal.rs doc on `answer_quit`: reworded (terminals-only question; with unsaved files the terminals share the one `Quit` question).
- One `cargo check --workspace --all-targets`: Finished, clean. rustfmt on both files.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git write by the developer |
| BASE-24 | pass | nothing staged; leader commits |
| BASE-16 | pass | existing ConfirmDialog, DialogAction::Quit, quit keys reused |
| BASE-37 | n-a | no defect replay (light change, not a reported failure) |
| COST-8 | pass | Edit/Write only; one guarded heredoc attempt was refused and not used |
| USER-20 | pass | one queued cargo check through run-heavy, no cargo test (leader reformatted this table) |
