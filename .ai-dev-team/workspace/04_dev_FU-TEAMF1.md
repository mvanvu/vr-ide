# FU-TEAMF1
Added the 12 Team command ids to PALETTE_HIDDEN (crates/vr-ide/src/commands/palette.rs, existing mechanism); new test in crates/vr-ide/src/dialog_tests.rs; snapshot render_palette_80x24 (Team: Show Agent row gone); docs README.md, docs/keymap.md, docs/commands.md, docs/team.md.
Runs: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p vr-ide --lib palette` -> ok, 45 passed; `-- dialog_tests ai_team orch_ slash_tests render_` -> 239 passed, 0 failed.
## Rule compliance
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | only the palette filter, one test, one snapshot, docs |
| BASE-3 | pass | dialog_tests::palette_hides_every_team_command_but_they_stay_registered (failed to compile-pass logic before: ids listed) |
| BASE-4 | pass | outputs above |
| BASE-5 | pass | cargo via run-heavy.sh |
| BASE-11 | pass | no checkout/restore/stash/reset |
| BASE-20 | pass | docs/README/keymap/commands/team.md updated; snapshot render_palette_80x24 regenerated once |
| BASE-23 | pass | commands stay registered (test asserts find()), keys/slash/views untouched |
| BASE-25 | pass | fmt --check && clippy -D warnings passed |
| COST-37 | pass | all cargo through run-heavy.sh |
n-a: BASE-2, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-12, BASE-13, BASE-14, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-21, BASE-22, BASE-24, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55, COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-38, COST-39 (and USER-13 pass: fixed const list in code; USER-20 pass: one queued compile at a time; USER-21 pass: no foreign names)
DONE

## Round 1 (QC_FAIL: D-WS2-28)
- `/team board`, `/team monitor`, `/team monitor on|off` added (commands/slash.rs `team`): board/monitor run `team.board`/`team.monitor` through `run_command`; on/off go through `commands::team::monitor_set` (same SSH place check as `team.monitor_toggle`) and `monitor_tab::switch(app, Some(on))`; `toggle` is `switch(app, None)`. `/team monitor <other>` is refused; an unknown word is still taken as an account name and opens no view. The `/team` slash row already maps to the local-only AI_TEAM place rule.
- Completion: `/team` now completes board, monitor, monitor on, monitor off, report, update, hangs-up, iam-back (commands/completion.rs).
- Tests (red first: `team_slash_words...` failed before the code): ai/monitor_tab_tests.rs `team_slash_words_open_the_views_and_switch_the_monitor` (board, monitor, on, on again, off, bad word refused, unknown word opens nothing), slash_tests.rs `team_completion_lists_its_words`.
- Docs: README, docs/team.md (lines 19, 30, 37, 44, 68 and the rest of "AI: Start Team" mentions now `/team`), docs/commands.md (`/team` row, `ai.team_update` not in palette), docs/keymap.md rows.
- Runs: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` passed; `cargo test -p vr-ide --lib -- slash_tests monitor_tab palette team_` -> 316 passed, 0 failed (includes docs_table_matches_the_registry).
- Rule table unchanged: BASE-1/3/4/5/11/20/23/25, COST-37 pass; USER-13/20/21 pass.
DONE

### Round 1 added scope (D-WS2-31)
- PALETTE_HIDDEN also holds remote.connect, remote.disconnect, remote.retry, remote.forget, ssh.connect (crates/vr-ide/src/commands/palette.rs); crates/vr-ide/src/remote/* untouched.
- Tests: dialog_tests `palette_hides_every_team_and_ssh_command_but_they_stay_registered` (hidden, still registered, not found by id nor by "SSH:", "Connect to Host", "Forget Target"); `palette_key_column_shows_the_one_key` skips the hidden remote.connect (ctrl+f1). The section menu still runs remote.forget by id: existing `remote_forget_tests::forget_from_the_section_menu_of_an_ssh_header` passes.
- Docs: docs/remote.md, docs/commands.md, docs/keymap.md, README.md now point to ctrl+f1, /remote, /ssh, the section menu, Enter on the header.
- Guard: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p vr-ide --lib -- palette dialog_tests slash_tests forget welcome app_tests` exit 0, all tests ok (earlier run: remote_/team_/monitor_tab ok, 750 passed).
DONE

- Quick pass 1: repaired the corrupted first doc line and reflowed the palette-test doc comment in crates/vr-ide/src/dialog_tests.rs; no code change; no other pasted fragment in `git diff master -- crates`. fmt + clippy + `-- dialog_tests palette` exit 0.
DONE

## Quick pass 2
- The two Vietnamese palette snapshots (palette_vi_40x12, palette_vi_80x24) already match the current render (no hidden id listed); deleted stale ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap.new. Grep of all *.snap for the hidden names: only the welcome screen's "SSH: Connect to Host…" row remains (welcome menu, not the palette; unchanged by design) and SSH status/section titles. No code change.
- `cargo test -p vr-ide --lib -- i18n_view_tests palette` -> 55 passed, 0 failed.
- Guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> no output, passed.
- Rule table unchanged and valid (BASE-4/11/20/24/25, COST-15, USER-13/20/21 pass).
DONE
