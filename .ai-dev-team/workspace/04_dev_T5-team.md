# T5 Docs for the built-in dev team
- [start] notes created
- README.md: "Dev team" section before "Window and terminal" + contents link.
- docs/team.md (new): start, accounts and automatic switching (intended behaviour from spec/plan; to be re-checked against T4b), files (`<state_dir>/team/<hash>/vr-team`, read-only, rewritten if damaged, cleanup, `.lock`), remote (local only), `.ai-dev-team/`, rule flow (`team-rules/*`, never merged), old plugin removal, later phases.
- Verified: links resolve (commands.md, keymap.md, docs/team.md); `ai.start_team` and `/team [@account]` match docs/keymap.md and docs/commands.md; no plugin-install step (grep).
- Guard via run-heavy: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> `Finished dev profile ... in 1m 03s`, exit=0.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | only README.md and docs/team.md; no staging/commits; notes from start |
| COST | pass | guard once via run-heavy; no polling; nothing left running; no python |
| AC-T8 | pass | README/docs describe start, location, update flow; plugin only mentioned as "remove it" |
Counts: 3 pass, 0 n-a. Nothing left running.
