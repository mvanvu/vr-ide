# Spec — run 7: empty start, Add workspace, AI folder choice, AI exit screen

has_ui: true (terminal UI and native window; USER-3: no mockup round, design QA on the real build)
security_sensitive: false

## Goal
Opening vr-ide from the desktop icon without a saved session shows an empty welcome screen with an
"Add workspace" button instead of opening the home folder. The AI panel lets the user choose the
folder a new session runs in. Ending an agent with ctrl+c no longer leaves a blank AI tab.

## Decisions (user, 11:33)
- D1: `--session` with a saved session restores it as today; with no saved session (or an unreadable
  one) it starts with **no workspace folder** and the welcome screen. Plain `vr-ide`, `vr-ide <dir>`
  are unchanged (cwd / the given paths).
- D2: The "Add workspace" button opens the command line prefilled with `/ws open ` (path completion
  as today). Works in the window and `--tui`.
- D3 (leader reading, decisions.md): the AI picker gets a folder step after the tool step, listing the
  workspace folders plus `+ Add folder…` (prefills `/ws add `; the session starts there once added).
  With exactly one folder the step is skipped. With none, the picker shows only `+ Add folder…`.

## Acceptance criteria
- AC-1: `vr-ide --session` (window and `--tui`) with no `session.toml` opens with zero workspace
  folders: welcome screen shown, window title without a folder name, explorer empty with a hint;
  no crash and no panic anywhere a root is expected (`Workspace::primary` callers).
