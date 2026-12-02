# Review T2 (team): test-only

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/tests/team_content.rs: read (whole diff); also check-team.py (bytecode/ROOT handling) and ai/team.rs content().

## Findings
No blockers or majors.
- minor: tree_from_git gives untracked-not-ignored files exec=false regardless of disk mode; fine only if build.rs does the same for untracked files. Not reachable in CI (files are tracked).
- minor: the "skipped: python3 missing" message is eprintln, shown only with --nocapture; the tests report ok. Acceptable, but not loud.

## Checks
- Non-vacuous: red proofs in qa-artifacts/T2-team show 5 seeds each failing with its own named problem (test asserts needle); embedded-red-bytes/-set show byte and file-set failures. Real-tree test asserts exit 0.
- PYTHONDONTWRITEBYTECODE=1 set on every run; seeded copies are in CARGO_TARGET_TMPDIR (outside the tree), copy skips __pycache__; real-tree run is in place but writes no bytecode (check-team.py also sets dont_write_bytecode).
- Content check compares set/bytes/exec bit with git ls-files -s plus -o --exclude-standard (ignored files excluded), skips tracked-but-deleted; bytes compared against disk only after the set matches git. An ignored __pycache__ does not fail it.
- No network, no claude. python3 missing -> skip; git missing -> skip with message.
- Cost: targeted run 7.8s test time, about 20s with build.
- Tree untouched (git status clean in worktree).

## Rule check T2
| Rule | Status |
|---|---|
| AC-T6 | pass |
| SEC-T4 | pass |
| BASE-50 | pass (no project-tree change by review) |
| BASE-54 | pass |

APPROVED
