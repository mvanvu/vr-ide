# FIX-lint

Started 2026-12-22T14:19:07+07:00
- Files changed: crates/vr-window/src/picture.rs, crates/vr-window/src/scale.rs, crates/vr-media/src/svg.rs, crates/vr-ide/src/media.rs, crates/vr-ide/src/media_tests.rs, crates/vr-ide/src/media_svg_tests.rs
- Tests added: none (no behaviour change)
- Changes: `chunks_exact(_mut)(4)` -> `as_chunks(_mut)::<4>().0` (svg.rs, picture.rs, scale.rs x3); the scale.rs test helper `rgba` became unneeded (`.0.to_vec()`) and is deleted; media.rs got aliases `Checker` and `Placement` for `clippy::type_complexity`; the duplicate `answer` is deleted and imported from media_tests. No `#[allow]`.
- Commands run + result:
  - clippy first run (clippy.log): exit 101, vr-window and vr-media; vr-ide showed 2 more after those (clippy2.log).
  - final clippy (clippy3.log, after the last edit): exit 0
```
    Checking vr-remote v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-remote)
    Checking vr-media v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-media)
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 12.95s
```
  - `rustfmt --edition 2024 --check <changed files>`: exit 0
  - `cargo fmt --all --check`: exit 1, only in files not changed here: crates/vr-ide/src/lib.rs (order of `mod media_svg_tests` / `mod media_reconnect_tests`), crates/vr-media/src/raster/tests.rs (two line wraps)
- Deviations from the plan: none
- Out-of-scope issues noticed: the fmt drift above (not edited: BASE-1, BASE-38)
- Finished 2026-12-22T14:41:30+07:00

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| dialog answer helper in svg tests | media_tests.rs | reused `media_tests::answer`, now pub(crate) |

## Failure cases
n-a: lint-only edits, no new behaviour.

## Self-review
`as_chunks::<4>().0` yields the same whole 4-byte groups as `chunks_exact(4)` and drops the same remainder. Aliases are the same types. No test run (batch mode, the gate runs them).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only clippy errors and the helper |
| BASE-4 | pass | trimmed final clippy output above |
| BASE-5 | pass | clippy through run-heavy.sh |
| BASE-6 | pass | no comment added |
| BASE-9 | pass | no check removed, no allow added |
| BASE-11 | pass | none of those commands used |
| BASE-14 | pass | background task, ended turn until notified |
| BASE-16 | pass | Reuse table |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes created at start, times from date |
| BASE-20 | pass | grep for `answer` in svg tests; clippy --all-targets compiles all uses |
| BASE-24 | pass | no git command |
| BASE-25 | pass | fmt check run (exit 1 in untouched files, quoted above); workspace clippy exit 0 |
| BASE-38 | pass | rustfmt on changed files only |
| BASE-54 | pass | logs in qa-artifacts/FIX-lint, named target dir |
| BASE-56 | pass | one-line substitutions and two aliases |
| COST-1 | pass | wrapped, one run at a time |
| COST-3 | pass | no polling |
| COST-5 | pass | both background tasks completed, nothing running |
| COST-8 | pass | grouped commands |
| COST-16 | pass | clippy output to log files |
| COST-31 | pass | Self-review above |

n-a: BASE-3 no behaviour change
