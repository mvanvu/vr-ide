# R31b notes

- Low 1: `answer_replace` and `keep_mine` (commands/file.rs) return early with the not_available notice when `is_remote()`, before any local stat or write. Test: `remote_file_local_replace_answers_return_before_any_local_call` (remote_file_tests.rs).
- Low 2: PATTERNS gain `DiskVersion::of_path`, `.save_overwrite_seen`, `.check_disk()`, `.disk_version()`. New `// place: guarded` markers at file.rs (take_version, doc_version, keep_mine), app.rs recheck, app_workspace.rs (2), workspace.rs from_file. MARKED: app.rs 10, app_workspace.rs 6, commands/file.rs 10, workspace.rs 8.
- Verified: lib place_audit+file 265 passed, remote_guard 11 passed, fmt clean, clippy -D warnings clean.
