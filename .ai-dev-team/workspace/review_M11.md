# Review M11 (commit 7b0cf3b): CHANGES_REQUESTED, 1 finding (minor)

## Findings
1. minor, tests: crates/vr-ide/src/session_view_tests.rs. Nothing covers the new `Mark.monitor` field (restore.rs:90,101). Held Monitor view + user opens Monitor during the saved-tab wait is only caught by that field. Opening the Monitor changes no other Mark field when no Board is open and the panel is already visible. Scenario: delete `monitor` from Mark and every test still passes, yet the saved view would then replace the user's own Monitor tab (anchor reset) or be re-captured as held. Fix: add a test like session_view_held_never_overrides_a_view_the_user_opened with a held `monitor` view and a user `monitor_tab::show`, asserting the held view is dropped. Also add a one-line test that `restore_view` with kind monitor on a remote app leaves `ai.monitor` None (the guard exists at restore.rs:153).

## Checked, no defect
- Session file: the view is kind only; `sanitized()` blanks task for monitor; unknown kinds drop to None, restore goes on (test covers 4 kinds).
- restore_view: remote returns before show; show also refuses remote (SEC-M10 local read only, `start_folder` LOCAL). capture_view: remote gives None.
- Race: when Mark moves, `held()` is None and capture falls to live `shown`; `view_after_wait` shows the Monitor after the tab is added, so the anchor is taken after (no stale close).
- Store is re-read in `show` via `refresh`; nothing from the store is persisted.

## Files read
crates/vr-ide/src/ai/restore.rs read; crates/vr-ide/src/session.rs read; crates/vr-ide/src/session_view_tests.rs read.

## Rule check M11
| Rule | Result | Evidence |
|---|---|---|
| AC-M15 view kind only | pass | session.rs sanitized, test asserts one key |
| AC-M15 live re-read | pass | monitor_tab::show refresh; test with late finding |
| Unknown kind ignored | pass | sanitized `_ => None`; test 4 kinds |
| SEC-M10 local only | pass | is_remote guards in restore_view, capture_view, show |
| Mark race (AC-O9) | pass code / gap test | finding 1 |
| Tests | minor gap | finding 1 |

## Re-check (a558efb, tests only)
- Finding 1 closed: the held-then-user-opens-Monitor test, the remote-window test and QC's hostile-values test are present and assert what the finding asked for.
- D188 holds: `Mark.monitor` is not redundant in production. When the AI panel is already visible and focused, and an ordinary session tab is open (active and tab_count unchanged), `monitor_tab::show` changes nothing but `monitor`. A held view would then wrongly survive over the user's Monitor view. The new test starts with an empty panel (focus and tab_count differ), so it does not isolate the field; this is a test limitation only, not a defect. Keeping the field is right.
- No new issues in the diff.
Verdict: APPROVED M11
