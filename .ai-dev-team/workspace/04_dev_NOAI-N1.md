# N1 - Disk Cleanup: team janitor removed

## Progress
Janitor deleted; registry write, input stamp and throttle in `cleanup::tick` now run for the manual view without any setting. Setting `cleanup.team` retired silently (D-NOAI-5), `disk_floor_gb` kept (low-space notice).

## Files changed (worktree .worktrees/noai-n1, base 0544bfe)
- deleted: crates/vr-ide/src/cleanup/janitor.rs, janitor_tests.rs
- cleanup/mod.rs: removed janitor_pass/Hold/janitor_gate/JanitorBody/PassReport/Event/JANITOR_*/HEAVY_*/BATTERY_MIN_PERCENT, worker/rx/full_due/recheck_until/janitor_next, show_notice, Ctx.recheck; tick keeps registry + stamp ungated
- cleanup/probe.rs: dropped heavy_busy, heavy_locks, file_locked, lock_line_matches, heavy_lock_paths, HEAVY_LOCK_NAME, MAX_HEAVY_SLOTS (no other callers; battery probe kept)
- cleanup/cat/mod.rs: Owner::Janitor and ("team") row removed (13 categories); cat/{docker,tools,projects_tests,qc_tools_tests}.rs and commands/cleanup.rs: Ctx.recheck dropped
- commands/cleanup.rs, event_loop.rs, app.rs: comment/text only
- vr-config: cleanup.rs (field, default, mode, check, CLEANUP_CATEGORIES 13, tests; new test the_retired_team_key_loads_silently), settings.rs (RETIRED_SUBKEYS = ["cleanup.team"] skipped in apply_table), defaults/settings.toml
- i18n en/vi: cleanup.janitor_* removed, run_busy/busy reworded
- docs/cleanup.md: janitor paragraphs removed
- tests: cleanup/tests.rs (janitor/heavy/gate tests removed, tick tests kept for registry/stamp), commands/cleanup_tests.rs (heavy_busy impls), place_audit_tests.rs (janitor.rs row), remote_ai_tests.rs (comment)

## Check
One queued `cargo check --workspace --all-targets` (own target dir): first run failed on one leftover `recheck` field in tests.rs; second run: only a dead `ctx_in` warning, removed afterwards. No tests run (batch gate).

## Tests to run at the gate
cargo test -p vr-config; cargo test -p vr-ide cleanup; cargo test -p vr-ide i18n; cargo test -p vr-ide place_audit; commands::cleanup tests.
Not re-checked after removing `ctx_in` and one blank line (no compile run left): cleanup/tests.rs may carry now-unused imports (AtomicUsize) - fix at the gate if warned.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker" | pass | the unattended pass is deleted; the manual view keeps code-decided gates |
| USER-20 "Rust builds never run in parallel and never per task" | pass | two queued cargo checks (second after a failed first), no tests/clippy/build |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | no such names in code, docs, notes |
