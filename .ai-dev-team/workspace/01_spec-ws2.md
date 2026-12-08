# Spec WS2 — local workspaces without prompts, AI root picker, paste with vr-telex, clickable links

has_ui: true (tui + window; USER-3: no design round, build directly)
security_sensitive: false (L1 opens programs from terminal output: covered by AC-L4, opus review)
source: user 2026-12-03 10:02–10:12 (multi-tab request dropped by the user: "Bỏ chế độ nhiều tab")

## Scope
1. Adding a local workspace never asks anything and never closes or moves running AI sessions (bug).
2. `ctrl+f12` (`ai.new`) asks which local root to start in when the window holds several local roots.
3. Paste into terminal tabs and AI sessions works while the vr-telex input method is on (bug).
4. Links in AI sessions (and terminal tabs) open on ctrl+click.

Out of scope: top-level IDE tabs / `ctrl+shift+n` (dropped by the user), SSH place behaviour.

## Decisions
- D-WS2-1: every "add workspace" path (shift+f1 `workspace.add_workspace`, welcome "Add workspace", `/ws add`, recent-workspace add) adds the picked folder as one more local root of the window; nothing is replaced or closed.
- D-WS2-2: a pick nested inside an existing root (or containing one) is refused with a one-line status message naming that root — no question (the old replace prompt would move running sessions).
- D-WS2-3: AI root picker lists local roots only, primary first, the root of the active place/document preselected; one local root → no picker; an SSH place as target keeps today's flow.
- D-WS2-4: links open on ctrl+click (plain click keeps selection / forwarding to the program); http(s) URLs in text, OSC 8 hyperlinks (http, https, file), and file paths (`path`, `path:line`, `path:line:col`) that resolve to an existing file under the session's root, which open in the editor at that line. URLs open with the desktop opener (`xdg-open` exec'd directly, no shell).

