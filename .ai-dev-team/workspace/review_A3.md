# Review A3 (worktree a3, commit 6063690)
No blocker/major/minor findings.

## Files read
crates/vr-ide/src/ai/picker.rs read; crates/vr-ide/src/event_loop.rs read; crates/vr-ide/src/ai_account_tests.rs read (diff only, as test evidence).

## Notes
- Other account lists: tab_menu.rs:221/349 (open_remove), commands/completion.rs:436, ai/mod.rs:1440 named_accounts all call accounts::for_tool on the global state_dir at open time, so none is a per-window snapshot. Only Picker rows were cached; now synced.
- Stamp: record (inode via rename, size, mtime/ctime ns) + accounts/ dir (mtime/ctime ns). Add+remove in one second: record is replaced by rename so the inode and ns times differ; folder rename/create/remove changes accounts/ mtime/ctime. Coarse-mtime filesystems still covered by the inode change of the record. Stamp is taken before the rows are read, so a race is caught by the next check.
- Cost: 2 symlink_metadata per STORE_CHECK (1 s), only when app.ai.picker is Some; no loop of its own (rides background_pass).
- A2 merge: a2 worktree (uncommitted) touches only limits.rs, limits_tests.rs, switch.rs, ai_switch_tests.rs; neither event_loop.rs nor picker.rs. The only adjacency is the one hunk in background_pass between limits::check and switch::tick; no textual conflict now. sync takes/replaces app.ai.picker within one call, no interaction with switch::tick.
- Design QA of picker states: selection, open name field text, folder step, second step and back are preserved across a rebuild (test + real-build two-window repro before/after). Stale second step for a removed account fails at ready() with the existing message (no data risk). Accepted.

## Rule check A3
| Rule | Verdict | Evidence |
|---|---|---|
| User report (global scope) | pass | all 5 list sites read the global store; picker now follows it; repro after: ws2 shows gamma/delta without a key |
| D63 | pass | own-config row only without accounts (last assertion of the test) |
| D64 | pass | add flow untouched |
| BASE (red->green, notes, guard) | pass | red output in notes, green test, guard exit 0, package run exit 0 |
| COST (<=2 lstat/s only with picker) | pass | picker.rs sync early-return when no picker / < 1 s |
| A2 race / merge risk | pass | no shared file; no switch::tick interaction |
| Stamp correctness | pass | see notes |

APPROVED
