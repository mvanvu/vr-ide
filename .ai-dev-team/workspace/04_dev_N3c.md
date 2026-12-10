# N3c Remove workspace grant hook + change review

## Progress
- Deleted: ai/roots.rs, roots_tests.rs, changes.rs, changes_tests.rs, review.rs, channel.rs (only existed for the roots hook; claude/codex now start with no settings file), ui/ai_changes.rs, ui/tests/ai_changes_view_tests.rs, ai_changes_tests.rs, tests/hook_roots.rs. No ai_changes_view snapshots existed.
- Callers removed: AiSession/AiPanel change+grant fields, start_program grant/settings code, tab-bar `±N` badge and BarHit::Changes, changes list rows in ai panel + mouse, diff tab (tabs.rs title, editor_view diff gutter/spans/styles, layout diff_head, ui/mod header), status bar diff status, commands ai.changes/keep/revert (registry, keymap defaults, place_table AI_CHANGES, place.rs f_ai_changes, i18n cmd + place.f_ai_changes), DialogAction::AiRevert, file.rs own_save, app.rs changes_dir/sweep setup, i18n [ai_roots] and remote_ai.not_available_note (+ picker note), place_audit_tests rows, vr-config keymap tests, remote_ai_tests (two tests removed, assertions adjusted), vr-ide Cargo deps `similar` and `ignore`.
- main.rs: `hook-roots` dispatch is now `exit(0)` (stub, cli::ai_roots_hook kept for the N2 merge).
- Dead items removed: TermTab::force_kill, time::to_utc, places::test_set_live, ai_tests::pass. TermTab::hang_up made `#[cfg(test)]` (only a test uses it). `links::OPENER` left (warning in lib test build only) for N3d. vr-config `ai_edit_all_workspaces` left for N4 (its config test stays).
- Compile: `cargo check --workspace --all-targets` run twice (first failed on tests/remote_guard.rs `session.changes`, fixed), second: exit 0, one warning (OPENER). Tests NOT run (USER-20).

## N3b fix items
- F1: `App::load_workspace_in` (called by `load_workspace`, the only production constructor from main.rs) now calls `vr_core::private::protect(<state>/accounts)` (const `app::PRIVATE_ACCOUNTS`, no crate::ai import). Test `private_guard_tests::private_guard_startup_protects_the_accounts_folder` builds the App through the production path and fails without the registration.
- F2: skipped, channel.rs deleted.
- F4: reworded `/ai autoswitch off` comment (settings.toml) and "accounts folder" comments (place_tests, empty_workspace_tests, app_workspace x2, workspace.rs, place_audit_tests) to "private folder".
- F5: removed the empty `dropped` vec in commands/ssh.rs (probe now gets `&[]`).

## Tests to run at the gate
`cargo test -p vr-ide` (i18n_tests::every_english_entry_is_used, place_audit_tests, place_tests, private_guard_tests, remote_ai_tests, ai_tests, ai_view_tests, completion_tests), `cargo test -p vr-config` (config.rs keymap tests).

## Snapshots altered, not regenerated (N8)
ai_view picker frames for remote (note line removed), ai tab bar frames (no `±N`), any status bar frames in the ai panel.

## Failure cases
- Old keymap with `ai.changes` bound: unknown command warning path unchanged (retired keymap list is N4).
- Session start without a settings file: ai_tests start tests (args no longer carry `--settings`); remote_ai strace test asserts no `--settings` for local.
- F1: private_guard_startup_protects_the_accounts_folder.
- n-a: no new network/queue/ownership surface.

## Self-review
Removal only. Risk: ai/mod.rs close() no longer reads serial; tab-bar fit loop simplified (badge removed), layout tests with ai tab widths unchanged otherwise. Not test-run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| private-folder guard | vr_core::private | reused `protect` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker" | pass | startup protects the folder by code; sessions start without model-chosen settings |
| USER-20 "Rust builds never run in parallel and never per task" | pass | two queued cargo check via run-heavy.sh (second only after a failed one), no tests/clippy/build |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | none named in code or notes |
