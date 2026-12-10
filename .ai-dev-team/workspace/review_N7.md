# Review N7 (f053917): CHANGES_REQUESTED (minor only; see findings)
Verdict note: no blocker/major. Three minor wording defects; fix then APPROVED.

[minor] README.md:345 (Starting without a folder) — "two buttons, each with its key" lists one
Scenario: text says two buttons but names only `+ Add workspace` (`shift+f1`); the second welcome row is `SSH: Connect to Host…` (`ctrl+f1`), still in the screen (welcome snapshot, docs/remote.md:70).
Fix: "shows two buttons...: `+ Add workspace` (`shift+f1`) and `SSH: Connect to Host…` (`ctrl+f1`)."

[minor] README.md:871-878 (Upgrading) — incomplete vs legacy/mod.rs (team/noai-n2)
Scenario: text says the first start "asks once whether to remove that data" for the AI tools and the team feature. Code: the team data (`team`, `ai-run-log` folders) is removed at every start WITHOUT asking when nothing uses it; only the AI tools data is asked. Also Esc decides nothing (asks again next start), Remove is final, and an in-use path is skipped and said.
Fix: "Old team feature folders are removed without asking when nothing uses them. For the rest (AI panel data) vr-ide asks; Keep (default) holds until another build or install, Esc asks again at the next start."

[minor] docs/remote.md ("Not available yet") — "reattaching a terminal after a drop (they restart instead)"
Scenario: the plural "they" referred to "terminal or agent"; now a singular noun.
Fix: "(it restarts instead)" or "terminals".

## Verified OK
- No AI-tools mention left: git grep (ai, ai_, claude, codex, agent, account, usage, hook, f12, reverted, team) over README.md, docs/*.md, RELEASING.md, test.yml: only ssh-agent, unrelated "account"/"usage", shift+f12 (terminal.hide, in keymap.toml:74), and the Upgrading text. `helper-tools` in test.yml is a different thing (static helper).
- Anchors: #links-in-terminal-tabs (README:686 "#### Links in terminal tabs"), #upgrading (871), all contents anchors exist; no #ai-panel/#accounts/#dev-team/#agent-notifications left.
- keymap.md: terminal keys "eight" = ctrl+`, f1, ctrl+f7/f8/f9, f11, ctrl+n, ctrl+w: matches; shift+f1 = workspace.add_workspace and shift+f12 = terminal.hide match keymap.toml; no ai.* rows or [ai] context.
- commands.md / remote.md: AI wording removed consistently; /reload, /ws, /run text consistent.
- CLAUDE.md: only the two examples removed; attribution rules intact.
- Upgrading: state folder `~/.local/state/vr-ide`, Keep default, Keep until another build/install, nothing outside state folder, `.vr-ide-reverted-*` left alone: match legacy/mod.rs.
- Note: master HEAD code still shows the AI button/keys (welcome snapshot); docs describe the post-removal state (N3/N2 pending), acceptable.

## Files read
f053917 diff (CLAUDE.md, README.md grep and sections, docs/*.md, RELEASING.md, test.yml, Cargo.toml), team/noai-n2:crates/vr-ide/src/legacy/mod.rs, HEAD keymap.toml and welcome snapshot.

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| Docs behaviour matches code | minor x3 | README:345, README Upgrading, remote.md |
| No removed-AI mention left | pass | grep above |
| No dangling anchor | pass | headings checked |
| CLAUDE.md intact except two examples | pass | diff |
| USER-21 | pass | no other projects, hosts, accounts, company named |
