# T2 notes (team content test)

- Added crates/vr-ide/tests/team_content.rs (3 tests); no Cargo.toml change, ai/team.rs untouched.
- real_tree_passes_the_check: check-team.py on assets/team, exit 0.
- seeded_defects_fail_the_check: 5 seeded copies (stale ai-dev-team: prefix, no description, plugins/cache path, ai-dev-team:dev-team in guard LOAD_SKILLS, no CHANGES.md); each exits non-zero and names the problem (the test asserts the needle).
- embedded_content_matches_the_tree: team::content() vs git ls-files (file set, bytes, exec bit -> 0o500/0o400).
- PYTHONDONTWRITEBYTECODE=1 on every python run; scratch under CARGO_TARGET_TMPDIR.
- Test: 3 passed, 0 failed. Guard (fmt --check && clippy -D warnings via run-heavy.sh bash -c): exit 0.

## Rule compliance
| Rule | Status |
|---|---|
| AC-T6 | pass |
| SEC-T4 | pass |
| BASE-54 | pass |
| COST | pass |

## Guard
Run as: `run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"`

Guard line (exact): `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
Exit code: 0 (last lines: `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 1m 10s`, `exit=0`). An earlier run failed fmt on this file only; fixed with rustfmt on the file, then green.

## Red proof (outputs in qa-artifacts/T2-team/)
Seeded copies run through check-team.py (seeded.out); each exits 1 for its own problem:
- stale prefix: `vr-team/agents/developer.md: stale prefix ai-dev-team:implementation` (1 problem)
- no description: `skills/implementation/SKILL.md: frontmatter description is missing` (1 problem)
- cache path: `SKILL.md: line 82: installed-plugin logic \`plugins/cache\`` (1 problem)
- old guard prefix: `hooks/leader-guard.py: stale prefix ai-dev-team:dev-team` plus a leader-detection case failure (2 problems, both from the seed)
- no CHANGES.md: `CHANGES.md: missing, or without the change log table header` (1 problem)
Embedded-content check run with the built test binary against a modified tree (tree restored after; git status clean):
- one byte appended to vr-team/LICENSE: FAILED `LICENSE: bytes differ` (embedded-red-bytes.out)
- untracked file vr-team/zz_extra.txt added: FAILED `embedded file set differs from the tree` (embedded-red-set.out)
- restored tree: 3 passed. No test was vacuous; no code changed.
