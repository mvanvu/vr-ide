# Review DOC-WS2 (README.md in worktree ws2-readme, plus 07_features_vi.md)

Tools available: Read, Bash (read-only use), Write, Skill, SendMessage, SubagentHandback.

## Files read
- README.md (whole diff, plus the sections around each hunk): read
- 07_features_vi.md: read
- 04_dev_DOC-WS2.md, decisions.md (D-WS2-*): read
- Code checked: crates/vr-config/defaults/keymap.toml, crates/vr-ide/src/i18n/en.toml, app.rs (explorer space space), commands/explorer.rs, links.rs, vr-term/src/hyperlink.rs, ai/team_start.rs (in_place), ui/welcome_calendar.rs (BOX_WIDTH, pick_page), folder_picker.rs, ui/status_bar.rs strings

## Findings

1. README.md:658, wrong text: "a trailing `.,;:)]'"` is left out".
   Correct: the trailing characters dropped are `.,;:!?'"`; a `)` or `]` is dropped only when it has no opening one inside the URL (a URL such as `.../Foo_(bar)` keeps its `)`). Evidence: crates/vr-term/src/hyperlink.rs:214-232 (`trim_end`). Fix: "a trailing `.,;:!?'"`, and a `)` or `]` without its opener, is left out".
   Severity: minor (states behavior wrongly in both directions).

2. README.md:1244, wrong text: the notice is "`Team monitor: ON` or `Team monitor: OFF`".
   Correct: on, the notice is `Team monitor: ON (it scans while the team works)`; off is `Team monitor: OFF`. Evidence: i18n/en.toml:1194-1195. Fix: write the ON text in full, or say "starts with". The status-bar labels `Monitor ON` / `MON` are correct (en.toml:1198-1199).
   Severity: minor.

3. 07_features_vi.md:97-98, text not in README: "không push thẳng nhánh chính, không force push" and "lệnh `git push` / `gh pr create` để tự chạy". The header says the source is README.md, but README.md:1252-1253 says only "pushed to one pull request per team run ... (never to its branch)". The claims are true, but they come from docs/team.md:471 (pushes never forced) and docs/team.md:489-494 (the `gh pr create` command in the notice). Fix: add one clause to the README (pushes are never forced; without GitHub access the commit stays local and a notice gives the `git push` / `gh pr create` commands), or point those two lines at docs/team.md.
   Severity: minor.

## Checked and correct
- Explorer keys: `ctrl+shift+s` / `ctrl+shift+r` in [explorer] (keymap.toml:154-155), winning over global Save As / Replace only while the explorer has the keys (keymap.toml:151-153). `space space` is built in (app.rs:1725-1735), a lone space does nothing. `Explorer: Go to File in Folder` matches en.toml:130. The palette note for `--tui` matches keymap.toml:36-37.
- Links section: xdg-open direct, OSC 8 `http`/`https`/`file`, other schemes and control or invisible characters refused, ` → <target>` shown first and opened on the second ctrl+click, bottom row (top when the link is on the bottom row), `ssh`/`mosh`/`docker`/`kubectl` open URLs only, accounts folder never looked at (links.rs:1-25, 150-166, 214). Anchor `#links-in-terminal-and-ai-tabs` is valid; the other new anchors resolve too (`#starting-without-a-folder`, `#safety-model`, `#dev-team`).
- Contents line (README.md:8): still matches the `##` headings; the new heading is `####`, so no change is needed.
- Start Team in place: conditions match ai/team_start.rs:267-300 (focused plain local claude session, not a team tab, no team tab running in the folder, `/team @account` naming no other account). The README leaves out the condition that the session's folder is one of the workspace's local folders; this is a harmless omission. The wording matches docs/team.md:30-48 and en.toml:1042-1051.
- Accounts folder guard: the list in Safety model matches the notes for FX-SEC16 (open_path covers Go to File, search, the explorer, typed open and session restore; completion in slash.rs:761). The picker text `private folder: not listed` matches en.toml:634. The bind-mount limit matches D-WS2-17.
- Disk Cleanup (`Clean all`, `c`, "measuring…", "Only the regenerable ones"), `Remove account…`, `as of`, and the `ctrl+f12` folder step all match the code and en.toml. Add workspace "never asks" matches the README body (306-312).
- No README text left false by WS2: the old nested-folder "asks to replace" text was already replaced; the Usage section already holds D-WS2-14 (only vr-ide sessions report); no stale click or selection statement.
- 07_features_vi.md: apart from finding 3, every line matches the README. "(mới)" appears only on WS2 items. Lines for the folder picker, `+ Add folder…` and the AI folder step carry no "(mới)", which is right because they come from commit 9c6974f of 2026-11-28, before WS2.

## For the leader to re-check after GF15 (calendar thresholds)
- README.md:262-266 (welcome): "at least 50 cells wide" (BOX_WIDTH = 7*7+1 = 50, welcome_calendar.rs:766-771); "shows as much of the card as the plain one" (pick_page, welcome_calendar.rs:1517-1535, with `rows >= 3*weeks+7`, 22 rows for 5 weeks and 25 for 6); "about 120x40 and taller" comes from 04_dev_CAL.md and was not measured. If GF15 changes BOX_WIDTH, the row threshold or the choice rule, update these numbers and also the Vietnamese line "ô ngày viền mảnh" if the sizes are stated there.
- Calendar details: "solar day above the lunar day", "Sundays with a pink border" (the Sunday column's lines are pink) and "today filled" match the current code (welcome_calendar.rs:794).
- README.md:49 (Features, "bordered month grid") states no threshold.

CHANGES_REQUESTED

FINDINGS 3
