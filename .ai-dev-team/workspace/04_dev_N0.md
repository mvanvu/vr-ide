# N0 Hoist generic helpers out of ai/ (prep for removing all AI features)
- Progress: all hoist-table items moved; callers (non-AI and AI modules) updated; ai/ still compiles; one queued `cargo check --workspace --all-targets` run, clean (no errors, no warnings in output tail).
- Files changed (crates/vr-ide/src/):
  - NEW `time.rs` (+ `pub mod time;` in lib.rs): `now_secs`, `days_from_civil`, `civil_from_days`, `utc_offset`, `parse_tzif`, `clock`, `Zone` (+ `load_zone`, `valid_zone_name`, `ZONE_MAX`). Tests moved along: zone-file parse + clock (from ui/ai_changes.rs), `local_zone_follows_tz_and_localtime` (from ai/limits_tests.rs), plus one new civil-date round-trip test.
  - NEW `cleanup/size.rs` (`size_label` + its test moved from cleanup/janitor_tests.rs); callers: cleanup/mod.rs, janitor.rs, ui/cleanup_view.rs, commands/cleanup.rs, commands/cleanup_tests.rs.
  - `app.rs`: new `App.state_dir: Option<PathBuf>` (set where `AiPanel.state_dir` was set, in `App::load`); `ai/mod.rs`: field removed; every `app.ai.state_dir` (ai/*, commands/*, cleanup/mod.rs, reload.rs, links.rs, app_workspace.rs, tests) is now `app.state_dir`.
  - `remote/mod.rs`: `host(app, place)` and `remote_of(app, place)` hoisted from ai/remote.rs (now imports them); callers: app_workspace.rs, commands/workspace.rs, commands/explorer.rs, place_jobs.rs, remote/lifecycle.rs, remote/forget.rs, ui/ai_view.rs, explorer_tests.rs.
  - `links.rs`: `OPENER`, `opener_command` (ai/login.rs now calls them there); opener test moved to links_tests.rs (option-like-argument test stays in ai/login.rs).
  - `remote/connect.rs`: `internal_vars` + `RETIRED_TEAM_VARS` (test moved into a new `internal_vars_tests` module); ai/spawn.rs, ai/mod.rs, ai/login.rs call it there.
  - i18n en/vi: `ai_place.not_connected` -> `place.not_connected` (in `[place]`), `[ai_place]` keeps only `not_local`; callers app_workspace.rs, commands/workspace.rs updated. No orphan key.
  - Other callers re-pointed to `crate::time::*`: ai/{usage,limits,switch,tab_menu,usage_sync,review,mod}.rs, ui/{welcome,welcome_accounts,welcome_calendar,ai_view,ai_changes}.rs, cleanup/{mod,cat/docker}.rs, commands/cleanup.rs, event_loop.rs and the AI/welcome test files.
  - `place_audit_tests.rs`: `time.rs` added to LOCAL_STATE (the zone-file reads left ai/limits.rs and ui/ai_changes.rs); the `ui/ai_changes.rs` marker row removed.
- Tests added: `time::tests::civil_dates_round_trip`, `links_tests::opener_gets_the_argument_without_browser`, `remote::connect::internal_vars_tests::internal_variables_are_picked_out_of_the_environment`; moved: `size_labels_are_short`, `zone_file_offsets_are_read_and_damaged_files_refused`, `local_zone_follows_tz_and_localtime`, `launcher_refuses_option_like_arguments` (renamed part of the opener test), `path_is_cleaned` (env half moved to connect.rs).
- Commands run + result: `run-heavy.sh cargo check --workspace --all-targets` (CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/NOAI/target): `Finished dev profile` with no errors. No tests run (USER-20: batch gate).
- Deviations: none. `recovery::civil_from_days` (an older duplicate of the same algorithm) left alone, out of the task's list.
- Out-of-scope issues noticed: the hoisted `remote_of`/`host` still carry the AI-era names in doc comments only; rustfmt not run (multi-line `.state_dir` chains may want reflow at the gate).

## Tests for the gate
- `time::tests::*`, `cleanup::size::tests::size_labels_are_short`, `links_tests::opener_gets_the_argument_without_browser`, `ai::login` tests, `remote::connect::internal_vars_tests::*`, `place_audit_tests` (LOCAL_STATE entry for time.rs exists, no marker row left), `i18n_tests` (unused/parity keys: `place.not_connected`), `limits_tests`/`usage_tests` (Zone path moves), welcome/cleanup snapshots unchanged.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| time helpers location | `grep civil_from_days` | found `recovery::civil_from_days` duplicate; moved the ai/usage ones to new `time.rs` as the task says |
| place host text | `grep fn host` | moved the single existing fn to remote/mod.rs |

## Failure cases
- Pure move: n-a: no new behaviour; existing tests of every moved item moved with it.

## Self-review
- Every moved item grepped for leftover old paths (`usage::now_secs`, `limits::Zone`, `ai_changes::clock`, `ai::remote::host`, `janitor::size_label`, `ai_place.not_connected`, `.ai.state_dir`): none remain.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the hoist list |
| BASE-2 | n-a | not exercised by this move |
| BASE-3 | n-a | pure move; moved tests cover |
| BASE-4 | n-a | not exercised by this move |
| BASE-5 | pass | cargo only through run-heavy.sh |
| BASE-6 | n-a | not exercised by this move |
| BASE-7 | n-a | not exercised by this move |
| BASE-8 | n-a | not exercised by this move |
| BASE-9 | n-a | not exercised by this move |
| BASE-10 | n-a | not exercised by this move |
| BASE-11 | pass | no checkout/restore/stash on the main tree |
| BASE-12 | n-a | not exercised by this move |
| BASE-13 | n-a | not exercised by this move |
| BASE-14 | n-a | not exercised by this move |
| BASE-15 | n-a | not exercised by this move |
| BASE-16 | pass | Reuse table above |
| BASE-17 | n-a | not exercised by this move |
| BASE-18 | n-a | not exercised by this move |
| BASE-19 | n-a | not exercised by this move |
| BASE-20 | n-a | not exercised by this move |
| BASE-21 | n-a | not exercised by this move |
| BASE-22 | n-a | not exercised by this move |
| BASE-23 | n-a | not exercised by this move |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | n-a | not exercised by this move |
| BASE-26 | n-a | not exercised by this move |
| BASE-27 | n-a | not exercised by this move |
| BASE-28 | n-a | not exercised by this move |
| BASE-29 | n-a | not exercised by this move |
| BASE-30 | n-a | not exercised by this move |
| BASE-31 | n-a | not exercised by this move |
| BASE-32 | n-a | not exercised by this move |
| BASE-33 | n-a | not exercised by this move |
| BASE-34 | n-a | not exercised by this move |
| BASE-35 | n-a | not exercised by this move |
| BASE-36 | n-a | not exercised by this move |
| BASE-37 | n-a | not exercised by this move |
| BASE-38 | n-a | not exercised by this move |
| BASE-39 | n-a | not exercised by this move |
| BASE-40 | n-a | not exercised by this move |
| BASE-41 | n-a | not exercised by this move |
| BASE-42 | n-a | not exercised by this move |
| BASE-43 | n-a | not exercised by this move |
| BASE-44 | n-a | not exercised by this move |
| BASE-45 | n-a | not exercised by this move |
| BASE-46 | n-a | not exercised by this move |
| BASE-47 | n-a | not exercised by this move |
| BASE-48 | n-a | not exercised by this move |
| BASE-49 | n-a | not exercised by this move |
| BASE-50 | n-a | not exercised by this move |
| BASE-51 | n-a | not exercised by this move |
| BASE-52 | n-a | not exercised by this move |
| BASE-53 | n-a | not exercised by this move |
| BASE-54 | n-a | not exercised by this move |
| BASE-55 | n-a | not exercised by this move |
| COST-1 | n-a | not exercised by this move |
| COST-2 | n-a | not exercised by this move |
| COST-3 | n-a | not exercised by this move |
| COST-4 | n-a | not exercised by this move |
| COST-5 | n-a | not exercised by this move |
| COST-6 | n-a | not exercised by this move |
| COST-7 | n-a | not exercised by this move |
| COST-8 | n-a | not exercised by this move |
| COST-9 | n-a | not exercised by this move |
| COST-10 | n-a | not exercised by this move |
| COST-11 | n-a | not exercised by this move |
| COST-12 | n-a | not exercised by this move |
| COST-13 | n-a | not exercised by this move |
| COST-14 | n-a | not exercised by this move |
| COST-15 | n-a | not exercised by this move |
| COST-16 | n-a | not exercised by this move |
| COST-17 | n-a | not exercised by this move |
| COST-18 | n-a | not exercised by this move |
| COST-19 | n-a | not exercised by this move |
| COST-20 | n-a | not exercised by this move |
| COST-21 | n-a | not exercised by this move |
| COST-22 | n-a | not exercised by this move |
| COST-23 | n-a | not exercised by this move |
| COST-24 | n-a | not exercised by this move |
| COST-25 | n-a | not exercised by this move |
| COST-26 | n-a | not exercised by this move |
| COST-27 | n-a | not exercised by this move |
| COST-28 | n-a | not exercised by this move |
| COST-29 | n-a | not exercised by this move |
| COST-30 | n-a | not exercised by this move |
| COST-31 | n-a | not exercised by this move |
| COST-32 | n-a | not exercised by this move |
| COST-33 | n-a | not exercised by this move |
| COST-34 | n-a | not exercised by this move |
| COST-35 | n-a | not exercised by this move |
| COST-36 | n-a | not exercised by this move |
| COST-37 | pass | one queued cargo check, run-heavy |
| COST-38 | n-a | not exercised by this move |
| COST-39 | n-a | not exercised by this move |
| USER-13 "vr-ide code is the primary decision maker" | pass | "Every decision that code can make deterministically ... is made by vr-ide code, not left to the model or to the user." no decision logic changed |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued cargo check through run-heavy.sh, no tests/clippy/build |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | neutral names only |
