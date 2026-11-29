# Review T8 (sonnet) — APPROVED
(Saved by the leader from the reviewer's hand-back; the reviewer was told not to write files.)

## Findings (minor)
1. crates/vr-ide/src/commands/search.rs:20 — module doc still says ctrl+r is a global project-replace key; it now reaches the project box via BOX_COMMANDS.
2. search.rs open_workspace_folder, None branch — switching to the all-folders scope with a kept query clears results but does not re-run the search (open_folder ends with start(app)); call start(app) when the query is non-empty; the replacing guard could be shared with open_folder.
3. search.rs active_workspace_folder — with the explorer focused on root B and the active file in root A, ctrl+shift+s searches A while ctrl+n uses B. Matches D22's order; noted for the user, not a defect.

## Rule check T8
| Rule | Result |
|---|---|
| BASE-1, 2, 3, 4, 5, 9, 16, 20, 23, 25, 32, 35, 45, 50 | pass |
| COST | pass |
| AC-14, AC-15 | pass (context_keys_tests) |

Files read: keymap.toml, app.rs, commands/search.rs, commands/explorer.rs, event_loop.rs, lib.rs, ui/mod.rs, context_keys_tests.rs, app_tests.rs diff; other test files via diffstat. Doc leftovers for T4: docs/keymap.md:59,:107; README.md:253,:278 (old ctrl+r).
