# GF2 gate fix (L1 links)
- step 1: read gate logs (qa-artifacts/GATE-WS2/ide_rerun.log)
- step 2: root causes found
- step 3: fixes applied, rustfmt on the two changed files
- Files changed: crates/vr-ide/src/links_tests.rs, crates/vr-ide/src/ui/terminal_view.rs (links.rs unchanged)
- Tests added: none; three existing tests corrected / made green.

## Findings and decisions
1. `a_hovered_target_keeps_its_scheme_and_host_whole_and_cuts_only_the_path` (links_tests.rs:833) — **test wrong**.
   `https://` + host is exactly 70 cells; at `fit_target(long, 70)` the room is 70-4 = 66, so the host cannot stay whole
   and the code correctly falls to the host-only cut (`…` + right-most host part), which the second half of the same
   test asserts at width 30. The first half asked for a whole 70-cell host inside 66 cells, which is impossible.
   Fix: first half uses width 80 (room 76): expected `https://<host>/a/ve…` (host whole + `/`, path cut, ≤76 cells).
   The CWE-451 property (real domain never pushed off; only path shortened) is unchanged.
2. `the_exited_banner_is_never_underlined` (:611) — **code wrong**. `render_cells` underlines the hovered link, then
   `render_grid` draws the exited banner with `buf.set_style(row, theme.popup)`; ratatui's `set_style` patches, so the
   UNDERLINED modifier survived under the banner text (contradicting render_cells' doc: "under ... any banner drawn
   after"). Fix in ui/terminal_view.rs `render_grid`: the banner row style is `theme.popup.remove_modifier(UNDERLINED)`.
   Deviation from brief scope "render_cells underline only": the fix is 1 line in the banner code of the same file
   (render_grid, the only banner site — `grep exit_long` finds no other renderer); putting banner knowledge into
   render_cells (also used by AI panel / SSH full screen) would be the wrong layer.
3. `a_path_printed_under_a_typed_ssh_never_opens_locally` (:713 "ssh never held the terminal") — **test wrong (environment
   unsound)**, code right. `foreground_name` reads `/proc/<pgid>/comm`; the kernel sets comm from the basename of the
   exec'd path, so a symlink `ssh` would give comm=ssh. But on this machine /bin/cat -> /usr/lib/cargo/bin/coreutils/cat
   (multicall uutils), which checks argv[0] and refuses:
   `Security violation: Requested utility 'ssh' does not match executable name` (rc=1) — reproduced with a symlink in a
   temp dir. So `ssh` exited at once and never held the terminal.
   Fix: `bin/ssh` is a `#!/bin/sh\nread line\n` script, mode 755. Verified: such a script waiting on stdin shows
   `/proc/<pid>/comm` = `ssh`. The test still runs a real shell, a real foreground program named `ssh`, and asserts
   the ctrl+click on `x.rs:2` (existing local file) opens nothing — AC-L4 ("remote place's file paths are not opened
   locally") unweakened; the decision stays in vr-ide code (`foreground_name` → refusal), USER-13.

## Commands run (no cargo: USER-20)
```
$ echo hi | <tmp>/ssh   # symlink to /bin/cat
Security violation: Requested utility `ssh` does not match executable name: /usr/lib/cargo/bin/coreutils/cat
rc=1
$ (sleep 0.5 | <tmp>/ssh) & ; cat /proc/<pid>/comm     # script variant
ssh
$ rustfmt --edition 2024 links_tests.rs ui/terminal_view.rs && rustfmt --edition 2024 --check ...
rc=0
$ git status --short
 M crates/vr-ide/src/links_tests.rs
 M crates/vr-ide/src/ui/terminal_view.rs
```

## Tests for the gate
- links_tests::a_hovered_target_keeps_its_scheme_and_host_whole_and_cuts_only_the_path — host whole + path cut at 80; host-only right-most cut at 30.
- links_tests::the_exited_banner_is_never_underlined — no banner cell carries UNDERLINED while a link under it is hovered.
- links_tests::a_path_printed_under_a_typed_ssh_never_opens_locally — a foreground program named ssh blocks local path opens.
unverified: tree not compiled since step 3 (USER-20: the gate compiles and runs once all fixes are in).

## Out-of-scope noticed
- Other gate failures in the log carry the "Free disk space is low" notice (ai_team_tests, ai_switch_tests): disk-floor notice leaking into notice assertions; belongs to other fixers.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| executable named ssh in tests | links_tests.rs (PermissionsExt already imported) | std::fs write + set_permissions, no helper needed |

## Self-review
Diff is 3 hunks; each failing assertion traced to root cause; no assertion weakened (bounds follow the 4-cell label margin of fit_target).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff touches only links_tests.rs and ui/terminal_view.rs (git status) |
| BASE-3 | pass | failures reproduced from gate log; ssh cause reproduced by hand (Commands run) |
| BASE-14 | pass | no long command, no sleep loop |
| BASE-15 | pass | only own throwaway shells, all exited |
| BASE-16 | pass | Reuse table |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start, progress lines |
| BASE-24 | pass | nothing staged |
| BASE-34 | pass | no denied step |
| BASE-38 | pass | rustfmt only on the two changed files |
| BASE-51 | pass | no experiment on project files |
| BASE-54 | pass | no build output written |
| COST-8 | pass | edits via Edit tool, few turns |
| COST-9 | pass | nothing left running |
| COST-13 | pass | probes in mktemp dirs removed |
| COST-31 | pass | Self-review section |
| COST-37 | pass | no compiler run (USER-20) |
| COST-38 | pass | Tests for the gate section |
n-a: BASE-2, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-11, BASE-12, BASE-13, BASE-17, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-55 (gate fix round, no cargo per USER-20; no commit, dependency, schema, UI-screen, secret or removal involved)
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-12, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-39 (no build, test run, browser, server or snapshot in this round)

DONE GF2
