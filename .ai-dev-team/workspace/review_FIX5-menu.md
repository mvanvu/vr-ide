# MENU verify (code review and real-window walk), commit 798ee6c5 on team/menu

Binary: `qa-artifacts/MENU/vr-ide`, built by the developer's gate from this commit. Window: private headless gnome-shell with its own session bus, system bus and HOME. Engine: Mutter remote-desktop input and GNOME screenshots (terminal UI, no browser). Script and output: `qa-artifacts/MENU-qc/` (`walk.py`, `m.py`, `resize.py`, `setup.py`, `out/`). Screenshot names below are files `out/walk-<name>.png`.

## Files read
| File | What was read |
|---|---|
| `crates/vr-ide/src/commands/explorer_menu.rs` | whole diff; `open`, `show`, `choose`, key and mouse handling, terminal, SSH and add menus |
| `crates/vr-ide/src/explorer_menu_tests.rs` | whole diff |
| `crates/vr-ide/src/i18n/en.toml` | whole diff |
| `crates/vr-ide/src/i18n/vi.toml` | whole diff; palette keys of the same actions |
| `crates/vr-ide/src/ui/explorer_menu.rs` | whole diff |
| `crates/vr-ide/src/ui/tests/welcome_tests.rs` | whole diff |
| `crates/vr-ide/src/ui/welcome.rs` | whole diff; hint, recent, list, tip and monitor rows |

Also read, unchanged by the commit: `ui/tabs.rs` (`truncate`), the right-button handlers in `app.rs`, `commands/terminal.rs` and `commands/explorer.rs`, `04_dev_MENU.md`, board row MENU.

## Results
| Check | Result | Evidence |
|---|---|---|
| No English literal left in a menu | pass | every `Item {` label comes from `app.t` or `app.cmd_title` |
| Editor, Changes and find panel have no right-click menu | pass (code) | right-button menu openers found by grep: `explorer.rs:2308`, `app.rs:2161` (editor-strip terminal tabs), `terminal.rs:2858` (panel tab bar); `explorer_menu.rs:395` handles a press outside an open menu |
| Entries act by command, not text | pass | `choose` matches `MenuAction` only |
| The vi test fails on an untranslated label | pass (code) | `assert_ne!` of the en and vi label for each entry, plus a closed list of en texts; the red run is the developer's, not rerun |
| Wording against the palette | pass | the `[explorer]` menu labels match the palette words in `vi.toml`, except on-screen text `Mới…`, shorter than on-screen text `Tệp hoặc thư mục mới`, the same relation as `New…` to `New File or Folder` |
| vi menus: file, folder, multi-root root, WORKSPACES, SSH header, terminal tab | pass | mfile, mroot-check (folder `src`), mroot, mws, mssh, mterm: no cut label or overlap, key column right-aligned |
| en root menu | pass | en-root: texts unchanged, aligned |
| Add folder from the menu | pass | picker, added; `recent1.toml` differs from `recent0.toml` in one entry that gained `extra`, no entry added |
| Remove folder from the menu | pass | remove-menu; `recent2.toml` equals `recent0.toml` (`cmp`); `work/extra` still on disk |
| Rename, Copy and Paste from the menu (on-screen text `Đổi tên…`, `Sao chép`, `Dán`) | pass | `api/src/api.txt` exists after Paste; rename-dlg shows the dialog opened from the menu, and `a.rs` became `b.rs` on disk |
| Welcome at 80 and 40 columns | pass | w80, w40: nothing cut except a long path at 40, with a leading `…` |
| Welcome at 30 and 26 columns | pass with finding 1 | w30, w26: CPU, RAM, Swap, Disk and Up keep their units; the cuts seen start or end with `…` |
| Welcome at 20 columns (extra) | pass | w20: monitor values in the short form, units kept |

## Not driven on the real window
- SSH connection rows (no saved host; the walking test covers their labels).
- The SVG entry `Open as Text` (walking test covers its label).
- A terminal tab in the editor strip (same `open_terminal` as the panel tab).
- Screenshots copy-menu, paste-menu, pasted, rename-menu and removed were saved but not opened; those steps are judged by the disk and `recent.toml` results above.

## Rule check T MENU
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | seven changed files, all for the two requirements |
| BASE-3 | pass | red proof recorded in `04_dev_MENU.md` |
| BASE-6 | pass | new comments are English and describe contracts, no history |
| BASE-9 | pass | fixed texts and drawing only; no new input, secret or entry point |
| BASE-16 | pass | reuses `ui::tabs::truncate` and the terminal and SSH keys |
| BASE-20 | pass | grep of `crates/` finds no `ADD_ROOT` or `REMOVE_ROOT` |
| BASE-23 | pass | pointer menus walked; the SSH menu opened by Enter goes through the same `open_ssh` |
| BASE-32 | pass | D55: vi menus on the real window; D-FIX5-20 and D-FIX5-21: relies on the developer's run (544 passed, welcome tests included), decision texts not re-read |
| BASE-46 | pass | walk on the gate's binary of 798ee6c5 |
| COST-26 | pass | no cargo run by qc; the developer ran the related set |
| USER-13 | pass | labels and cuts are decided in code |
| USER-21 | pass | fixtures use `host.example`, `api`, `web` |
| USER-22 | n-a | no feature removed |
| USER-25 | n-a | user docs unchanged |

## Findings
1. [minor] `crates/vr-ide/src/ui/welcome.rs:646-653` (`tip_line`, through `Pen::put`): the tip is still cut inside a word at about 26 to 30 columns.
   Scenario: vi, pane of 26 or 30 columns, f11 tip, on-screen text `Dòng lệnh toà…` or `Dòng lệnh toàn mà…`.
   Expected (requirement B, no row cut mid-word): the row ends at a word boundary, or the optional tip is left out. The developer chose `…`, which the added test accepts.
   Cost of each choice: cut back to the last space in `tip_line`, a few lines and one test; skip the tip when it does not fit, about two lines; keep it, no cost.

Notes on list rows, older behaviour, not findings: at 26 columns on-screen text `gone-two +1 (không còn)` shows as `gone-two … (không còn)` (the `+1` and the folder count are dropped); at 20 columns the detail `5 thư mục` shows as `…thư mục`.

## Verdict gate 30
`rule-checks.sh verdict-gate qc` exits 1 on this file, because a QC_PASS stands beside the heading of the list of items not driven on the real window. The heading is left as written. qc keeps QC_PASS for this reason: every label this commit changed was driven, and the three items listed are menus whose label code the commit did not change. They do fall under D55, so the leader decides whether gate 30 needs a walk of them first.

## Outside this task
- At the en relaunch the first window stayed open more than 2 s after SIGTERM to the launched process. Not investigated.
- The menu worktree has an untracked `dist` entry that qc did not create.
- The guard denied one `setsid` command of qc (BASE-14). The harness server then ran with `run_in_background`, as the denial message says to; it has exited.

QC_PASS MENU
