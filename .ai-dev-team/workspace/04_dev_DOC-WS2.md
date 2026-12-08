# DOC-WS2 README update + Vietnamese feature summary

Worktree .claude/worktrees/ws2-readme (team/ws2-readme, base f0e5e76). Docs only; no code, no cargo, no commit.

## Files changed
- README.md (Features list, welcome calendar, Explorer table + paragraph, Terminal bullets, new subsection "Links in terminal and AI tabs", Dev team, Safety model, Scope and roadmap)
- /home/vu-dev/DEV/vr-ide/.ai-dev-team/workspace/07_features_vi.md (new, outside the repo)
- docs/*.md: not changed. They were already updated by the WS2 tasks (keymap.md explorer rows 138-140 and Terminal/AI rows with ctrl+click, ai.new row 79; commands.md 265-266 monitor notice; team.md Start Team in place and PR per run) and match the code.

## Already in README from the WS2 tasks (kept, checked)
Add workspace / folder picker / nested refusal, AI folder step, tab menu with usage `as of`, Remove account, Disk Cleanup Clean all, monitor PR per run. No false statement found; Contents line unchanged (the new heading is a sub-subsection, no new top-level section).

## Claims and where verified
| Claim | Verified in |
|---|---|
| Explorer `ctrl+shift+s` / `ctrl+shift+r`, `space space`, `Explorer: Go to File in Folder` | crates/vr-config/defaults/keymap.toml:143-158; crates/vr-ide/src/i18n/en.toml:130; crates/vr-ide/src/app.rs:242,1730-1735 (explorer_space_pending); commands/explorer.rs:90-95; docs/keymap.md:138-140 |
| Global keys (Save As, Replace in Workspace Folder) win outside explorer | keymap.toml comment lines 151-153; docs/keymap.md:138-139 |
| Right-click Search/Replace in Folder | commands/explorer_menu.rs:26-27 |
| ctrl+click: URL, OSC 8 (http/https/file), path:line:col, xdg-open direct, other schemes/control/format chars refused | crates/vr-ide/src/links.rs:1-25, 533-580 |
| Target shown as ` → <target>` and opens only after shown | links.rs:19-24 (header); bottom/top row wording from docs/keymap.md:274 (not re-read in ui code) |
| ssh/mosh/docker/kubectl etc. open URLs only | links.rs:153-166 |
| Accounts folder never opened/underlined by links | links.rs:660-680, 722-735 |
| Click on one cell copies nothing | commands/terminal.rs:2305; ai/mod.rs:3096 |
| Paste works with vr-telex (preedit re-send after commit) | 04_dev_P1.md root cause 1; fix in crates/vr-window/src/input/ime.rs (not re-run live: P1 live check is held for the user) |
| Start Team in a plain claude tab: restart same tab with --resume, types /ai-dev-team:dev-team once idle, notice when it cannot be typed | i18n/en.toml:1042-1051; 04_dev_TM.md; docs/team.md:41-48 |
| `Team monitor: ON/OFF`; `Monitor ON` / `MON` in the status bar right end | i18n/en.toml:1194-1199; ui/status_bar.rs:148-163; 04_dev_TM.md |
| Bordered calendar: width >= 50, shows as much as the plain form, Sunday pink, today filled | ui/welcome_calendar.rs:766-771 (BOX_WIDTH 50), 1517-1535 (choice), 04_dev_CAL.md; "about 120x40 and taller" from the notes' threshold, not measured by me |
| Accounts folder out of open, Go to File, search, explorer, completion; private-folder picker text | 04_dev_FX-SEC16.md Design (vr-core/src/private.rs, vr-fs file_index.rs/tree.rs, vr-search project.rs, app.rs open_path); README picker line already stated it |
| Bind-mount limit | 04_dev_FX-SEC16 review minor, decisions.md D-WS2-17 |
| ctrl+f12 folder step with several folders | vr-ide/src/ai/picker.rs:92-99 (asks_folder when workspace folder count != 1) |
| `Remove account…`, usage `as of` | ai/tab_menu.rs:177; i18n/en.toml:26,614 |
| Clean all key `c`, texts | commands/cleanup.rs:1216; i18n/en.toml:1432-1445 |

## Could not verify
- Live behavior of any item (docs-only task, no run): P1 paste under vr-telex, ctrl+click in a real window, status bar rendering.
- Exact bordered-calendar window sizes beyond the notes (about 120x40).
- Account usage from a plain `claude` outside vr-ide: README keeps its existing (correct) statement that only sessions vr-ide starts report (user ruling "AU outside sessions: keep as is"); the Features bullet says "every vr-ide session and window" accordingly.
- There is no palette command named "Remove AI Account"; the README says `Remove account…` (tab menu) and `del` in the picker.

## Reuse
none (docs only).

## Rule compliance
Docs-only task: no rule pack applied beyond BASE-1 (diff limited to README.md and the feature summary) and BASE-32 (statements checked against code). Notes-table not run.
