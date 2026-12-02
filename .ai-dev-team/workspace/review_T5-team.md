# Review T5 (team) - docs (d0f646f) against master and T4b (dfbf5b8)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- README.md (diff): read
- docs/team.md (new): read

## Findings

[major] docs/team.md "Accounts", 2nd paragraph - the "no prompt again" claim is stated without its condition
Sentence: "When vr-ide switches the session to another account automatically (usage limit), the session stays a team session: it resumes on the next account with the same team and does not send the first prompt again. The same holds after restoring sessions at start, and when you press Enter to restart an ended session. A fresh restart begins a new conversation and sends the first prompt again."
Code (T4b): the prompt is sent exactly when the start is `Start::Mode(New)` (spawn::kind_args). A start by id or `--continue` sends none (D106). New happens in more cases than "fresh restart":
- switch (switch.rs `run`): no conversation id known yet -> `Start::Mode(New)` -> prompt is sent again.
- restore and Enter-restart (spawn::again / restart_in): no usable saved id and claude has named accounts -> `new_without_id` -> New -> prompt sent. Only claude without named accounts and no id uses `--continue` (no prompt).
- Enter-restart after the conversation id was refused ("fresh" in restart_in) -> New -> prompt sent.
"A fresh restart" is not a term the user can find in the UI, and it is the only case the doc names.
Fix, replace the paragraph with: "When vr-ide switches the session to another account automatically (usage limit), the session stays a team session: it keeps the team on the next account. The same holds after restoring sessions at start and when you press Enter to restart an ended session. The first prompt is sent only when a new conversation starts. If vr-ide knows the conversation (its id), it resumes that conversation and sends nothing; the same for claude without named accounts, which continues the folder's last conversation. If the conversation is not known (no saved id, or claude did not find it), a new conversation starts, vr-ide says so in a notice, and the first prompt is sent again."

[minor] docs/team.md "Accounts", 1st paragraph - "with several accounts, **AI: Start Team** asks which one to use"
Code (team_start.rs `start`): the picker opens whenever claude has any named account, even one, so no start goes to claude's own config by omission (D63).
Fix: "when claude has named accounts, **AI: Start Team** asks which one to use (only accounts of `claude` are listed)."

[minor] docs/team.md "Start the team" - "The session opens in the workspace folder"
Code: with two or more folders, or none, the start first asks for the folder (picker::asks_folder).
Fix: "The session opens in the workspace folder (vr-ide asks first when the workspace has several folders)." Same short form acceptable in docs/commands.md wording is unchanged (already says workspace folder; out of T5 scope).

[minor] docs/team.md "How rule changes flow" - the monitor only proposes while monitoring is on
Sentence: "The team's monitor (`vr-team:monitor`) can propose a rule change."
Fix: "When you turn monitoring on (`/vr-team:monitor on`), the team's monitor can propose a rule change." (SKILL monitor: off by default.)

## Checked and correct
- Commands/keys: `ai.start_team`, `/team [@account]`, no key binding; matches docs/commands.md:155 and docs/keymap.md:85.
- Links resolve: docs/team.md, commands.md, keymap.md (docs/), README anchor `#dev-team`.
- Location `<state_dir>/team/<hash>/vr-team`, `VR_IDE_STATE_DIR`, content hash, read-only copy, check before start, moved aside (`.bad-`, removed after 7 days), `.tmp-*` leftovers, cleanup at start of unused copies only, `<state_dir>/team/.lock`, "try again in a moment" (en.toml err_busy), read-only/full disk notice: all match team.rs.
- Remote windows: `ai.start_team` and `team` are `LocalOnly("The AI team")` in place_table.rs.
- Rule flow: `team-rules/<date>-<slug>`, row in assets/team/CHANGES.md, never merged, proposals under `~/.local/state/ai-dev-team/proposals/` when the project is not the vr-ide repo: match monitor SKILL / monitor-checks.
- Old plugin: consistent with D101/D103 (removed for the maintainer's accounts after the phase). No install step anywhere. Plain English.

## Rule check T5
| Rule | Status | Evidence |
|---|---|---|
| BASE (docs only, no code in tree edits by review) | pass | diff is README.md and docs/team.md only; notes have Rule compliance |
| AC-T8 (start, location, update flow documented) | fail | all present, but the Accounts behaviour is wrong for the cases above (major finding) |
| Docs state only verified behaviour | fail | notes admit Accounts was "to be re-checked against T4b"; it was not |

Verdict: CHANGES_REQUESTED (1 major, 3 minor).

## Round 1 re-check (diff d0f646f..worktree, docs/team.md only)
Files read: docs/team.md diff - read.

- Major (Accounts): fixed. The new text matches T4b: id known -> resume, no prompt; claude without named accounts -> `--continue`, no prompt; no id or refused id -> new conversation, prompt sent. No new claim opened.
- Minor "several accounts", "workspace folder", "monitoring on": fixed and accurate (picker::asks_folder covers several folders or none; monitor is off by default).
- The omitted "vr-ide says so in a notice": the omission is acceptable (the doc makes no false claim), but the developer's reason is wrong. T4b does have such a notice: "<account>: conversation id not known; started a new conversation" on Enter-restart (ai/mod.rs:1390) and restore (restore.rs:206), and on a manual switch "<target>: new conversation; the old one stays on <from>" (switch.rs). An automatic switch has its own notices. Mentioning the notice is optional, not required.
- Style (minor, no verdict impact): two lines are not wrapped at the file's ~100 columns: docs/team.md line 19 (163 chars, the "session opens in the workspace folder (...)" line) and line 80 (147 chars, "When you turn monitoring on ..."). The rest of the file and the README prose wrap at 100. Rewrap both; the text itself is fine. Not a blocker; the repo has no markdown line-length check that I found.

Verdict: APPROVED (rewrap of the two long lines suggested, not required).
