# T1d team — rule-text fixes

Files (worktree /home/rainy/DEV/vr-ide/.claude/worktrees/team-t1d):
- assets/team/vr-team/skills/dev-team/SKILL.md (Progress: note lines via `printf -- '- %s %s\n' "$(date +%H:%M)" '<text>' >> file`)
- assets/team/vr-team/skills/dev-team/references/rule-packs.md (§8 verdict gate item 35)
- assets/team/check-team.py (note-time case for the printf form; `grep -rn "git add -A" <dir>` allowed for monitor and other agent types)
- assets/team/CHANGES.md (row)

Findings:
- Guard future_note_time looks for a literal `- HH:MM`; the printf form has `%s`, so no literal time, accepted (new case passes).
- The guard's own TIME_REASON message (leader-guard.py ~line 1275) still recommends "`- $(date +%H:%M) …` in an unquoted heredoc or echo". Not edited (guard is out of scope); suggest a follow-up to change that text.
- The read-only grep naming a forbidden git verb is allowed today for monitor and for developer/qc/reviewer/leader: no finding.

Commands:
- `PYTHONDONTWRITEBYTECODE=1 python3 assets/team/check-team.py` -> ok: 40 files, 21 rule packs
- `claude plugin validate assets/team/vr-team` -> Validation passed
- run-heavy: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p vr-ide --test team_content` -> exit 0; team_content 3 passed, 0 failed

## Rule compliance
| Rule | Status | Evidence |
| --- | --- | --- |
| BASE (applicable) | pass | content-only edits, checks above green |
| BASE-25 | pass | guard command run exactly as given |
| BASE-54 | n-a | no scratch files created |
| COST (applicable) | pass | heavy run via run-heavy.sh, background, nothing left running |
- Follow-up: TIME_REASON in leader-guard.py now recommends the printf form (message text only); check-team.py, plugin validate and team_content re-run green; Rust untouched so fmt/clippy not re-run.
