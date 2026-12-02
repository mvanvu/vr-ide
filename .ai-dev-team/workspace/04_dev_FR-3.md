# FR-3 notes
- Worktree base was stale (b90dac5); fast-forwarded to master 801233b (no commit).
- INSTA_UPDATE=no cargo test -p vr-ide: 7 failed (6 listed + slash_tests::render_slash_mode), all insta snapshots.
- Regenerated once (INSTA_UPDATE=always on the 3 failing groups); 16 .snap files changed, all only the DSK row / rows it shifts, plus removal of stale assertion_line metadata and a stale multi-width annotation.
- the_exited_banner_keeps_both_actions_at_40_columns asserts on snapshot render_exited_terminal_40x12 (DSK row added).
- Rerun: 1250 passed, 0 failed, 7 ignored. fmt exit 0, clippy exit 0 (2 existing vr-term manifest warnings).
- Logs: qa-artifacts/FR-3/
