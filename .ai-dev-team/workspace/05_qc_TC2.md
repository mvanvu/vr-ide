# QC TC2 (build vr-ide at worktree .worktrees/tc2 499e0935, debug build, --tui in a pty; harness qa-artifacts/TC2-qc/h.py + t*.py, captures c*.txt)
Engine: real binary in a pty with a small VT emulator (truecolor cells), temp HOME with its own .bashrc (PS1, alias, PROMPT_COMMAND to file, DEBUG trap to file). zsh not installed: n-a.
1 PASS rc applied: PS1 `QCPROMPT$ ` unchanged; alias `qcal` -> ALIAS_OK; pc.log 9 lines for 9 prompts; dbg.log 30 lines (trap runs); `false` then `echo rc=$?` -> rc=1; `false; echo $?` -> 1 (t2.py, t12.py)
2 PASS true/echo -> `●` fg #1b81a8; false -> `×` fg #f14c4c; sleep 5 running -> `○` (#696b6f); after finish -> `●`; empty Enter -> no mark; after wheel scroll to history top, marks sit on their prompt rows (c2-scrolled.txt); resize 50 then 100 columns: no mark lost (t3.py). Note: error glyph is `×` (dev deviation D? "error-small"), not `●`; acceptable.
3 PASS terminal focus: ctrl+up from bottom -> last command highlighted (focus colour bg #5a9be6), repeat steps up one command each; ctrl+down walks back, then bottom; typed key `q` -> view back at bottom (t4.py). Editor focus (click editor): ctrl+down moved line L3 below L4 (edit.move_line_down), terminal stayed at bottom (t5.py).
4 PASS hover on gutter mark: `Command executed now and took 0ms`; false: `Command executed now, took 0ms and failed (Exit Code 1)`; vi: `Lệnh đã chạy vừa xong và mất 0ms` / `... bị lỗi (Mã thoát 1)`; running `○`: no popup; pointer away: popup gone; mark on the panel's last row: popup drawn on the row above, on screen (c4-bottomrow.txt, c4-*.txt).
5 PASS drag selection C..F on a marked terminal highlighted exactly columns of C,D,E,F; ctrl+click on a link opened exactly `https://example.com/q?a=1` (stub xdg-open log) (t8.py). Plain click does not open (pre-existing behaviour not checked against base).
6 PASS `exit 3`: row starts with ` * ` drawn fg=bg-colour on fg-colour background (reverse), rest of the line in terminal fg #d0d4da on #1e2127; 80x24: " *  [process exited 3] — Enter to restart, ctrl+w to close"; 40x12: " *  exited 3 · Enter · ctrl+w" (c6-*.txt).
7 PASS `\e[1;31mX` -> fg #f14c4c (bright red) with bold; `\e[31mY` -> #d96262; bold default stays #d0d4da (t9.py).
8 PASS SHELL=/bin/sh and /usr/bin/dash: shell works (`$ ` prompt), no marks, no OSC 133 in output, VR_IDE_INJECT empty, no shell-integration folder created. bash: folder mode 700, vr-ide.bash 600; second start left both mtimes unchanged (t10.py). zsh scripts: n-a (not installed; dev's args/env unit test only).
9 PASS terminal with SHELL=/bin/sh: size 100×10 (full width, no gutter); bash with integration 99×10 (gutter column). `yes | head -200000` then prompt back in 2.0-2.4 s, next command responsive, marks correct, ctrl+up works afterwards (t11.py). Developer's TS3 flood tests green per notes (not rerun).

## Rule check
| Rule | Result | Evidence |
|---|---|---|
| BASE-46 | pass | build id 499e0935 stated |
| BASE-54 | pass | builds/captures only under qa-artifacts/TC2 and TC2-qc |
| BASE-50 | pass | project tree untouched |
| BASE-14/15 | pass | cargo via run-heavy in background; no pkill (own pty children killed by pid) |
| BASE-17 | pass | temp HOMEs only in TC2-qc |
| BASE-34 | pass | no UA/unofficial endpoints (a pip install of a helper was blocked, not retried) |
| REAL / EASE / GOLDEN | pass | checks 1-9 on the real binary; typing/selection geometry unchanged |

QC_PASS T TC2

## Re-check R1 (build vr-ide at worktree .worktrees/tc2 9338d9a3, debug, --tui in a pty; harness qa-artifacts/TC2-qc/r1.py + t2/t4/t5/t9/t11, captures qa-artifacts/TC2-qc/r1/)
Engine: real binary in a pty with the VT emulator, temp HOMEs under r1/, bash 5.3; zsh n-a.
1 PASS venv-style prompt (`PS1="(venv) $PS1"` typed after start): `true` -> ●, `false` -> ×, `sleep 2` ○ while running then ●; hover on the × mark: "Command executed now, took 0ms and failed (Exit Code 1)"; ctrl+up x4 walks echo LAST, sleep 2, false, true (not the top of history) (r1/c1.txt, c1-up4.txt)
2 PASS `cat foo` Tab Tab: list `fooa foob` printed, prompt redrawn; old prompt row has no mark, only the redrawn prompt row has ○; after ctrl+c only `true` ● and the fresh prompt ○ (r1/c2.txt)
3 PASS bash-preexec sourced from rc: start one ○ (current prompt); 3 empty Enter -> no extra marks; `true` ●, `false` ×, `(exit 3)` ×, hover "took 1ms and failed (Exit Code 3)" (r1/c3.txt)
4 PASS SHELL=/bin/sh, `cat -v`: ctrl+up/ctrl+down echo `^[[1;5A^[[1;5B` (reach the program); bash tab with marks: ctrl+up highlights n2 then n1, ctrl+down back to n2 (r1/c4-sh.txt)
5 PASS `exit 3`: 40x12 -> " *  exited 3 · Enter restart · ctrl+w"; 80x24 unchanged " *  [process exited 3] — Enter to restart, ctrl+w to close" (r1/c5-*.txt)
6 PASS VR_IDE_STATE_DIR=st (relative, from cwd r1/h6/cwdrel): shell sourced the rc (prompt `(rel) QCP$`, marks work), `echo $VR_IDE_STATE_DIR` -> `st`; pre-made shell-integration folder 755 -> 700, vr-ide.bash 600, parent 700 (r1/c6.txt)
7 PASS binary started with VR_IDE_INJECTION=1, VR_IDE_USER_ZDOTDIR=/x, VR_IDE_STATE_DIR set: `env | grep VR_IDE_` in the bash tab lists only VR_IDE_STATE_DIR and VR_IDE_NEWEST_EXEC (set by vr-ide, not an integration variable); INJECTION and USER_ZDOTDIR absent (r1/c7.txt)
8 PASS regression: marks colours ● #1b81a8, × #f14c4c, ○ #696b6f; ctrl+up/down jumps in terminal focus, editor focus ctrl+down moves line (L3/L4 swapped); bold red X #f14c4c, `[31m` #d96262; flood `yes | head -200000` returns to prompt in under 1 s, next command responsive, ctrl+up highlights it afterwards; sh tab 100x10, bash 99x10 (r1/regress.txt, c8-flood.txt)

## Rule check R1
| Rule | Result | Evidence |
|---|---|---|
| BASE-46 | pass | build id 9338d9a3 stated |
| BASE-54 | pass | build and captures only under qa-artifacts/TC2 and TC2-qc |
| BASE-50 | pass | project tree untouched |
| BASE-14/15 | pass | cargo via run-heavy in background; no pkill |
| BASE-17 | pass | temp HOMEs only in TC2-qc/r1 |
| BASE-34 | pass | none used |
| REAL / EASE / GOLDEN | pass | checks 1-8 on the real binary |

QC_PASS T TC2

## Re-check R2 (build vr-ide at worktree .worktrees/tc2 5162fbb4, debug, one `cargo build -p vr-ide` via run-heavy; --tui in a pty; harness qa-artifacts/TC2-qc/r2.py, captures qa-artifacts/TC2-qc/r2/*.txt, build log build3.log)
Engine: real binary in a pty with the VT emulator, temp HOMEs under TC2-qc/r2/, bash 5.3; zsh n-a. Developer cargo suites not rerun.
1 PASS shared history: rc `PS1='QCP$ '`, HISTFILE=$H/hist, histappend, `PROMPT_COMMAND='history -a; history -n'`. After `true`, `echo A` (● ●), a foreign line appended to the HISTFILE before each of 3 empty Enters (and once more later): no mark on the empty rows (only the current prompt ○); `false` -> ×; ctrl+up x3 highlights `false`, `echo A`, `true` (empty prompts skipped), 4th: nothing more (r2/h1.txt)
2 PASS precmd-style: `precmd(){ history -a; history -n; }; PROMPT_COMMAND=(precmd)`, same steps: identical marks and ctrl+up sequence (r2/h2.txt)
3 PASS `PROMPT_COMMAND='history -a'`, HISTCONTROL=ignoredups, `history | wc -l` typed 3 times: all three rows carry ● fg #1b81a8, current prompt ○ (r2/c3.txt)
4 PASS round-1 regression: `PS1="(venv) $PS1"` -> `true` ●, `(exit 3)` × with hover "took 0ms and failed (Exit Code 3)"; 2 empty Enters -> no marks; ctrl+up walks exit 3, true, PS1 line. SHELL=/bin/sh tab `cat -v`: ctrl+up/down echoed `^[[1;5A^[[1;5B` (passthrough, D-UX4-28) (r2/c4.txt, c4-sh.txt)

## Rule check R2
| Rule | Result | Evidence |
|---|---|---|
| BASE-46 | pass | build id 5162fbb4 stated |
| BASE-54 | pass | build and captures only under qa-artifacts/TC2-qc |
| BASE-50 | pass | project tree untouched |
| BASE-14/15 | pass | cargo via run-heavy in background; no pkill |
| BASE-17 | pass | temp HOMEs only in TC2-qc/r2 |
| BASE-34 | pass | none used |
| REAL / EASE / GOLDEN | pass | checks 1-4 on the real binary |

QC_PASS T TC2
