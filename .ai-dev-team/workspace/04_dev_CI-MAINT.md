# CI-MAINT cleanup aside test sees transient maintenance.lock
- Files changed: crates/vr-ide/src/cleanup/cat/projects_tests.rs (the `git` fixture helper)
- Tests added: none (the fixture is the fix; existing assertions unchanged)
- Commands run: rustfmt --edition 2024 --check on the file: clean. cargo not run (project rule: one build and test per batch); gate command for the batch: `cargo test -p vr-ide --lib cleanup::cat::projects::tests`
- Root cause: every fixture repo (cargo, cargo_old, cargo_project, node and the rest) is built only through the `git` helper. `git commit` runs `git maintenance run --auto` (gc.auto / maintenance.auto default on, autoDetach on), which on the slower CI runner detached into the background and held `.git/objects/maintenance.lock` while the test took its `before` tree, then removed it before `after`; the oracle then listed it as gone. Local runs finish it before the snapshot.
- Change: the helper passes `-c maintenance.auto=false -c gc.auto=0 -c gc.autoDetach=false`, so no background git process is ever started. The oracle (`starts_with("e2e/target")`) is untouched.
- Other builders checked: grep of `Command::new("git")` in crates: other hits are in other test files with their own trees, not this test's; line ~937 is a fake git binary. No other repo-building path in projects_tests.rs.
- Out-of-scope: none.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| fixture git helper | projects_tests.rs | extended the existing `git` helper |

## Failure cases
- background git after a fixture commit: test cleanup::cat::projects::tests (all fixtures; gate run)
- filtering .git out of the oracle: n-a: assertions unchanged
- sleep: n-a: none added
- other repo-building helper: n-a: all go through `git`

## Self-review
Config only, no behaviour change in the product code; the only background process source (git auto maintenance) is disabled.

## Rule compliance
| Rule | Status |
|---|---|
| BASE-3 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| BASE-11 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| BASE-38 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| BASE-51 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| BASE-54 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| COST-5 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| COST-8 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
| LIFE-1 | pass | root cause traced to git auto maintenance in the fixture helper; no cargo, git write, or extra file; no process left running; see notes above |
