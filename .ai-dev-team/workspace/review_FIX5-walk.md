# Sign-off walk T INT6 — real window, merged build

Build: `qa-artifacts/INT6/vr-ide`, commit `efaa1fdf` (team/int6). Private headless gnome-shell 1600x1000, language vi, real Claude Code 2.1.356. Screenshots under `qa-artifacts/INT6-walk/` (`copy/`, `out/`), all opened (copy cases as `copy/sheet.png`).

| flow | result | evidence (screenshot opened) |
|---|---|---|
| 1 AC-9/AC-12 `idle` | pass: X11, compositor, Wayland client and vr-ide paste all hold the selection; message at release, gone later; grid 119x12 | copy/idle-released.png, idle-later.png |
| 1 `claude` (real Claude Code) | pass: same four readers | copy/claude-released.png |
| 1 `redraw` | pass | copy/redraw-released.png |
| 1 `fullscreen` | pass | copy/fullscreen-released.png |
| 1 `shift` (program owns the mouse) | pass | copy/shift-released.png |
| 1 `chord` | pass | copy/chord-released.png |
| 1 message time | pass: shown from the release, still at 1.87 s, gone at 2.08 s; size stays 89x34 | out/walk-toast.png (walk-t00, walk-t15) |
| 2a no tab, explorer + terminal right | pass: no empty panel, terminal fills | out/walk-f2a-right.png |
| 2b same, terminal bottom | pass: terminal fills | out/walk-f2b-bottom.png |
| 2c explorer alone | pass: explorer fills the window | out/walk-f2c-explorer.png |
| 2d open a file, close it | pass: editor part returns with its tab bar on the terminal tab bar's row and the same bottom (AC-7); after close the terminal fills, content intact, typing reaches it | out/walk-f2d-open.png, walk-f2d-typed.png |
| 2e narrow to about 26 columns, widen | pass: explorer goes and returns; typing reaches the terminal both times | out/walk-f2e-narrow1.png, walk-f2e-wide.png |
| 3 AC-10 recent list | pass: `api +4 · 5 thư mục`, `blog`, `gone-one (không còn)`, `notes`, `gone-two +1 (không còn)`; the 4 smaller versions are not listed; one line each, no comma list | out/walk-f1-start.png |
| 3 AC-10 add (`+` button) and remove (context menu) | pass: the open workspace's entry goes 5 to 6 folders and back to 5; 9 entries in recent.toml both times | out/walk-f3-added.png, walk-f3-removed.png |
| 4 AC-11 | pass: first row `Thứ Tư, 23/12/2026  11:17  15/11 ÂL` (lunar dimmed), same text in the title; both changed to 11:18 while idle; with a tab open only the title has it | out/walk-f1-start.png, walk-f4-idle-next-minute.png, walk-f2d-open.png |
| 5 AC-13 | pass: `api +4 · main` (`api +5 · main` after the add) | out/walk-f1-start.png, walk-f3-added.png |

Facts:
- When the editor part is hidden (2a to 2c) the date row is not drawn: the date shows in the window title only.
- While a terminal has the keys, the status line names the terminal (`TERM api ... 89x34`), not `api +4 · main`; the workspace label shows with the explorer or editor focused.

## Findings
| severity | scenario | expected |
|---|---|---|
| Low | Language vi, right-click a folder row in the Explorer: the whole menu is English (`New…`, `Rename…`, `Add Folder to Workspace…`, `Remove Folder from Workspace`, ...) — out/walk-f3-remove-menu.png. Outside AC-6..AC-13. | Menu items in Vietnamese. |
| Low | Window about 26 columns wide, welcome shown: text is cut mid-word (`Tìm trong t`, CPU `14` without `%`, `30.6 Gi`, `2h 24`) — out/walk-f2e-narrow1.png. | A row that does not fit is shortened with `…` or dropped whole, as the date row does. |

Not driven: the Explorer menu's `Add Folder to Workspace…` path (the `+` button path was driven).

## Rule check T INT6
| Rule | Result | Evidence |
|---|---|---|
| AC-6 | pass | 2a, 2b, 2c, 2d screenshots: no editor cells without a tab, welcome hidden while the explorer shows |
| AC-7 | pass | walk-f2d-open.png: terminal tab bar and editor tabs on one row, same bottom |
| AC-9 | pass | run.py six cases, ok-x11/compositor/wayland-client/vride-paste all True, `claude` on the real program |
| AC-10 | pass | walk-f1-start.png, walk-f3-added.png, walk-f3-removed.png, recent.toml count 9 |
| AC-11 | pass | walk-f1-start.png, walk-f4-idle-next-minute.png, walk-f2d-open.png |
| AC-12 | pass | walk-toast.png, samples every 0.2 s: gone at 2.08 s; 89x34 unchanged |
| AC-13 | pass | `api +4 · main` in walk-f1-start.png |
| BASE-23 | pass | paths driven: six copy cases; folder add by `+` and remove by menu; terminal bottom and right; date in title and first row; menu add path not driven |
| BASE-46 | pass | all evidence from the binary built from efaa1fdf |
| USER-21 | pass | fixtures use neutral names (api, web, docs, blog, notes); no user project, host or account in this report |

QC_PASS INT6 walk
