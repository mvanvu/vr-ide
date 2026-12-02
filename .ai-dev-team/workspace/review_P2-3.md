# Review P2-3 (orch scheduler) — APPROVED

Files read: crates/vr-ide/src/orch/sched.rs (read; whole diff). board.rs read only for Status, valid_id, schedulable. `cargo test -p vr-ide --lib -- orch::sched`: 12 passed.

Design choices: overlap for developer work only, and deps/security gate for queued rows only, both match the dev-team rules. Reviewers and QC read a branch, so they never conflict on files. A fix round of a row already past its deps and threat model is fine. Fix rounds still count against max_agents and file overlap.

Checks: glob overlap is conservative. Braces are expanded, with unbalanced or more than 64 alternatives treated as overlap. `**`, `[..]`, wild-vs-wild and directory prefixes give overlap. A literal against a `*` segment is matched properly. Deps parse `ID`, `ID merged`, `ID done` joined by `, + &`. External deps resolve case- and space-insensitively. Prose and `P2-8b (contract)` are blocked as unparseable. Caps are per kind, priority is fix then review/qc then queued, and blocked reasons are specific.

## Findings (all minor)
1. [minor] sched.rs `files_overlap` / `check` — a running developer with empty `files` never overlaps. Scenario: the caller passes `Running{role: Developer, files: []}` (files unknown), so every queued row passes the overlap check. This is non-conservative, against the module's own rule. Fix: in `check`, treat a developer entry with empty files as overlapping everything. Add a test.
2. [minor] sched.rs `check` — a review/qc row with an empty or unusable Files cell is blocked ("Files cell names no usable file"), though verifiers do not use files. Scenario: a row whose Files cell is prose stays unreviewed forever. Fix: require files only for Developer role, or accept it and state it in the reason. The test `unparseable_files_and_problem_rows_never_ready` pins the current behaviour.
3. [minor] parse_deps — the real boards hold prose such as `none (worktree from master)`, `T1 (workspace.rs)`, `design: —; build: C2, I1 merged`. All of these will block with "unparseable Depends cell". This is correct per brief and visible in the reason. The leader should know every such row needs a hand edit, or P2-7 should normalize. Optionally accept a trailing `( ... )` note.
4. [minor] tests — gaps. No test for running developers counting against max_agents, for the external id `all`, or for a fix row with unmet deps and a security tag (the design choice is unpinned). Add 2-3 asserts.
5. [minor, info] a dependency on a dropped or split row reports "waiting for X", the same as an unfinished one. A distinct reason would help the user.

Rule check P2-3
| Rule | Status | Note |
|---|---|---|
| BASE | pass | one file; fmt/clippy line in notes; tests prove the behaviour |
| COST | pass | heavy via run-heavy.sh per notes; my test run was light, own target dir |
| AC-O3 | pass | deps, overlap, caps, security gate and unparseable files covered by tests; the finding 1 gap is minor |

## Quick pass
Commit 52b3a36: findings 1, 2, 4, 5 fixed with tests; finding 3 addressed by an actionable unparseable-Depends reason (prose deps still block, by design). No regression; test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 1704 filtered out; finished in 0.01s
Verdict: APPROVED.
