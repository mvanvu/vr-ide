# FR-2: ai_tests BROWSER tests independent of the caller's BROWSER

## Cause
Production (`ai::history::stray_vars`, SEC-38) drops an inherited `BROWSER` that is a vr-ide login launcher for every child. The tests expected the child to see the caller's raw `BROWSER`, so they failed when the caller's value was a launcher (every shell inside vr-ide; `/tmp/x` alone passes).

## Change (crates/vr-ide/src/ai_tests.rs only, no production change, no set_var)
- New `child_browser()`: caller's `BROWSER`, or "unset" when it is unset or `login::is_helper_browser` (the production rule).
- `claude_gets_browser_env`, `an_unusable_vr_ide_path_gives_no_browser_and_one_notice`: `inherited = child_browser()`.
- The "never set in vr-ide's own environment" assertion now compares the raw `var_os` before/after (stronger, not weaker).
- Pre-edit copy: $TEAM_WS/qa-artifacts/FR-2/ai_tests.rs.orig (from HEAD).

## Runs (`cargo test -p vr-ide --lib ai_tests::`)
Red before (caller BROWSER=.../ai-login/bin/vr-ide-login.claude.example_1): 2 failed, 45 passed
 (`left: "unset"`, `right: ".../vr-ide-login.claude.example_1"`). `BROWSER=/tmp/x` alone was already green before.
Green after: BROWSER=/tmp/x -> 47 passed; BROWSER=launcher path -> 47 passed; BROWSER=/a/vr-ide-login.claude.w:/usr/bin/x -> 47 passed; `env -u BROWSER` -> 47 passed.

## Guard
`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh: rc=0.

## Rule compliance
| Rule | Status |
|---|---|
| BASE-10 related tests only | pass |
| BASE-11 no checkout/restore/stash | pass |
| BASE-14 no polling | pass |
| BASE-24 no stage/commit | pass |
| BASE-38 formatter on changed file only | pass |
| BASE-51 copy before change | pass (red proof was env-only; original saved) |
| COST-8 Edit tool / no heredoc rewrite | pass |
| COST-9 nothing left running | pass |
| other BASE/COST | n-a |

DONE
