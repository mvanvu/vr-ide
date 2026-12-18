# GF-CI notes
Cause: Theme::default() picks Indexed(237) when COLORTERM is not truecolor/24bit (CI runner); the test demanded Color::Rgb.
Fix (worktree /home/vu-dev/DEV/vr-ide-wt/gf-ci, branch team/gf-ci, UNCOMMITTED: guard denied git add): crates/vr-ide/src/explorer_icon_tests.rs reads the grey via crate::theme::to_rgb (handles Rgb and Indexed>=16); product code untouched; unused Color import removed.
Proof: before (env -u COLORTERM TERM=dumb CI=true) explorer test FAILED (qa-artifacts/GF-CI/ci-env-before.log); after: passes in both envs (ci-env.log, ci-env-truecolor.log). No other test failed because of the colour mode.
Open: find_tests::the_box_fields_keep_their_rows_with_the_terminal_shown fails at master HEAD in both envs (find_bar height 0, not env related; find code belongs to the other developer, untouched).
## Rule compliance
| Rule | Result |
| BASE-11 | pass (worktree only) |
| BASE-37 | pass |
| COST-26 | pass |
| BASE-38 | pass |
