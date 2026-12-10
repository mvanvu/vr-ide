# N3a — Remove AI auto-clear and restart

## Progress
Deleted: ai/auto_clear.rs, ai/auto_clear_tests.rs, ai/claude_screen.rs, ai/restart.rs, src/ai_claude_screen_tests.rs.
Removed the users: `ai.clear_context` command (ai/mod.rs), `AiPanel.auto_clear` / `restarts` fields, hand-off file creation + `VR_IDE_HANDOFF` env + `add_run` in `start_program`, `auto_clear.typed` calls, `spawn::HANDOFF_ENV`, event_loop ticks (restart, auto_clear), place_table AI_CLEAR row, place.rs feature line, place_audit_tests auto_clear row, mod lines in ai/mod.rs and lib.rs.
Config: keymap.toml `shift+f6` binding removed in both tables (and its comment); vr-config/tests/config.rs lists adjusted.
i18n (en+vi): `[auto_clear]` section, `ai.clear_context`, `place.f_ai_clear`, `ai_roots.restart_stuck`, `ai_roots.restart_failed`.
Restart: restart.rs was driven by ai/roots.rs `sync` (not auto-clear), and needed claude_screen::idle, so it went too. roots.rs `sync` now only breaks the roots file and warns once (`ai_roots.sync_failed`); no restart is planned. roots_tests: restart assertions removed, test `a_planned_restart_waits_over_a_draft_below_an_empty_prompt_row` deleted, HANDOFF logging removed from the fake claude, state-folder test uses plain files in the state dir.

## Left for later tasks
- N3b/N4: ai/roots.rs itself (and `ai_roots.sync_failed`), vr-config `ai_auto_clear*` settings fields + validation + tests/config.rs lines (nothing in vr-ide reads them now), docs/keymap.md rows (line 85, 135) and README "Clearing a session's context", ai/roots_tests.rs `/s/ai/handoff/...` path literals (harmless strings), retired-keymap list so a user keymap with `ai.clear_context` is skipped silently.
- No snapshots changed.

## Tests to run at the gate
cargo test -p vr-ide (i18n_tests::every_english_entry_is_used, place_audit_tests, ai::roots_tests, config), cargo test -p vr-config.

## Evidence
`cargo check --workspace --all-targets` (run-heavy, CARGO_TARGET_DIR qa-artifacts/NOAI/target): Finished, no warnings (run before the last i18n key deletion of two unused keys; tests not run per USER-20).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker" | pass | only removal of model-driven features; no new model-dependent decision |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued cargo check via run-heavy.sh; no tests/clippy/build |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named in code or notes |
