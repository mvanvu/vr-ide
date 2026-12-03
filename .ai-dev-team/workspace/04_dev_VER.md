# VER notes

- Finding: the header already drew " v<CARGO_PKG_VERSION>" in the dim style beside "vr-ide" (`name_line`, both layouts). Nothing to add; the work is the test seam, whole-drop, and the test.
- Where: crates/vr-ide/src/ui/welcome.rs. `version()` returns "0.0.0-test" under `cfg!(test)`, else `env!("CARGO_PKG_VERSION")` (the seam). `name_line` now drops the version whole when " v<ver>" does not fit the pen width (was: cut by the pen) and returns the header width; compact uses it instead of the duplicated concat! to place the branch / folder count.
- Test: crates/vr-ide/src/ui/tests/welcome_tests.rs `the_version_sits_beside_the_name_and_is_dropped_whole_without_room` (120x40, 80x24, 40x12 show "vr-ide v0.0.0-test"; 12x8 shows "vr-ide" with no "v0.").
- Snapshots: version bumps would have changed every snapshot containing the header. With the seam they read "v0.0.0-test" once and stay stable. Expected to change at the gate: every snapshot that currently contains "vr-ide v0.1.0" (111 files in crates/vr-ide/src/snapshots; welcome_*, multi-root, no-folder, and other screens that render the welcome). One-time churn, only that header text.
- Check: `run-heavy.sh cargo check --workspace --all-targets` -> Finished, no warnings. Test not run (USER-20); its 12x8 assertion is unverified until the gate.
- Rustfmt applied to the two changed files.

## Reuse
| Item | Decision |
|---|---|
| existing `name_line` version drawing | extended (seam + whole-drop), nothing new built |

## Rule compliance
| Rule | Status |
|---|---|
| BASE-11 | pass |
| BASE-24 | pass |
| BASE-16 | pass |
| COST-8 | pass |
| USER-20 | pass |
| D177 | pass |
| D228 | pass |
| COMPACT | pass |
