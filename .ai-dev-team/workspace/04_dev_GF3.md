# GF3 gate fix (W1 recent row)
- welcome_tests: `a_click_on_a_recent_workspace_opens_it` renamed `..._adds_its_folders`; expects [a,b,c] (D-WS2-1a). Code right, test predated W1.
- nested_add: CODE wrong. The recent-row add put a gone folder in as a missing root (Workspace::from_paths keeps missing roots on purpose for workspace files). W1's test and notes say a gone folder is refused with a notice, as the other add paths do. Fix in app_workspace.rs `finish_add_all` per-folder loop: `!path.is_dir()` -> NotFound warning, skipped. The empty-window adopt branch is unchanged (keeps its file whole).
- Not run (USER-20: no cargo). rustfmt --check clean on the changed files.

## Rule compliance
BASE-1..55 and COST-1..39: n-a: except BASE-24/38 (no staging; rustfmt only on changed files) and COST (no cargo run) pass. USER-13 pass: code decides the refusal.

DONE GF3
