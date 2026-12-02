# GFX-C S13c review minors (fix mode, be)
Worktree `.claude/worktrees/gfxc` (branch team/gfxc from team/batch 4e29df7).

## Progress
- read: findings, `open_folder_or_workspace` + callers (picker `app_workspace.rs`, `ws_open` in `commands/slash.rs`), `slash::arg_place`, `remote::distinct_folders`, `workspace::check_against`, place_audit MARKED rows.
- code: both findings applied (below); rustfmt --check on the 4 changed files: clean.
- check: queued `cargo check --workspace --all-targets` through run-heavy.sh (result below).

## Changes
1. [minor] fixed — `crates/vr-ide/src/app_workspace.rs`: `open_folder_or_workspace(&mut self, file: LocalPath)`; the hard-coded `At::new(PlaceId::LOCAL, path).local()` inside it is gone. The Open picker (`PickFor::OpenWorkspace`) builds the `LocalPath` from LOCAL (its list is LOCAL's folders). `crates/vr-ide/src/commands/slash.rs`: `ws_path` resolves with `arg_place(app, "ws")` (was `PlaceId::LOCAL`), and `ws_open` builds `At::new(arg_place(app, "ws"), &path).local()`, refusing a non-local place with `<path>: NotLocal` before any read (same message form as `/ws save`). `arg_place` returns LOCAL for `ws` today, so no behaviour change; `/ws add` shares `ws_path` and keeps resolving against LOCAL.
2. [minor] fixed — `crates/vr-ide/src/workspace.rs`: `check_against` is `pub(crate)`; `crates/vr-ide/src/remote/mod.rs` `distinct_folders` keeps a folder only when `check_against(&p, kept…)` is `Ok`. Same result: equal → Duplicate, `p` in `k` → Nested, `p` holds `k` → Contains, exactly the old `p.starts_with(k) || k.starts_with(p)` (equality is covered by `starts_with`). The existing test `distinct_folders_keeps_the_first_of_overlapping_server_folders` covers it unchanged.

## MARKED changes
None. No `// place:` marker added, moved or removed; no new audited pattern on a changed line (`.local()`, `as_path()`, `At::new` are not patterns). `place_audit_tests.rs` untouched.

## Files changed
- crates/vr-ide/src/app_workspace.rs
- crates/vr-ide/src/commands/slash.rs
- crates/vr-ide/src/remote/mod.rs
- crates/vr-ide/src/workspace.rs

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| nesting rule for server folders | `workspace.rs` | reused `workspace::check_against` (now `pub(crate)`) |
| refusal for a non-local `/ws` path | `slash.rs` `/ws save`, `app_workspace.rs` `open_workspace_read` | same `format!("{}: {}", path, DocError::NotLocal)` form |

## Check
`$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (worktree gfxc, shared CARGO_TARGET_DIR gate1/target), log `qa-artifacts/GFX-C/check.log`:
```
    Checking vr-ide v0.1.0 (.../worktrees/gfxc/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 29.89s
[exited with code 0]
```
0 warnings, 0 errors. No cargo test (USER-20). Leftover processes: none reported by the wrapper.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset run; leader commits |
| BASE-24 | pass | no merge conflict, nothing staged |
| BASE-16 | pass | `distinct_folders` reuses `workspace::check_against` (Reuse table) |
| COST-8 | pass | edits via Edit/Write; one perl append; no heredocs |
| USER-20 "Rust builds never run in parallel and never per task … (amended) each task may run ONE queued compile check" | pass | one queued `cargo check --workspace --all-targets` through run-heavy.sh, exit 0; no cargo test |

Place rules: no behaviour change for LOCAL users (`arg_place(app, "ws")` is LOCAL, picker builds LOCAL as before; `distinct_folders` result identical) — pass. place_audit markers and MARKED counts unchanged (no marker moved, no audited pattern added) — pass.

Nothing left running.
