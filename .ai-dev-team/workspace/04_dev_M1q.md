# M1q: Monitor store quick pass

Follow-ups of the M1 review.

## Changes

- `orch/store.rs`: `OrchestratorLock::is_for(&self, repo)` (pub(crate)) compares the repo's `.vr-team/` identity with the lock's, the same rule as the `WrongRepo` check in `BoardStore::open`.
- `orch/mon_store.rs`: new `MonStoreError::WrongRepo`; `open_as` refuses an Owner whose lock is not for `repo` before anything is created (SEC-M12).
- Doc note at the Owner branch of `open_as`: approvals reset on every Owner open, so a runtime (M6b/M8) must keep one Owner handle. Behaviour unchanged.

## Tests added (mon_store.rs)

| Test | Guards |
|---|---|
| `a_lock_of_another_repo_is_refused_for_an_owner` | `is_for` check in `open_as`; also asserts nothing created |
| `a_foreign_owned_store_file_is_refused_with_its_folder_fine` | file owner check in `read_raw` (handle uid changed after the folder chain was opened) |
| `a_link_put_in_the_files_place_after_the_read_is_refused_on_write` | `statat` check in `write_locked` (link planted inside the `update` closure, after the read) |
| `an_owner_open_removes_leftover_temp_files_only` | `sweep_temps_locked` removes `.monitor.json.vr-tmp-*`, keeps other files |

## Mutation check

Original saved in `qa-artifacts/M1q/mon_store.rs`. Mutations: `false &&` on the file owner check, the `statat` regular-file guard, the sweep filter and the `is_for` check; all four new tests failed together (12 passed, 4 failed), and the first mutation alone failed only the foreign-file test. The original was copied back and `cmp` was identical.

## Verification

`orch::` lib tests: 296 passed, 4 ignored. `cargo fmt --check` and `cargo clippy -p vr-ide --all-targets -- -D warnings` clean. `target-m1q` cleaned.
