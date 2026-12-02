# FR-18b

Fixed the post-merge red from FR-18 in crates/vr-ide/src/remote_file_tests.rs only.

- `remote_file_rename_then_save_on_a_slow_link_saves_the_new_name`: now asserts no dialog, b.txt = "a\nb\n", a.txt gone, doc clean.
- Added `remote_file_rename_then_a_server_change_then_save_asks` (no other test covered it): rename, server b.txt changes, save -> RemoteChange{on_save:true}, server keeps "theirs" (SEC-R14).
- Other tests asserting the old false prompt after rename/move: none (grep of RemoteChange/rename/move_to).

## Commands
- cargo test -p vr-ide remote_file: 38 passed, 0 failed (changed tests x3 ok).
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh: Finished, no warnings.
- Note: one earlier run showed unrelated tests failing (varying set, ran while my new test was still wrong); later full runs were green.

## Rule compliance
| Rule | Status |
|---|---|
| BASE | pass |
| COST | pass (nothing left running) |
| SEC-R14 | pass (conflict check covered) |
