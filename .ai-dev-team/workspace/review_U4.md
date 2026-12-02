# Review U4: CHANGES_REQUESTED

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings
[major] skills/dev-team/SKILL.md:171-172 - two items numbered "6."
Scenario: the new "6. Monitor" sits above the existing "6. Stalled rows", and the watchdog line (123) points to "Native tools (vr-ide) item 6". The reference is ambiguous: a leader or a later edit can land on Stalled rows (re-spawn text) instead of the monitor text. The cross-reference is the only link that makes the checkpoint call monitor_status.
Fix: renumber Stalled rows to 7. Keep Monitor as 6, or reference the item by name ("Native tools (vr-ide), Monitor").

[minor] skills/dev-team/SKILL.md:171 - AC-M13 `landed:` notes not mentioned
Scenario: plan AC-M13 and the "delivering overrides" bullet say the next monitor_status carries `landed: <id> <rule> - apply it by hand in this run`. Item 6 names only overrides added after the session started. The leader is not told that a `landed:` line is an instruction to apply, nor how it ranks (same as overrides, below user-rules.md, the guard and the safety rules).
Fix: add "`monitor_status` also carries `landed:` notes (rules merged or approved during the run); the leader applies each by hand in this run, with the same ranking."

[minor] skills/dev-team/SKILL.md:80 and :123 - ungated prose-path edit
Scenario: "user's `!` commands" became "user's bang commands" in the prose path (two spots). The wording changes with no native gate. This is required by plan U4 and rule (d), so it is accepted. The notes and the CLAUDE.md row say so, so no action beyond keeping the record.

## Rule check U4
| Rule | Status | Evidence |
|---|---|---|
| Native gating | pass | the item 6 text ends "Without AI_DEV_TEAM_NATIVE=1 ... nothing here applies"; the watchdog addition is inside "In native mode"; the only ungated change is the bang rewording (see the minor finding) |
| (a) checkpoint calls monitor_status | pass | SKILL.md:123 and :171; check-plugin.py ok: 37 files |
| (b) untrusted data, ack done/declined, non-none effects never reach leader | pass | :171 matches AC-M6 (wrapper text, done/declined, 2-checkpoint flag by vr-ide, effect routing by vr-ide) |
| (c) override ranking | pass | below user-rules.md, the guard and the SKILL safety rules; system prompt first, VR_TEAM_OVERRIDES fallback at Phase 0; matches AC-M12 |
| (d) no backtick-bang left | pass | grep of every *.md outside CLAUDE.md finds none (the CLAUDE.md row says "backtick-wrapped bang") |
| (d) USER-13: nothing left to leader's choice | pass | routing, flag timing and override ranking are stated as vr-ide's or fixed; the leader judges only the item text (allowed) |
| CLAUDE.md 1.0.46 row fixed | pass | "no the monitor skill agent" is now "no monitor agent" |
| 1.0.47 rows consistent with plugin.json | pass | plugin.json 1.0.47; the U4 row is under 1.0.47; the merge=union sentence matches .gitattributes |
| check-plugin.py | pass | ran in the worktree: ok: 37 files, 20 rule packs |
| M5b tool names | pass | monitor_status, monitor_ack, wrapper text match the M5b row |

## Files read
.claude-plugin/plugin.json read; CLAUDE.md read; skills/dev-team/SKILL.md read (changed lines 80, 123, 171).

## Re-check round 1
- Major (duplicate "6."): fixed. Stalled rows is now 7, Monitor stays 6, and the watchdog line names the Monitor item.
- Minor (`landed:`): fixed. One sentence in item 6, inside the native-gated text, says a `landed:` line is applied by hand in this run and ranks like an override.
- Nothing new opened. check-plugin.py: ok: 37 files, 20 rule packs.

Verdict: APPROVED
