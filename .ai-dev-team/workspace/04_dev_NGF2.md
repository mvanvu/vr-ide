# NGF2 gate fix (bug, be)

## Findings
1. remote_guard terminal start [LOCAL active]: the TEST was wrong, production is right. The old AI start asserted on `app.ai.sessions[0].tab` (the session's own tab). The converted test read `app.terminal.tabs[0]`, which in a mixed window is the SSH place's own `SSH: <host>` tab (always remote). The terminal place rule (`new_tab_place` = `active_place`, commands/terminal.rs) was not changed. Fix: record `before = tabs.len()`, assert one tab added, assert `tabs[before].is_remote() == (active == Ssh)`. Same strength, now on the new terminal.
2. vr-config template test: assertion now `"\n[remote]\n"` (table headers stay uncommented per lib.rs doc); still guards that the template contains the table section and loads as defaults.
3. clippy: `.get(before)` in legacy/tests.rs; single-element loop removed in slash_tests.rs.
4. fmt: rustfmt --edition 2024 on the listed files plus commands/workspace.rs (its diff was at workspace.rs under commands/).

## Files changed
crates/vr-ide/tests/remote_guard.rs, crates/vr-config/src/lib.rs, crates/vr-ide/src/legacy/tests.rs, crates/vr-ide/src/slash_tests.rs; fmt only: vr-config settings.rs, tests/config.rs; vr-ide cleanup/cat/mod.rs, commands/{cleanup,completion,terminal,workspace}.rs, place_tests.rs, session_tests.rs, theme.rs, ui/layout.rs, ui/tests/welcome_tests.rs.

## Results
- cargo test -p vr-config: ok (31 + 8 passed).
- cargo test -p vr-ide --test remote_guard: 24 passed, 0 failed.
- clippy --workspace --all-targets -D warnings: exit 0.
- cargo fmt --all --check: clean.
Snapshots: none altered or orphaned.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker" | pass | no model-side decisions added; test-only and format changes |
| USER-20 "Rust builds never run in parallel and never per task" | pass | only the named targets, one at a time via run-heavy.sh |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named |
