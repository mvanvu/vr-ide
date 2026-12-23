# Verify T WSL (AC-10, AC-13) — QC_FAIL

Base c039c268 + uncommitted diff of `.worktrees/wsl` (branch team/wsl). Single verifier: code review and runtime probes.
Engine: `cargo test -p vr-ide --lib -- qc_` in a detached copy of the tree (TestBackend renders), 6 probes passed (they print behaviour; the findings are read from the output). Developer evidence not rerun: 509 passed / 0 failed, `workspace_ui_tests` 53 passed, red logs `qa-artifacts/WSL/red*.log` (7 + 2 failing before the change).
Probe source: `qa-artifacts/WSL-qc/probe.rs`; output: `qa-artifacts/WSL-qc/probe.log`. The copy and its target folder are removed.

## Files read
| File | Status |
|---|---|
| crates/vr-config/src/recent.rs | read |
| crates/vr-ide/src/app_workspace.rs | read |
| crates/vr-ide/src/commands/welcome_ws.rs | read |
| crates/vr-ide/src/ui/status_bar.rs | read |
| crates/vr-ide/src/ui/welcome.rs | read |
| crates/vr-ide/src/workspace.rs | read |
| crates/vr-ide/src/workspace_ui_tests.rs | read |
| docs/usage.md | read |

## Findings

### [major] WSL-1 (BASE-32, D-FIX5-21, AC-10) crates/vr-ide/src/commands/welcome_ws.rs:81-91 — a newer workspace is hidden by an older, larger one
`superseded` looks for a holder in the whole list. D-FIX5-21 hides only **older** entries, and AC-10 speaks of "earlier, smaller versions".
Scenario: recent list, newest first: `[x]` (open), `[a]`, `[a,b,c]`. Shown: `x`, `a +2`. The folder `a`, used after the 3-folder set, has no line (probe `qc_newer_and_missing`). The user opens one folder daily, switches away, and it is gone from the list.
Fix: look for the holder only among entries in front of `e` in the list (`all[..i]`), and keep the open-entry exception. Add a test with a newer small entry and an older large one. The user's history shape gives the same output, because the large set is the newest there. `docs/usage.md:75` then needs "a newer line".

### [major] WSL-2 (AC-10) crates/vr-ide/src/commands/welcome_ws.rs:81-91,134-137 — an entry with a gone folder hides a usable smaller one
Scenario: `[x]` (open), `[a,b,gone]`, `[a,b]`, in either order of the last two. Shown: `x`, `a +2 (missing)`. The missing line does not open, so `[a,b]`, whose folders all exist, cannot be opened from the welcome (probe `qc_newer_and_missing`). Gone temp folders are part of the user's list.
Spec: the letter of D-FIX5-21 ("inside another listed entry") does not forbid it, and no AC names missing folders. It is judged major because the only line that could be opened is the hidden one. WSL-1's fix covers only the case where the gone set is older.
Fix: an entry in `app.ws_sync.missing` does not count as a holder. Add a test.