- AC-2: The welcome screen shows an "Add workspace" button (mouse click and a key from the welcome
  screen's key list); activating it opens the command line with `/ws open ` and the cursor at the end.
- AC-3: In the empty state, `/ws open <dir>`, `/ws open <x>.vr-workspace`, `/ws add <dir>` and a recent
  workspace row each give a working workspace without the "Switching workspace closes…" question when
  nothing runs. Features that need a folder (search, git, AI session, new terminal folder, `/run`)
  either work from the home folder (terminal: home) or say in one notice that a folder must be added
  first; none panics.
- AC-4: A `--session` window that starts empty saves a session with zero folders; the next start
  restores the empty state (welcome). A session with folders restores as today (regression).
- AC-5: Starting an AI session (`ctrl+f12`, `+`, `/ai`, `/ai <tool>`) with two or more workspace folders
  asks for the folder after the tool; the session's cwd is that folder; the tab shows which folder when
  several are open. One folder: no extra step (regression). Zero: only `+ Add folder…`.
- AC-6: Bug — an agent (claude) ended with ctrl+c (twice, as claude requires) in the AI panel keeps
  its last screen and shows the exit line ("Enter to restart…") as the README states; the tab is never
  blank. Holds in the window and in `--tui`. Reproduced before the fix.
- AC-7: README / docs describe the empty start, the Add workspace button and the folder step.

## Scope change (user, after start)
- AC-8: A folder picker popup drawn in the IDE (window and --tui): starts in the home folder (or the
  active workspace folder's parent when there is one), lists sub-folders (hidden ones behind a toggle),
  up/down + enter to go in, backspace / `..` to go up, typing filters the list, a path can be typed
  or pasted, "Open this folder" (and a key) picks the current folder, esc cancels; mouse click and
  wheel work; unreadable folders show a notice row, never panic. Welcome "Add workspace" opens it and
  opens the picked folder as the workspace (same rules as `/ws open`); the AI picker's
  "+ Add folder…" opens it and adds the folder (`/ws add` rules) then starts the session there.
  AC-2's action becomes this popup (D5).
- AC-9: The welcome screen shows an AI button (click + listed key) that opens the AI picker (D6); with
  no `ai_tools` on PATH it shows the same notice as `ctrl+f12`.
- AC-10: The AI panel has its own colours (D7): its screen background, default text, tab bar and border
  differ from the terminal panel's in every built-in theme (light and dark), contrast ≥ 4.5:1 for
  default text; switching theme updates both; a user theme without the new keys still loads.
- AC-11: The welcome screen shows an SSH button (click + listed key) opening the existing SSH: Connect to Host list (D8); a connection made from there opens in the terminal panel as today, also with zero workspace folders.
- AC-12: Right-click on an AI tab shows the account menu (D14); choosing an account restarts that tab on it with its continue arguments, the tab label shows the new account (`2 claude@work`), the session's other tabs are untouched; window and --tui (mouse).
- AC-13: The right-click menu shows the tab's full usage (both windows, percent, reset times — same data as /ai usage) and each account row its last known usage (D15); codex and others show 'does not report usage'.
- AC-12 (revised by D63–D65, A1): picking an account switches that tab at once with no question; the conversation is resumed by id when the tool can resume it on that account, otherwise a new conversation starts with a one-line notice (never the continue arguments); only named accounts are listed (no `default`), followed by a Remove account row.
- AC-13 (revised by D63, A1): unchanged except the account rows are named accounts only.
- AC-12 (revised by D71–D72, A1 round 1): once a tool has accounts, a restart or restore with no known conversation id starts a new conversation on the tab's account (never --continue); saved tabs on the tool's own config are not reopened and one notice names the accounts; removing an account is refused while its login terminal tab runs.
- AC-20 (A2, USER-7, D79): when a Claude or Codex session hits a usage limit (5-hour, weekly, model limit — the exact text and screens the tool shows, incl. when only its background agents report it), vr-ide switches that session to the next named account with room without any user action, and the conversation continues there (resumed by id; if it cannot be resumed, a new conversation starts with a one-line notice); proven on a real build with a fake tool that prints the real limit output.
- AC-21 (V1, user bug via the vr-telex session, D83): Vietnamese letters with two stacked marks (ấ ầ ẩ ẫ ậ ắ ằ ẳ ẵ ặ ế ề ể ễ ệ ố ồ ổ ỗ ộ and capitals Ấ Ẳ Ế …) draw whole in the GUI terminal and editor at every supported font size and line height — the top tone mark is never clipped; proven by a rasterize test (ấ differs from â above the circumflex, capitals included) and a screenshot of the real GUI build.
- AC-10 (reshaped by D21): terminal panel and AI panel use the active IDE theme's colours (background, text, ANSI palette, cursor, selection) in every built-in theme, updated live on theme switch; the AI panel differs from the terminal only by its accent (tab bar, border); default text contrast ≥ 4.5:1; a user theme without new keys still loads.
- AC-14 (D22): ctrl+shift+s opens content search scoped to the active workspace folder (all folders when none is active); ctrl+shift+r opens replace with the same scope; space space in read mode opens go-to-file; ctrl+w closes the active terminal when the terminal panel has focus, else the active file tab; ctrl+n opens a new terminal when the terminal panel has focus, else a new file in the current folder; with zero folders search/replace/new file give the add-a-folder notice. Window and kitty-protocol terminals.
- AC-15 (D29, D30): read mode `space space` opens go-to-file and nothing else; `ctrl+i` enters edit mode, `space i` no longer does; hints and the read-mode notice name the new keys.
- AC-16 (D31): adding a folder nested in (or containing) existing workspace folders asks Replace / Cancel instead of refusing; Replace swaps the roots with the switch rules (running terminals/agents named and asked, unsaved files asked), Cancel changes nothing; works from /ws add, the folder picker and the AI picker's + Add folder….
- AC-14b (D44): ctrl+f/ctrl+r find/replace in the open file; ctrl+shift+f workspace search; ctrl+shift+r workspace replace; ctrl+s save; ctrl+shift+s Save As.
- AC-17 (D52): the welcome screen's resource monitor shows disk usage of the filesystem holding the active workspace folder (home with no folder): used / total and free, with the monitor's warning/error levels when space is low; refreshed with the monitor; Linux via statvfs, other OS a 'disk: n/a' row; fits 80x24/40x12.
- AC-18 (D53, D54): the welcome screen shows a calendar block: solar date + weekday, lunar date (day/month/year, leap month marked) with can chi of day/month/year, tiết khí, ngày hoàng/hắc đạo, giờ hoàng đạo, tuổi xung, việc nên/kiêng, ruling star and travel direction from traditional tables, and one thành ngữ/ca dao chosen by date; all offline; lunar conversion matches published Vietnamese lunar calendars (UTC+7) for 1900–2100 test dates incl. leap months and Tết; fits 80x24 (compact form) and 40x12 (date lines only).
- AC-19 (D55): `language = "vi"` (or `/lang vi`, `/lang en`) switches every user-visible UI string live; missing translations fall back to English; key names, file paths and program output are not translated; tests fail when a UI string has no catalog entry.
