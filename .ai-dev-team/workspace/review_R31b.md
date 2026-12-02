# Review R31b

Verdict: PASS (no blockers). Read-only review; no cargo run (the dev's reported test and audit results are taken from the notes, not re-run).

## Checks

- Remote early returns come first: `commands/file.rs:350` (`answer_replace`) and `:677` (`keep_mine`) return with the `not_available` notice before `doc.find`, any stat, `take_version` or write. OK.
- Markers are honest:
  - `app.rs:2038`: `recheck` returns at 2025 for a remote window. OK.
  - `app_workspace.rs:966/972/983/989/992/994`: `save_workspace` returns at 943. OK.
  - `workspace.rs:204`: `open_workspace_from` returns through `place_allows(RECENT_WORKSPACES)` at 642 before `from_file`. OK.
  - `file.rs` `take_version` (callers `open_replace` and `answer_replace`): `answer_replace` is now guarded. OK.
  - `file.rs` `doc_version` marker: its only caller, `prompt_external_change_with`, is reached from `app.rs:2059` (after the `recheck` guard), `file.rs:97` (after the `save_doc` guard at 68) and `keep_mine` (guarded). OK.
  - The audit scanner accepts a marker in the comment block above a line, so the markers above the extra comment lines at `app_workspace.rs:972/994` and `workspace.rs:204` count.
- MARKED counts: the diff adds exactly 1 (app.rs), 2 (app_workspace.rs), 3 (commands/file.rs) and 1 (workspace.rs) markers, and the table moves by the same amounts. I did not run the audit test.
  - Plain `grep -c "place:"` gives 13/8/8/13 for app.rs, app_workspace.rs, workspace.rs and commands/file.rs. These counts include other marker kinds and mentions of "place:" in prose, so they are not comparable to MARKED.
- Tests prove both fixes:
  - `remote_file_tests.rs:1210` drives `answer_replace` and `answer_external_change(on_save=true, button=0)`, which reaches `keep_mine`. It checks the local decoy is untouched (`snapshot`), the remote file is untouched, no dialog is open and the buffer is kept. Both Lows are covered.
  - The new PATTERNS (`DiskVersion::of_path`, `.save_overwrite_seen`, `.check_disk()`, `.disk_version()`) are the Low 2 guard, enforced by the audit.
- Out of scope: the three non-file.rs production files changed comments only (`app.rs`, `app_workspace.rs` and `workspace.rs`). No behaviour change.

## Findings

- Low, `remote_file_tests.rs:1218`: the test asserts the buffer still contains "mine" and the snapshot is unchanged, but does not assert that the not_available notice was raised. Nit: optionally assert `notices(&app)` is non-empty.
- Nit, `file.rs:353/680`: the notice text uses "This command" for both paths; acceptable since they are unreachable in practice (defence in depth).
