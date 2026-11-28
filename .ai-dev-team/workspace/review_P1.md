# Review P1: APPROVED

No blocker or major findings.

## Findings
- [minor] CLAUDE.md rows 1.0.37, 1.0.39 and 1.0.42 (old change-log rows) were edited. The cswap clauses were removed from each row, and the new 1.0.46 row records the removal. The repo CLAUDE.md does not forbid editing old rows. It only forbids naming projects in rows, and it says rows of the same unpushed version share one row. The edit is acceptable, and it also leaves no cswap text anywhere. If the user wants history kept verbatim, restore the old clauses and keep only the new row.

## Verification
- `grep -rni "cswap|account_switch|account switch"` over the repo: the only hit is skills/security-review-checklist/references/attack-classes.md:85. That line is about app data surviving logout or an account switch inside the audited app. It is unrelated, so it stays.
- Hand-off step 1: "(an account to allow, ...)" became "(a token to refresh, ...)" and the sentence still reads correctly.
- Hand-off step 2 ("Say when the user can leave"): the cswap and `local.md` condition is gone. The sentence still runs from the user-side checks to the `✅ You can leave now` message, the `⏳ Not ready` variant, and the board line `hand-off: ready/pending`.
- Error handling: the account-switch row is removed. The "Usage limit, auth expired, permission denied" row remains: no retry, write gaps.md, report, resume on "continue". This matches D37.
- project-profiling template: the `account_switch` line is removed. The neighbouring `leader_guard` and `monitor` lines are unchanged.
- No Phase 0 check, report line or test scenario mentions cswap. test-scenarios.md:33 (usage-limit flow) already matches D37.
- No behaviour changed beyond the removed rule: the diff is 6 insertions and 7 deletions across 3 files.
- New row 1.0.46 (CLAUDE.md:81). plugin.json is at 1.0.45 and rows 77-80 are already 1.0.46, so one row per change follows the existing pattern and the versioning rule.
- `python3 scripts/check-plugin.py`: `ok: 40 files, 21 rule packs`.

## Rule check P1
| Rule | Result | Note |
|---|---|---|
| No cswap/account-switch residue (rule, hand-off, Phase 0, error row, template, report) | pass | grep clean apart from attack-classes.md:85 |
| Surrounding text coherent | pass | hand-off, error table and away-run steps read correctly |
| No unrelated behaviour change | pass | 3 files, removals only, plus one new log row |
| Change log follows the repo CLAUDE.md | pass | no ban on editing old rows (see the minor note); no project names; the version rule is respected |
| check-plugin.py | pass | ok |

## Files read
- /home/rainy/DEV/ai-dev-team/CLAUDE.md: read (diff and context)
- /home/rainy/DEV/ai-dev-team/skills/dev-team/SKILL.md: read (diff and context)
- /home/rainy/DEV/ai-dev-team/skills/project-profiling/SKILL.md: read (diff)
- /home/rainy/DEV/ai-dev-team/skills/dev-team/references/test-scenarios.md: read (lines 30-36)
- /home/rainy/DEV/ai-dev-team/skills/security-review-checklist/references/attack-classes.md: read (grep hit, line 85)

APPROVED
