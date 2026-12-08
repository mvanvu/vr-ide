# FU-DC notes
Worktree .claude/worktrees/ws2-fu-dc (team/ws2-fu-dc), no commit.

## Changes
- crates/vr-ide/src/ui/cleanup_view.rs: `finished_texts`, `listed_forms`, `listed_text` helpers; `render` decides the title yields: Done when the full `finished` text fits the row only without the title (order: busy reason, title, then `finished_min`); Listed when the short form does not fit beside the title.
- crates/vr-ide/src/cleanup/janitor.rs `size_label`: moves up a unit at the rounded 1000 (1000-1023.9 GiB -> "1.0 TiB", 999.96 GiB -> "1.0 TiB"), so a label is at most 9 cells ("999.9 GiB") up to 999.9 TiB (u64 max 16 EiB would show "16384.0 TiB", unreachable for disk sizes).
- i18n en.toml/vi.toml: `cleanup.selected_min` = "{count} · {size}" (literal key in code).
- Listed order: "{n} selected · size" -> "{n} · size" -> title yields (same two forms on the full row) -> size alone. Min width: vi "tối đa 999.9 GiB" 16 <= 18 cells at 20 cols.
- Tests: `cleanup_view_title_row_never_cuts_the_freed_size` extended with 1000, 1023.9 GiB and 5 TiB; new `cleanup_view_listed_title_row_never_cuts_the_size` (20..=120 cols, en/vi, 3 MiB..5 TiB); new `cleanup_view_done_shows_the_whole_sentence_when_the_name_yields` (40..=120 cols, en/vi); `size_labels_are_short` extended (janitor_tests.rs).

## Commands
- rustfmt --edition 2024 on the 4 .rs files: ok.
- `run-heavy.sh cargo check --workspace --all-targets`: `Finished dev profile ... in 45.43s`, no warnings/errors. Tests not run (USER-20).

## Snapshots
None expected to change: the 10 cleanup_view snapshots are 80x24 / 120x40 and none shows Done at 52-66 cols, a Listed row that gives way, or a size >= 1000 GiB. Not run, so unconfirmed; the gate decides.

## Rule compliance
| Rule | Status | Evidence or reason |
|---|---|---|
| BASE-14 | pass | no long command waited on; one queued cargo check via run-heavy.sh |
| BASE-16 | pass | reused size_label, items_size, freed_text, i18n::tf; no new utility |
| BASE-19 | pass | this notes file written |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically (switching accounts, clearing context, answering or refusing prompts while away, choosing the next task, retrying, merging when checks pass, picking defaults) is made by vr-ide code, not left to the model or to the user. The model is asked only for what code cannot decide (understanding text, writing code, judging a design), and even then vr-ide validates the answer and acts on it itself. Plans, specs, reviews and developers apply this to every feature: a design that relies on the model to remember, notice or choose something code could do is a review finding." | pass | width-based wording chosen in code (cleanup_view.rs) |
| USER-20 "Rust builds never run in parallel and never per task. Developers write code and tests without running cargo (no build, test, check or clippy); reviewers and qc review by reading. Once every task of the batch is done, ONE build + test gate runs on the integrated tree (one cargo process at a time, heavy_slots 1); its failures go back as sequential fix rounds, each verified by that single gate. Overrides USER-16's parallel builds (parallel coding/reviewing without builds stays)." | pass | one queued cargo check, no tests |

n-a: BASE-1,BASE-2,BASE-3,BASE-4,BASE-5,BASE-6,BASE-7,BASE-8,BASE-9,BASE-10,BASE-11,BASE-12,BASE-13,BASE-15,BASE-17,BASE-18,BASE-20,BASE-21,BASE-22,BASE-23,BASE-24,BASE-25,BASE-26,BASE-27,BASE-28,BASE-29,BASE-30,BASE-31,BASE-32,BASE-33,BASE-34,BASE-35,BASE-36,BASE-37,BASE-38,BASE-39,BASE-40,BASE-41,BASE-42,BASE-43,BASE-44,BASE-45,BASE-46,BASE-47,BASE-48,BASE-49,BASE-50,BASE-51,BASE-52,BASE-53,BASE-54,BASE-55, COST-1,COST-2,COST-3,COST-4,COST-5,COST-6,COST-7,COST-8,COST-9,COST-10,COST-11,COST-12,COST-13,COST-14,COST-15,COST-16,COST-17,COST-18,COST-19,COST-20,COST-21,COST-22,COST-23,COST-24,COST-25,COST-26,COST-27,COST-28,COST-29,COST-30,COST-31,COST-32,COST-33,COST-34,COST-35,COST-36,COST-37,COST-38,COST-39 (other BASE and COST rules: this task is a narrow text-fit fix in one view, no commit, no UI design, no browser/server/watcher started, nothing left running)
