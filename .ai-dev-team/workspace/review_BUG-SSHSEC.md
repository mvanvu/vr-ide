# Review BUG-SSHSEC (commit bcc4c9e)

Tools available: Read, Bash (non-mutating), Write, Skill, SendMessage, SubagentHandback.

## Files read
crates/vr-ide/src/commands/explorer.rs read; crates/vr-ide/src/remote/mod.rs read; i18n en.toml/vi.toml read; remote_connect_wiring_tests.rs read; docs/remote.md read. Callers followed: add_place, ensure_loaded, ui/explorer.rs follow_cursor, ui/mod.rs side layout, terminal reveal.

## Findings
- [nit] commands/explorer.rs:1023 — a user who hid the explorer on purpose (ctrl+e, local folders open) gets it forced open on every connect. Acceptable (see Design QA); no change required.
- [nit] remote_connect_wiring_tests.rs — tests do not assert that focus stays on the terminal; the code never touches `app.focus`, so no defect. Optional: add `assert_eq!(app.focus, Focus::Terminal)` after the connect.

No blocker/major findings. Every connect end goes through poll_handover -> add_place (new, refill, recent #n, ctrl+f1, /remote target), so reveal covers all entry paths; the no-folder end now ends the handover (master closed) and notices once; no new disk read of server paths.

## Design QA
Recommendation: keep both behaviours. The connect is an explicit user action whose result (the place) is reachable only through its explorer section (forget, folders, cursor-based commands: AC-4), so bringing it into view is the expected result, not a surprise. Moving cursor/scroll once at connect time is the same as "reveal active file". Showing a hidden explorer is right for the no-folder window (explorer hidden only because it was empty, and docs/remote.md says the section is the way to see the place). Only a deliberately hidden explorer is overridden, and one ctrl+e hides it again. Optional refinement if the user objects: set `visible = true` only when the window had no local roots; not required. Keys/focus stay on the new SSH tab, so no typing is redirected.

## Rule check BUG-SSHSEC
| Rule | Status | Note |
|---|---|---|
| BASE-1 | pass | docs sentence allowed; i18n key + tests in scope |
| BASE-2 | pass | no signature/contract changed; docs match behaviour |
| BASE-9 | pass | no-folder end closes master via end_handover; no helper left; no new server-path read on this disk |
| BASE-20 | n-o | nothing removed |
| BASE-23 | pass | all entry paths funnel through add_place; hidden/shown explorer, with/without local folders covered by two tests; focus untouched |
| BASE-47 | pass | evidence of red/green and guard in notes consistent with diff |
| USER-13 | pass | the no-folder end decided and reported by code (open_failed) |
| USER-21 | pass | neutral names bob@h, 192.0.2.10 |
| AC-1 | pass | section in view, explorer shown |
| AC-2 | pass | err_no_folder notice; test |
| AC-3 | pass | regression test of reported path |
| AC-4 | pass | forget reachable from cursor on section; tested |

APPROVED
