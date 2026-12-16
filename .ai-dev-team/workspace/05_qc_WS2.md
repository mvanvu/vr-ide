# QC WS2 (build 92a68a70, binary qa-artifacts/WS2/target/debug/vr-ide, pty via qa-artifacts/WS2-qc/flow.py, temp HOME/XDG)
Evidence: qa-artifacts/WS2-qc/<case>.txt (screen dumps + colour dumps); cases in cases1..6.json.
| # | Check | How | Result |
|---|---|---|---|
| 1 | one folder, en/vi, 80x24 + 120x40 (+ctrl+e): WORKSPACES header + `+`, root `ws` with tree, SSH below | c01-c03, d02, n2, n3 | pass |
| 2 | no folder, en/vi, 80x24 + 120x40: header, `+ Add workspace` row, SSH; welcome unchanged | c04, c05, n4, n5, m4 | pass |
| 3 | header `+` click opens Add Workspace picker | m2 | pass |
| 4 | add row click / Enter, header Enter open the picker; Esc closes | m4, m5, n1, p1, k3 | pass |
| 5 | root collapses/expands: Left, Right, Enter, click (single root too) | m1, m3 | pass |
| 6 | keys: Home/Down/Up/End walk header, root, files, SSH header, connection; End lands on last row | k1 | pass (cursor does visit header rows, like the SSH header before; only selection skips them) |
| 7 | start-up cursor with no folder + connections stays on SSH header (HL row 2) | c04/m4/m5 start | pass |
| 8 | git tints and badges (M/U/R, yellow/green fg) on files under the root | k1, n2, n3 colour dumps | pass |
| 9 | no state-folder-less sections issue: no host, no folder: header + add rows + `+ Add connection` | n5 | pass |

Observations (not defects of WS2):
- In a folder window the cursor starts on the WORKSPACES header row after ctrl+e (before: on the root row); Enter there opens the add picker.
- At 19-column explorer width (80x24) the badge of the longest names (`tieng_viet.txt`, `untracked.txt`) is clipped; colour tint remains. Layout rule unchanged by this diff.
- Not run: real picker add of a second root, remote window dimming (needs ssh server), 120x40 collapse flows (same code path).

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| REQ 24 | pass | 1, 2, 5; no WORKSPACE content section remains, SSH + Workspaces add buttons present |
| EASE add (click+Enter) | pass | 3, 4 |
| EASE collapse/expand | pass | 5 |
| EASE keys | pass | 6 |
| EASE start-up cursor | pass | 7 |
| EASE git marks | pass | 8 |
| REAL sizes/langs/states | pass | 1, 2 |
| REAL welcome unchanged | pass | m4, n4 (list/buttons visible as before) |

QC_PASS WS2
