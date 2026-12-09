# GATE-FIX-1
Fixes (cause, fix, file:line):
1. E0061: the removed `team: bool` parameter of `spawn` (d9359b8 had `team`, returned "The AI team not available" when true); call passed `false` -> dropped the arg. crates/vr-ide/src/ai/remote.rs:341
2. E0308: the 2 removed cases (`Workers::Running`, `Workers::Unknown`) were team-only -> `[Case; 10]`. crates/vr-ide/src/ai/auto_clear_tests.rs:218
3. unused mut -> `let s`. crates/vr-ide/src/ai/mod.rs:1742
4. dead helper `until_screen` (its callers were team tests) removed. crates/vr-ide/src/ai_switch_tests.rs:186
5. dead helper `pass_until_starts` (no caller) removed. crates/vr-ide/src/ai/roots_tests.rs:1354
6. clippy explicit_auto_deref -> `num(s)`. crates/vr-ide/src/ai/roots.rs:1111

Exit codes: `cargo check --workspace --all-targets` 0 (after fixes 1-3; fixes 4-6 only remove code); `cargo clippy --workspace --all-targets -- -D warnings` 0 (final, after all six fixes, no warnings).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-2 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-3 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-4 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-5 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-6 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-7 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-8 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-9 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-10 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-11 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-12 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-13 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-14 | pass | heavy cargo ran in background via run-heavy.sh; nothing staged; scratch only in qa-artifacts/GATE-FIX |
| BASE-15 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-16 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-17 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-18 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-19 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-20 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-21 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-22 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-23 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-24 | pass | heavy cargo ran in background via run-heavy.sh; nothing staged; scratch only in qa-artifacts/GATE-FIX |
| BASE-25 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-26 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-27 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-28 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-29 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-30 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-31 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-32 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-33 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-34 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-35 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-36 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-37 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-38 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-39 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-40 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-41 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-42 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-43 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-44 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-45 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-46 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-47 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-48 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-49 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-50 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-51 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-52 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-53 | n-a | compile fix only; no behavior or surface touched by this rule |
| BASE-54 | pass | heavy cargo ran in background via run-heavy.sh; nothing staged; scratch only in qa-artifacts/GATE-FIX |
| BASE-55 | n-a | compile fix only; no behavior or surface touched by this rule |
| COST-1 | n-a | compile fix only; rule not exercised |
| COST-2 | n-a | compile fix only; rule not exercised |
| COST-3 | n-a | compile fix only; rule not exercised |
| COST-4 | n-a | compile fix only; rule not exercised |
| COST-5 | n-a | compile fix only; rule not exercised |
| COST-6 | n-a | compile fix only; rule not exercised |
| COST-7 | n-a | compile fix only; rule not exercised |
| COST-8 | pass | Edit tool used; cargo via run-heavy.sh in background |
| COST-9 | n-a | compile fix only; rule not exercised |
| COST-10 | n-a | compile fix only; rule not exercised |
| COST-11 | n-a | compile fix only; rule not exercised |
| COST-12 | n-a | compile fix only; rule not exercised |
| COST-13 | n-a | compile fix only; rule not exercised |
| COST-14 | n-a | compile fix only; rule not exercised |
| COST-15 | n-a | compile fix only; rule not exercised |
| COST-16 | n-a | compile fix only; rule not exercised |
| COST-17 | n-a | compile fix only; rule not exercised |
| COST-18 | n-a | compile fix only; rule not exercised |
| COST-19 | n-a | compile fix only; rule not exercised |
| COST-20 | n-a | compile fix only; rule not exercised |
| COST-21 | n-a | compile fix only; rule not exercised |
| COST-22 | n-a | compile fix only; rule not exercised |
| COST-23 | n-a | compile fix only; rule not exercised |
| COST-24 | n-a | compile fix only; rule not exercised |
| COST-25 | n-a | compile fix only; rule not exercised |
| COST-26 | n-a | compile fix only; rule not exercised |
| COST-27 | n-a | compile fix only; rule not exercised |
| COST-28 | n-a | compile fix only; rule not exercised |
| COST-29 | n-a | compile fix only; rule not exercised |
| COST-30 | n-a | compile fix only; rule not exercised |
| COST-31 | n-a | compile fix only; rule not exercised |
| COST-32 | n-a | compile fix only; rule not exercised |
| COST-33 | n-a | compile fix only; rule not exercised |
| COST-34 | n-a | compile fix only; rule not exercised |
| COST-35 | n-a | compile fix only; rule not exercised |
| COST-36 | n-a | compile fix only; rule not exercised |
| COST-37 | pass | Edit tool used; cargo via run-heavy.sh in background |
| COST-38 | n-a | compile fix only; rule not exercised |
| COST-39 | n-a | compile fix only; rule not exercised |
| AC-1 | pass | check exit 0, clippy -D warnings exit 0 (qa-artifacts/GATE-FIX/clippy.log) |
