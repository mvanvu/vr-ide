# GATE-RED red tests of the batch gate
- Progress: 15:19 read log and code; notes created.

## Failure cases
- test that cannot fail: test media_tests.rs::at_most_two_pictures_are_decoded_at_once (third decode awaited, then `most` checked)
- hidden waiting decode gives up its turn (D-MP-9): test media_tests.rs::at_most_two_pictures_are_decoded_at_once (each tab shown before its picture is expected)
- other cases of the list: n-a: test and audit-table changes only, no product code
- Progress: 15:5x points 2-5 applied and run; guard fmt run once; clippy stopped on the leader's message (batch gate run by the leader).

## Point 1: BLOCKED (product defect outside my files), test unchanged and still red
`claimed_size` (crates/vr-media/src/raster.rs, `ImageFormat::Png`) reads bytes 16..24 as width and height without checking that bytes 12..16 are `IHDR`. `damaged.png` has no `IHDR`: the bytes read are the text "a decode", so the tab says "too large". Proposed fix: return the size only when `bytes.get(12..16) == Some(b"IHDR")`, else `None`; `check_output` and the decoder limits still check the real size. The existing size tests use a real `IHDR`.

## Changes
- crates/vr-ide/src/media_player.rs: test module spells out `std::os::unix::fs::symlink`.
- crates/vr-ide/src/place_audit_tests.rs: `place_jobs.rs` `guarded` row 1 -> 2. Both marked lines read: `std::fs::metadata` runs only under `place.is_local().then(..)`; `w.watch(path)` uses `watcher_of(place)`.
- crates/vr-ide/tests/ssh_sources.rs: `vr-media` launcher listed. Checked: programs come from `Tools::find` (`find_program`, absolute PATH entries only) or `/proc/self/exe`; `Command::new` with an argument list, no shell; runs on this machine.
- crates/vr-ide/src/media_tests.rs: the decode-limit test waits 500 ms for a third decode (can only miss, never fail falsely) and shows each tab before expecting its picture.

## Commands run
- `cargo test -p vr-ide --lib --locked -- media_tests place_audit_tests`: 71 passed, 1 failed (point 1).
- `cargo test -p vr-ide --test ssh_sources --locked`: 15 passed.
- guard: `cargo fmt --all --check` showed differences only in crates/vr-ide/src/ui/media_view.rs (not mine); clippy: batch gate run by the leader.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| absolute program lookup to confirm the audit reason | vr-core/src/program.rs | existing `find_program`; nothing new |

## Self-review
- correctness, edge cases: ok; test-only and audit-table changes.
- contracts, errors, performance: n-a, no product code.
- tests: not proven: no mutation showed the decode-limit test fail with a limit of 3 (media.rs is not in my files).
- security checks: none loosened.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | git diff of my four files |
| BASE-3 | pass | red run MEDIA-gate/test-g1.log for points 2, 3 |
| BASE-4 | pass | Commands run above; logs in qa-artifacts/GATE-RED/ |
| BASE-5 | pass | tests through run-heavy.sh |
| BASE-6 | pass | one trap comment added in media_tests.rs |
| BASE-14 | pass | background tasks, no polling |
| BASE-15 | pass | only own task stopped with TaskStop |
| BASE-19 | pass | this file |
| BASE-24 | pass | no index or history command |
| BASE-54 | pass | target in qa-artifacts/GATE-RED/target-dev |
| COST-1 | pass | run-heavy.sh |
| COST-26 | pass | named tests only |
| COST-31 | pass | Failure cases and Self-review above |
| AC-5 | pass | media_tests run: only media_tests failure is point 1 |
| AC-8 | fail | point 1: a damaged PNG says "too large" (vr-media/src/raster.rs) |
| SEC-MP-3 | pass | at_most_two_pictures_are_decoded_at_once passed |
| USER-21 | pass | diff holds no names of the listed kinds |
| USER-28 | pass | tests compiled after the last edit; clippy is the leader's batch run |

n-a: BASE-25 and the last check (batch gate run by the leader) · BASE-10 (merged) · BASE-2, BASE-9, BASE-23, BASE-33, BASE-39, BASE-42, BASE-47, BASE-53 (no product behaviour changed) · BASE-7, BASE-8, BASE-12, BASE-13, BASE-17, BASE-18, BASE-20, BASE-21, BASE-22, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-40, BASE-41, BASE-43, BASE-44, BASE-52, BASE-55 (no commit, dependency, removal, outward write, screen or shared data) · BASE-11, BASE-16, BASE-32, BASE-34, BASE-35, BASE-36, BASE-37, BASE-38, BASE-45, BASE-46, BASE-48, BASE-49, BASE-50, BASE-51, BASE-56 (not exercised: no formatter, mutation or runtime claim; D-MP-9 and D-UX4-33 kept)
n-a: COST-2, COST-3, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39, COST-40 (no browser, e2e, leader step or long run in this task) · COST-4, COST-9 (merged)

DONE GATE-RED
