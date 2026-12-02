# Review T1d (team) — CHANGES_REQUESTED? no: APPROVED with 2 minor findings

check-team.py from a scratch copy of 49f47a7: ok (40 files, 21 packs).

Findings
- [minor] SKILL.md:235 (Progress to the user) — the printf form does not say how note text containing a single quote is written. Scenario: a note such as `T3 didn't pass` pasted into `'<note text>'` ends the quoted string and the shell fails or mangles the line. Fix: add "(write an apostrophe as `'\''`)". Verified: `'it'\''s'` prints `it's`, backticks and `$(id)` in the text print literally, `%` in text is safe.
- [minor] leader-guard.py:1269 NOTE_TIME / TIME_REASON — the guard still catches a literal time in the old forms (`echo "- 11:50 x"`, `printf '- 11:50 x\n'`, `printf '%s\n' '- 11:50 x'` all flagged), but the new form passes a literal time as an argument unflagged: `printf -- '- %s %s\n' '11:50' 'x'` returns None. The SKILL text admits only the `date` case carries no literal. Fix: also flag `HH:MM` as a lone quoted printf argument, or accept the gap in a comment. No check-team case documents it either way.

Checks
1. Single-quoted text never expands backticks / `$(...)` (run and confirmed); the old-form future time is still caught; the new check-team case (date + single-quoted text with backtick and `$(y)`) expects no flag — passes.
2. TIME_REASON agrees with SKILL.md. grep over assets/team: no remaining recommendation of the unquoted heredoc. leader-guard.py:79 recommends a heredoc with a quoted delimiter, which is safe and consistent.
3. Item 35 is clear and measurable (second CHANGES_REQUESTED in a row on the same class, redesign, decisions.md). It sits after 33 and 34 sits above 32, so the list order was already off; 35 is unique within the verdict-gate list.
4. Monitor grep case added for the monitor and the five other agent types (not denied) — meaningful. The note case only proves "no flag from the time check", not that the SUBST guard allows it (minor, untested).
5. CHANGES.md row present and accurate.

## Files read
CHANGES.md read; check-team.py read; leader-guard.py read; SKILL.md read; rule-packs.md read.

## Rule check T1d
| Rule | Status | Evidence |
| --- | --- | --- |
| BASE-1 (diff matches the task) | pass | 5 files, all in scope |
| BASE-50 (no project-tree edits by reviewer) | pass | scratch copy only; this file is the requested report |
| tests (check-team) | pass | ok output above |

APPROVED
