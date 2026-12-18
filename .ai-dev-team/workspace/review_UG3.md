# Review UG3
No findings. The kill-9 assertions are unchanged. The new lookup needs a line that starts with `▸` or `▾` and contains `srv-kill`, so it matches only the explorer's SSH row. Cause 1 is an environment issue: a stale git-ignored `dist/server`, not code.
## Rule check
| Rule | Status | Evidence |
|---|---|---|
| Test oracle not weakened | pass | The diff changes only the row lookup. Readiness and the 2 s no-leftover checks are untouched. |
| Row lookup specific | pass | `starts_with(['▸','▾'])` plus `srv-kill`. The welcome host line is indented, so it no longer matches. |
| Root-cause analysis | pass | The version-string mismatch and the stale dist build are consistent with the logs. The final log shows 15 passed. |
## Files read
ssh_e2e.rs (diff and context), 04_dev_UG3.md, ssh_e2e-final.log
APPROVED UG3
