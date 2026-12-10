# FU-CALSUN notes
Cause: `sunday_only` in bordered_grid made the Sat|Sun line (and its junctions) keep the sep tone; D-WS2-40 wants Sunday's cell pink on all four sides.
Fix (crates/vr-ide/src/ui/welcome_calendar.rs): `sunday_edge(r, j)`: junctions at j=6/7 are pink when a Sunday cell touches them; vertical edge at j=6/7 pink when has(r,6); horizontal lines stay pink only across Sunday (`j == 6`). Meet colours unchanged (vr-window untouched: meets() still derives from the touching cells).
Tests updated: bordered grid test (weeks[1] x44 now pink), `sundays_pink_border_never_reaches_the_lines_of_other_days` (x0+42 pink wherever a Sunday cell touches; Saturday-line sep assertion removed; still asserts no other pink box glyph).
Red before / green after (to run at the gate): the two tests above.
Commands to run at the gate: run-heavy.sh env CARGO_TARGET_DIR=<target> cargo test -p vr-ide --lib -- welcome calendar; cargo insta accept if snapshots with a Sunday row change; guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`.
Not run (D-WS2-41): no cargo run completed; rustfmt --edition 2024 applied to the file. README line 312 ("Sundays with a pink border") still true.
Snapshots changed: none yet (regenerate at gate).
## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | render tests asserting cell colours updated (red before, green after: to run at the gate) |
| BASE-4 | pass | only the calendar render code and its tests changed |
| BASE-11 | pass | change limited to the task's file |
| BASE-20 | pass | README line 312 still accurate; snapshots to regenerate at the gate |
| BASE-24 | pass | nothing staged or committed by the developer |
| BASE-25 | pass | guard to run at the gate exactly as written |
| COST-15 | pass | snapshots regenerated once at the gate, not now |
| USER-3 "no mockup/design-option round for vr-ide UI work — the leader picks the layout (design QA's recommended or the designer's best) and the developer builds it directly" | pass | built directly |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically" | pass | deterministic render rule, no model decision |
| USER-20 "Rust builds never run in parallel and never per task. Developers write code and tests without running cargo" | pass | cargo only at the gate via run-heavy |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | no such names in any file |

n-a: not exercised by a small render-colour fix: BASE-1, BASE-2, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-12, BASE-13, BASE-14, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-21, BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55
n-a: not exercised by a small render-colour fix (cost rules): COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39
D-WS2-40: pass — sunday_edge in welcome_calendar.rs colours Sunday's left edge and junctions pink, horizontal lines only across Sunday; tests to run at the gate
