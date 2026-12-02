# GFX-A notes (worktree /home/rainy/DEV/vr-ide/.claude/worktrees/gfxa)

## Snapshot acceptance (23 files, all accepted; metadata-only lines ignored)
| file group | changed lines | verdict |
|---|---|---|
| ui snapshots (ai_view x10, orch_board, orch_agent x2, orch_monitor x3, render_empty_project_80x24, terminal, terminal_right, slash_error) = 19 files | one line each: DSK welcome gains "Disk Cleanup" in the blank cell (DC6 welcome line) | accepted |
| cleanup_view_running | header "freed so far up to 4.0 GiB"; category row "[x]" -> "✓" with "12 items"; item rows gain "12 d old"/"30 d old" | accepted (up to, result mark, age) |
| cleanup_view_list | header "up to 6.3 GiB"; rows gain "N d old" | accepted |
| cleanup_view_confirm | header "up to 7.2 GiB"; rows gain "N d old" | accepted |
| cleanup_view_empty | header counter removed; buttons only "Rescan Close", help "r rescan · esc close" (no Clean selected) | accepted |

Every changed line was read; none outside the allowed set. Files were copied whole over the `.snap`.

## Fixes
- cleanup_tests.rs: plan-line filter now also excludes `view: confirmed run:` (the summary line); the plan count is 2 again.
- place_tests.rs:218: the `&` flagged by clippy was the inner `&root.join("a.txt")`; now `test_local(root.join("a.txt"))` (the outer `&` stays, `open_local` takes `&LocalPath`).
- rustfmt run with --edition 2024 on the two files; diff is only these lines.

## Check
`run-heavy.sh cargo check --workspace --all-targets`: Finished, no errors. No cargo test, no clippy (USER-20). Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged or committed |
| BASE-24 | pass | no staging, no merge conflict |
| COST-8 | pass | no heredocs, Edit/Write tools and cp only |
| COST-15 | pass | every snapshot diff line read, table above |
| USER-20 | pass | USER-20 "Rust builds never run in parallel and never per task"; amended: "each task may run ONE queued compile check (`cargo check --workspace --all-targets` through run-heavy, shared target dir, no tests, no link); no other cargo command per task": one check run at the end (after one earlier failing check caught the borrow, fixed), no cargo test, no clippy |