### [minor] WSL-3 welcome_ws.rs:89-90 — a repeated folder makes two entries hide each other
`[a,a,b]` with `[a,b]`, or `[a]` with `[a,a]`: both lines disappear (probe `qc_order_and_repeats`; they stay after `push`, stored 2, shown 0). Only a hand-edited `recent.toml` can hold this: add-folder refuses repeats. Fix: a holder must have a folder that `e` has not (or WSL-1's "older only", which removes the mutual case).

### [minor] welcome_ws.rs:1-2 — the file header has one line left unwrapped after the edit (about 120 columns). Re-wrap it.

## Checks asked
1. User's shape (10 stored: a-e open, a-d, a-b, b, a, f, parent, g, two gone), vi and en: 6 lines shown (`alpha-web +4` open, `foxtrot`, parent, `golf`, two `(missing)`). 120x40: 5 drawn, `+1 more` / `+1 mục khác`. 80x24: 4 drawn, `+2`. 40x30: 5 drawn, `+1`, one line each, detail cut from the left. 40x12: no WORKSPACES section (no room), nothing wraps. No comma list in the section, no repeats. The first row still lists names with commas (task CLK).
2. Order suspicion: **refuted**. `RecentWorkspace::same` sorts the roots (recent.rs:44-58), so `[a,b]`/`[b,a]` and three orders never hide each other; `load`/`push` collapse them to one stored entry. Repeated folder: WSL-3.
3. See WSL-2.
4. Add c, remove c, remove b: one entry updated each time; the other window's workspace-file entry and the unrelated `[c]` entry are untouched. Removing the last folder is refused (`LastRoot`), so "to none" cannot happen. Workspace file with folder changes: covered by the developer's test and `remember_folder_change`.
5. Every shown non-open line opened exactly its folders, by click (drawn text holds the name) and by Enter. Missing marks drawn and dimmed as before.
6. Status at 80 and 40 columns: `a +4 · feature/long-branch-name`; long first name at 40: `…ce-front +4 · feature/long-branch-name`; single folder `/t/solo · …` and workspace file `team` as before. Notice: `workspace: a +4 is already the open workspace`. Remaining comma-list name users: app.rs:572 and ui/tabs.rs:319 only (task CLK).

## Rule check T WSL
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff HEAD --numstat`: 8 files, each serves AC-10 or AC-13 |
| BASE-2 | pass | `recent.toml` format unchanged; `replace` only added |
| BASE-3 | pass | red.log 7 failed, red2.log 2 failed before/with mutation |
| BASE-6 | pass | `rule-checks.sh comments`: only `[other]` doc and test comments, English, no history |
| BASE-9 | pass | name and detail pass `safe_text::sanitize` in `list_line` |
| BASE-16 | pass | reuses `ui::tabs::truncate`; `replace` built on `push` |
| BASE-20 | pass | grep `remember_first_folder` in crates, docs, README: 0 hits |
| BASE-23 | pass | add_root, add_root_checked, add_recent_workspace, remove_root and the empty-window path all record |
| BASE-32 | fail | D-FIX5-21 "older entries" not kept (WSL-1); D-FIX5-24 kept |
| BASE-51 | pass | diff holds no probe or mutation; developer kept copies, cmp stated clean |
| COST-26 | pass | related filters only |
| AC-10 | fail | WSL-1, WSL-2 |
| AC-13 | pass | probe `qc_status_and_notice` |
| USER-13 | pass | naming, hiding, updating are all code |
| USER-21 | pass | neutral names in tests and docs; grep of added lines: 0 hits |
| USER-22 | pass | removed helper has no mention left in code or docs |
| USER-25 | pass | docs/usage.md: 3 short plain lines (line 75 changes with WSL-1) |

Note outside the rule list: the developer notes mark BASE-19 `fail` (notes written at the end), so `rule-checks.sh notes-table` reports the task as not done; the leader decides.

## Re-check round 1 — QC_PASS
Base c039c268 + uncommitted diff of `.worktrees/wsl`, detached copy (removed after the run). Probes: 8 passed (`qa-artifacts/WSL-qc/probe-r1.rs`, `probe-r1.log`). Related: `cargo test -p vr-ide --lib -- workspace_ui_tests:: welcome` 116 passed, 0 failed, 1 ignored (`related-r1.log`). Developer evidence not rerun: 224 passed, clippy clean, `fix1-red.log` 3 failed before the fix.

### Files read (this round's diff)
| File | Status |
|---|---|
| crates/vr-ide/src/commands/welcome_ws.rs | read |
| crates/vr-ide/src/workspace_ui_tests.rs | read |
| docs/usage.md | read |

### Findings
| ID | State | Evidence |
|---|---|---|
| WSL-1 | fixed | `[x]`, `[a]`, `[a,b,c]` shows `x`, `a`, `a +2` |
| WSL-2 | fixed | usable `a +1` is listed beside `a +2 (missing)`, in either order |
| WSL-3 | fixed | `[a,a,b]`+`[a,b]` and `[a]`+`[a,a]` show one line each |
| WSL-4 | fixed | header re-wrapped |

- Late missing check: before it answers, the line is not yet returned (`+2 more`); after it, the list gains `a +1`, the count reads `+3 more`, the keyboard selection stays on the same workspace (lines 2, 3 and 5 tried) and a click on the returned line opens it.
- User's shape of list: the same 6 lines before and after the check (only the `(missing)` marks appear), no repeats. A smaller folder set used more recently than the large one now has its own line, as D-FIX5-21 ("older") says.
- Earlier probes replayed: add/remove, click and Enter on every line, status line and notices unchanged.
- No new finding.

### Rule check T WSL (reopened rows)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | round diff changes only the fix, its tests and one docs line |
| BASE-3 | pass | fix1-red.log: 3 new tests failed first |
| BASE-32 | pass | D-FIX5-21 "older entries" kept: holders come from `all[..i]` |
| AC-10 | pass | probes above |
| USER-25 | pass | docs/usage.md: one plain line |
