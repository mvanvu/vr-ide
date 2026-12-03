# GF4
Cause: test's `heads` filter matched every line containing "measuring…", including the total line "Found so far (5 items), still measuring…" (3 vs 2). Code is right (AC-D1). Fix: exclude the total line from the category-head filter in cleanup_tests.rs. No snapshot involved. No cargo run (USER-20).
## Rule compliance
BASE-1..55, COST-1..39: n-a: no cargo run, one test filter edited. USER-20 pass, USER-13 n-a.
DONE GF4