## Acceptance criteria
- AC-W1: with an AI session running on root A, adding folder B (every path of D-WS2-1) shows no prompt; afterwards the window has roots A and B, the session is still running on A with its tab, scrollback and process unchanged; open editor tabs and terminals stay open.
- AC-W2: adding a nested folder shows the status message of D-WS2-2 and changes nothing.
- AC-W3: `ctrl+f12` with ≥2 local roots opens a picker of the roots; choosing B starts the new session with cwd B (and B's account/folder rules as today); Esc starts nothing.
- AC-W4: `ctrl+f12` with one local root starts the session as today, no picker.
- AC-P1: with vr-telex active (window mode and `--tui`), `ctrl+shift+v` (and the existing paste paths: middle click / menu if any) pastes the clipboard text into a terminal tab and into an AI session exactly once, unchanged (Vietnamese text included); reproduced failing before the fix on the real environment.
- AC-P2: typing through vr-telex in terminal and AI views still works (no regression of composed input).
- AC-L1: ctrl+click on an http(s) URL printed in an AI session opens it in the browser once, also when the program enabled mouse reporting (the ctrl+click on a link is not forwarded).
- AC-L2: same in a terminal tab; URLs wrapped across lines open whole; trailing punctuation `.,;:)]'"` not part of the URL.
- AC-L3: ctrl+click on `src/x.rs:42` (existing file under the root) opens it in the editor at line 42; a non-existing path does nothing.
- AC-L4: only http, https and file schemes open; the URL is passed as one argv element to the opener (no shell), control characters rejected; a remote (SSH) place's file paths are not opened locally.
- AC-L5: hovering a link with ctrl held underlines it (window and --tui) — nice to have; skip if it costs more than a small change, note it.

## Addendum (user 10:13) — team monitor state, Start Team in the current session
- D-WS2-5: `team.monitor_toggle` shows a one-line notice with the new state (`Team monitor: ON` / `OFF`, i18n), and while ON a compact indicator is shown where team state is already drawn (AI panel / team tab title or status bar — reuse the existing spot, no new row).
- D-WS2-6 (confirmed by the user 11:00: restart in place with --resume): **AI: Start Team** / `/team` with the focused AI session being a `claude` session in the same workspace folder and not already a team session → turns THAT session into the team leader (vr-ide marks it a team session and types `/ai-dev-team:dev-team` into it) instead of opening a new session; otherwise (no AI session, a non-claude tool, already a team, `/team @account` naming another account) today's flow opens a new team session.
- AC-T1: toggling the monitor on and off shows the ON and OFF notice each time; the indicator appears while ON and disappears when OFF; also after a restart with the monitor ON.
- AC-T2: with a plain claude session focused and no team, Start Team makes no new tab; the same session receives `/ai-dev-team:dev-team` once and is from then on treated as a team leader by vr-ide (team board, hand-off, account switch keep it a team session). If the plugin's guard/hooks can only be enabled at spawn, the developer reports how vr-ide gets the same result (e.g. restart the same conversation as a team session with resume) — no silent half-mode.

## Addendum 2 (user 10:28) — Disk Cleanup: clean all + how much it frees
User: "Dọn dẹp đĩa không có dọn tất cả và cũng không nói sẽ giải phóng được bao nhiêu".
- D-WS2-7 (leader reading): the welcome-screen Disk Cleanup view gets a "Clean all" action that cleans every listed item in one go (items that may hold data still go through the existing confirm, D128 — one confirm listing them, not one per item), and every item plus the total shows the size it will free before anything runs; after a run it shows what was really freed. **Amended 10:55: Clean all always shows one confirm with the total (D129).**
- AC-D1: each item row shows its reclaimable size (measured off the UI thread, "…" while measuring, never blocking input); a total line sums them.
- AC-D2: Clean all runs every item (regenerable ones without a question; data-holding ones after one confirm that lists them with sizes); the existing per-item clean stays.
- AC-D3: after cleaning, the view reports freed bytes per item and in total (measured, not the estimate), and failures by item with their reason.
- AC-D4: no rule of USER-4 exception 3 / USER-14 / D128 / D129 is loosened (tools' own prune/clean commands, never user data, never docker volumes, never sudo, low priority).
- AC-P3 (added 10:40 from P1's diagnosis): a click (press and release on one cell) in a terminal tab or AI session leaves the clipboard unchanged and leaves no selection; a drag still copies. (Live evidence: CLIPBOARD owned by vr-ide holding 1 byte `?` after a focus click.)

## Addendum 3 (user 11:06–11:07) — monitor proposals go to one PR as they come
User: "When monitor mode is on, open a PR to ai-dev-team (if GitHub access)… no need to wait for the run to end: commit each proposal as it comes (open a PR for the first commit, push the next commits straight onto that PR)".
- D-WS2-8: with the monitor on, every accepted **text** proposal destined for the plugin repository is committed, as soon as it is accepted by vr-ide's validation, on one branch per team run in the work clone (`team-rules/<run id>`), from the fresh `team.plugin_branch` tip; the first commit pushes the branch and opens a PR into `team.plugin_branch`; each later proposal is one more commit pushed to the same branch (never forced). Nothing is pushed straight to `team.plugin_branch` any more; review and merge happen on GitHub. Approval key `a` is no longer needed for this destination; `r` on a committed proposal adds a revert commit to the PR branch; `d` (user-level override) keeps working and also reverts it from the PR branch if already committed. Code proposals keep today's task flow. Validation, `check-plugin.py` gate, secret/name filters and the `safety` flag stay; a safety-flagged edit is named in its commit message and in the PR body.
- D-WS2-9: access is decided by code: `gh` signed in with push permission to the repo of `team.plugin_repo` (or git credential push for the branch + `gh` for the PR). Without access: commits stay on the local branch, one notice says so with the exact `git push` / `gh pr create` commands; nothing retries in a loop. A non-GitHub or local-path `plugin_repo`: branch only, no PR. If the PR is merged or closed during the run, the next proposal starts a new branch and PR.
- AC-M1: monitor on, first accepted proposal → branch pushed + PR opened; the Monitor view shows the PR URL and each proposal's state `in PR` with its commit.
- AC-M2: second and later proposals of the same run → one commit each on the same branch, pushed; no new PR.
- AC-M3: no push access → no push attempts beyond one, local commits kept, notice with the commands; monitor off → nothing committed.
- AC-M4: `r` on a committed proposal → revert commit pushed to the PR branch; PR merged/closed mid-run → next proposal opens a new branch + PR.
- AC-M5: never a force push, never a push to `team.plugin_branch`, no credentials in logs or the PR body; PR title/body written by vr-ide from a fixed template plus the validated diff summary (model text quoted as data).

## Addendum 4 (user 11:53, while away) — AI account usage in real time
User: "AI accounts do not check the 5-hour / weekly percentage and reset time in real time; today only sessions used inside the IDE show it, sessions outside the IDE do not sync in real time."
- Today (ai/usage.rs): usage comes only from the statusLine helper vr-ide injects (`--settings`) into the claude sessions it starts; a claude run outside vr-ide on the same account never reports, and the welcome accounts block / account picker show stale numbers.
- D-WS2-10 (leader reading, away): every account vr-ide manages shows its 5-hour and weekly used % and reset times kept current (refresh ≤ 60 s while shown) whatever started the session that used it — inside this vr-ide, another vr-ide window, or a plain `claude` in another terminal on the same account. Source chosen by code from official/documented means only (BASE-34: no unofficial endpoints, no faked clients): e.g. the statusLine report written into the account's vr-ide-owned config dir so every claude using that account reports to one shared per-account file, read by all vr-ide windows; reports carry their time so stale data is shown as stale. USER-4 holds: never edit the user's own ~/.claude settings or another app's config. If no official means covers a session outside vr-ide's account dirs, show "last seen <time>" honestly and record the gap.
- AC-U1: usage reported by a claude session started outside this vr-ide (another vr-ide window or a terminal using the same managed account) appears in this vr-ide within 60 s. **Widened 11:56 (user): any claude session logged into the account, whoever manages it.**
- AC-U2: each shown number carries its age; older than the reset time → shown as reset/unknown, never as current.
- AC-U3: no unofficial endpoint, no polling that spends usage (no headless prompts), no write outside vr-ide's own state/account dirs.
- D-WS2-11 (user 11:54, away; leader reading): "Remove AI account" lists only accounts no running AI session uses (this window, and other vr-ide windows where shared state shows it); a direct remove of an in-use account is refused with a notice naming the session; existing confirms kept.
- AC-U4: the remove list excludes in-use accounts; all in use → one notice. AC-U5: direct remove of an in-use account refused, nothing deleted.

## Addendum 5 (user 13:46, while away) — explorer keys
User: "Explorer has no ctrl+shift+s (search in folder), ctrl+shift+r (replace in folder) and space+space (search by file name)."
- D-WS2-12 (keys as the user named them, USER-5): in the `[explorer]` context, `ctrl+shift+s` = search in the selected folder (a file selected → its folder), `ctrl+shift+r` = replace in the selected folder, `space` then `space` = Go to File (search by file name) limited to the selected folder. Global `ctrl+shift+s` (Save As in the editor) stays; the explorer context wins only while the explorer has focus. Reuse the existing search / replace / Go to File commands with a folder scope, no new UI.
- AC-E1: explorer focused on folder X → ctrl+shift+s opens search scoped to X; ctrl+shift+r opens replace scoped to X; space space opens Go to File listing only files under X. Keymap, docs/keymap.md and the palette show them; `--tui` without kitty reaches them through f1 (USER-5).

## Addendum 6 (user 13:53, while away) — calendar day cells with thin borders
User: "Welcome calendar: add a thin border to the day cells so they are easier to tell apart, like the picture" (reference: qa-artifacts/CAL/reference.png — each day a rounded thin-bordered box with the solar day on top and the lunar day below; today filled in the accent pink; Sunday boxes with a pink border; lunar marks ● new moon / ○ full moon kept).
- D-WS2-13: the welcome calendar's month grid draws each day as a thin-bordered cell (terminal box-drawing, rounded corners where the font supports it, the theme's dim border colour; Sundays in the Sunday colour; today filled/highlighted as now). USER-3: no design round — build it, then design QA on the real render. Keep the density rule (design_taste: minimal, no decoration that costs space): if bordered cells do not fit the welcome layout at 80x24, fall back to the current grid at that size and use borders only where they fit (120x40 and up).
- AC-C1: at sizes where it fits, every day cell has a thin border, solar day above lunar day, Sunday and today styles as in the reference; snapshots at 120x40 and 80x24 (fallback documented).
