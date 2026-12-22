# FIX5-AG remove the terminal.agent command

## Failure cases
- test vr-config/src/settings.rs::an_unknown_table_warns_once_and_keeps_the_other_settings (old user file with a removed table)
- n-a: screen, server and file-write cases: a pure removal adds no state

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| unknown-table warning | vr-config settings.rs load | existing UnknownSetting path, nothing added |

Progress
- started: places read, editing
- removed; check, tests, snapshots, guard green

## Changes
- Removed the command, its key in both keymap sections, the settings table and struct, i18n, the place table row, tests and docs.
- place_audit_tests.rs: own-place count of commands/terminal.rs 3 -> 2 (the removed function held one marked line).
- commands/terminal.rs: deletions only. add_placed_tab, local_tab_dir and server_tab_dir keep other callers.
- Test added: vr-config settings.rs unknown_table_tests.

## Commands run
- cargo check --workspace --all-targets: Finished, no warnings
- cargo test -p vr-config --no-fail-fast: 40 + 28 + 8 passed, 0 failed
- cargo test -p vr-ide --lib (terminal palette keymap key place legacy default_keymap_obeys_user_5): 654 passed, 1 failed (audit count, then fixed), 3 ignored
- then -- i18n_view (INSTA_UPDATE=always): 12 passed; -- place_audit i18n: 56 passed
- snapshots updated: palette_vi_40x12, palette_vi_80x24
- guard (cargo fmt --all --check, cargo clippy --workspace --all-targets -- -D warnings): exit 0

Grep of the worktree (without target, .git, .ai-dev-team) for
`terminal\.agent|open_agent|agent_cmd|agent_label|AgentSettings|\[agent\]|agent\.command|\.agent\b|[Aa]gent [Tt]erminal|agent tab|coding agent|agent_command|ctrl\+shift\+a([^l]|$)`:
zero hits for the feature. Remaining lines are unrelated: vr-window input/key.rs:9 and key/tests.rs:142 name a key press; vr-core watch.rs:593 is ".agent-tmp".

## Self-review
Diff read: deletions only in terminal.rs; no unused helper (check and clippy clean).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | git status: only the removal, its tests, docs, two snapshots and one audit count |
| BASE-2 | pass | no contract changed; an old table gives the existing UnknownSetting warning |
| BASE-3 | pass | new test seen failing with the warning push removed (qa-artifacts/FIX5-ag/red.log) |
| BASE-4 | pass | "Commands run" above; logs in qa-artifacts/FIX5-ag |
| BASE-5 | pass | cargo runs through run-heavy.sh; nothing left running |
| BASE-6 | pass | no comment added; keymap.toml and app_tests.rs comments only shortened |
| BASE-11 | pass | no stash, checkout, restore or branch switch |
| BASE-14 | pass | long runs ended by task notification, no sleep loop |
| BASE-16 | pass | Reuse table above |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | these notes were created before the first edit |
| BASE-20 | pass | grep above: zero hits for the removed names |
| BASE-23 | pass | command, both key sections, place table, settings, i18n and docs all removed |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | cargo fmt --all --check and cargo clippy --workspace --all-targets -- -D warnings: exit 0 |
| BASE-32 | pass | AC-3 and USER-22 applied as briefed |
| BASE-34 | pass | the guard refused a python heredoc for these notes; written with the Write tool instead |
| BASE-38 | pass | rustfmt on two changed files only |
| BASE-45 | pass | AC-3 matches 01_spec-fix5.md |
| BASE-51 | pass | settings.rs copied before the mutation and copied back |
| BASE-54 | pass | logs in qa-artifacts/FIX5-ag, build in the worktree target |
| BASE-56 | pass | deletions only, plus one regression test |
| COST-1 | pass | run-heavy.sh for check, tests, fmt, clippy |
| COST-3 | pass | no sleep or polling |
| COST-8 | pass | grouped reads and edits |
| COST-13 | pass | scratch files under qa-artifacts/FIX5-ag |
| COST-16 | pass | full output in log files, summaries read |
| COST-26 | pass | vr-config plus the filtered vr-ide lib tests only |
| COST-31 | pass | "Failure cases" and "Self-review" sections |
| COST-38 | pass | check and related tests only, no full suite |
| COST-39 | pass | no process left behind |
| AC-3 | pass | grep above; unknown_table_tests; vr-config 76 tests pass |
| USER-22 ""remove everything" means everything — no compatibility stubs, no retired-name strip lists, no clean-up code kept for the removed feature, no mention left in code, tests, i18n or docs" | pass | grep above: zero hits |

n-a: BASE-9, BASE-10, COST-4, COST-9 (merged into another rule or no input added) · BASE-8, BASE-12, BASE-15, BASE-17, BASE-21, BASE-22, BASE-28, BASE-29, BASE-31, BASE-33, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-53 (no dependency, process stop, new name, schema, container, outward system or credential) · BASE-35, BASE-50, BASE-52, COST-12, COST-18, COST-19, COST-20, COST-21, COST-22, COST-24, COST-27, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader or verifier rules) · BASE-7, BASE-13, BASE-26, BASE-27, BASE-30, BASE-36, BASE-37, BASE-44, BASE-46, BASE-47, BASE-48, BASE-49, BASE-55, COST-2, COST-5, COST-6, COST-7, COST-10, COST-11, COST-14, COST-15, COST-17, COST-23, COST-25, COST-28, COST-37 (not exercised by a pure removal)
