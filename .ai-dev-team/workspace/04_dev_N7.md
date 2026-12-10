# N7 — Docs: remove the AI-tools features

## Files changed (docs and comments only, no Rust code)
- `README.md`: removed the "AI panel" section (with Accounts, Usage, Switching, auto-clear, workspace grant hook, codex, Agent notifications, AI changes) and the "Dev team" section; removed the AI bullets in Features, Safety and Scope; welcome/quick-start text now has only `+ Add workspace`; `/ai` and AI-session wording dropped from workspace switching, palette completion, reload, close-tab, quit guard, theme/colour and remote text; "Links in terminal and AI tabs" retitled "Links in terminal tabs" (anchor `#links-in-terminal-tabs`, all links updated); the Safety model bullet and Folder picker text on the AI accounts folder removed; contents entry "Dev team" replaced by "Upgrading".
- `README.md` new section `## Upgrading`: first start after upgrading asks once whether to remove old AI data from the state folder; Keep is the default and holds until another build or install; nothing outside the state folder is touched; `.vr-ide-reverted-*` files beside project files are not removed (delete by hand).
- `docs/keymap.md`: removed the `ai.*` rows, the `[ai]` context section, the AI rows of the focus tables, `ai` in the context list and the `[ai]` lookup sentence; terminal key list now "eight" keys without `f12` / `ctrl+f12`; `tab` focus cycle, `file.close`, `terminal.grow/shrink`, `ide.reload` reworded.
- `docs/commands.md`: removed `/ai` (table row, `/run` paragraph, `tab` completion), AI wording in `/ws open`, `/ws add`, `/reload`.
- `docs/remote.md`: removed the AI sessions bullet, AI mentions in places, drop/reconnect, disconnect, forget, session and helper text, and the AI items of "Not available yet".
- `docs/cleanup.md`: unchanged (its `team` key and `team.disk_floor_gb` lines still match `crates/vr-config/src/cleanup.rs` tests: retired key loads silently, floor carried).
- `CLAUDE.md`: only the examples in the decision-maker rule (dropped "switching accounts, clearing context"; kept choosing the next task, retrying, merging when checks pass, picking defaults). Attribution rules untouched.
- `packaging/get/RELEASING.md`, `crates/vr-ide/Cargo.toml` (comment only), `.github/workflows/test.yml` (two comments): "agent login" / "remote AI" wording replaced by link opener / remote tests.

## Checks
- `git grep -i -E "\bai\b|claude|codex|agent|accounts?"` over README.md, docs/, the packaging and workflow files shows only the new Upgrading text, ssh-agent mentions, and the word "account" in unrelated senses.
- No anchor left to `#ai-panel`, `#accounts`, `#dev-team`, `#agent-notifications`, `#links-in-terminal-and-ai-tabs`.
- Commands and keys left in the docs were checked against the tree: `terminal.*` keys in `crates/vr-config/defaults/keymap.toml`, `cleanup.disk_floor_gb` in vr-config, `/ws`, `/run`, `/ssh`, `/reload` unchanged.

## Rule compliance
| Rule | Result | Evidence |
|---|---|---|
| BASE-11 | pass | no checkout / restore / stash / switch; edits in place on master |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | the new text names only vr-ide's own state folder and `.vr-ide-reverted-*` files |
