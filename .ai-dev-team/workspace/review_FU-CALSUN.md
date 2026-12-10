# Review FU-CALSUN (commit 5e92aec) — sonnet reviewer, recorded by the leader from the hand-back

Verdict: APPROVED (code + design QA by reading; snapshots and tests at the gate, D-WS2-41).

## Findings
- minor: welcome_calendar.rs, doc comment of `sundays_pink_border_never_reaches_the_lines_of_other_days` — first line ~105 columns; re-wrap if the guard complains.

## Rule check FU-CALSUN
| ID | Status | Evidence |
|---|---|---|
| D-WS2-40 | pass | sunday_edge(r, j) pink for j 6/7 where a Sunday cell touches; vertical rule_style(has(r,6) && (j==6||j==7)); horizontal only j==6; meets() unchanged |
| BASE-3 | pass (by reading) | bordered-grid test asserts weeks[1] x44 pink (old code sep); never-reaches-others test requires pink at x0+42 where Sunday touches |
| BASE-20 | pass | README line 312 still accurate |
| USER-21 | pass | no foreign names |
