# Review R26 (code + SEC-R10 + search panel)

Files read: commands/search.rs (read), lib.rs (read), place_tests.rs (read), remote_search_tests.rs (read), ui/search_panel.rs (read). Context: vr-remote/src/search.rs place_hit/clean_rel, app.rs open_path, ui/safe_text.rs. Test run skipped (notes: 6 passed).

## Findings
1. MEDIUM (security, SEC-R10) commands/search.rs:967-968 open_match -> report_open_error (287-293). When a remote hit is opened today, App::open_path reads a LOCAL file; if it does not exist the error is `"{path.display()}: ..."` and goes into app.error() unsanitized (App::notify does not filter). A server file named `a\x1b[2J‮.txt` puts ESC / bidi into the notice row. Reachable now (most remote hits have no local twin). Fix: in a remote window, sanitize the text in open_match's error path (crate::ui::safe_text::sanitize(&e.to_string())); add a test with a hostile name + Enter.
2. MINOR (security, lexical check) commands/search.rs:648-650. `folder.starts_with(r)` is component-wise but does not reject `..`: `<root>/../../etc` passes. The folder is not server-supplied today (explorer/user), and the server confines, but SEC-R10 asks that `..` cannot bypass it. Fix: also require no `Component::ParentDir` in folder (or use workspace::normalize first); add a test.
3. MINOR (correctness) commands/search.rs:844-853 sanitize_hit + open_match:978-979. match_range is remapped to the sanitized text, but open_match uses its width to select in the real buffer. A match containing a tab / control / bidi char selects a wider span than the real match (TAB -> up to 4 spaces). Range for display is correct; selection is not. Low impact; keep the original width (e.g. keep it only for the display, or recompute from the opened line).
4. NOTE (not a defect of this diff) Open of a remote hit opens the LOCAL file with the same path (open_path -> Document::open, app.rs:768-782); the test remote_search_enter_on_a_hit... only passes because paths are identical locally. Until R23 a same-named local file is shown with the server's line/col selection. Also explorer.rs:1848 folder_under_cursor canonicalizes locally, so folder scope from the explorer returns None in a remote window until R23.

## Checks that pass
- Start/stream/cancel: one channel and one cancel flag through Remote::search; attach -> cancel_running sets the flag of the old run and drops its rx (sends then fail, stream ends); empty query/Esc go through the same path. No orphan found.
- Hit text, names, folders (file_label, both result and preview use) and errors sanitized; match_range remap is correct (prefix sanitize equals full-string prefix since TAB stops are sequential).
- Hit paths: root.join(clean_rel) in place_hit, rejects `..`, absolute, empty.
- search_panel.rs file_label change: needed (names are rendered there), safe, local names go through a no-op for normal names (control chars in local names now shown as ^X, an acceptable change). place_tests.rs ServerFs pub(crate): needed by the new tests, test-only (cfg(test) module), safe.
- Local search path unchanged (else branch identical; sanitizing gated on `remote`).

## Rule check R26
| Rule | Status | Evidence |
|---|---|---|
| AC-R11 | pass | start/cancel/stream verified in code; tests cover new/empty query; Esc same path |
| SEC-R10 | fail | finding 1 (open error notice), finding 2 (`..`) |
| BASE-1 | pass | two flagged out-of-row edits, both justified |
| BASE-50 | pass | read-only review |

CHANGES_REQUESTED

## Fix round 1 re-check
Diff (git diff HEAD, search.rs + remote_search_tests.rs) read in full: 9 search.rs hunks, all intended (FileGroup.widths + its 2 constructors, report_open_error, in_workspace, drain width, open_match, escape, test fixture). Header of search.rs intact; no stray hunks.
- Finding 1 fixed: report_open_error sanitizes in a remote window. Test would fail without the fix (local twin missing -> error carries ESC/U+202E).
- Finding 2 fixed: ParentDir refused in the remote branch. Test would fail without it (`../x` passes starts_with).
- Finding 3 fixed: width taken before sanitize_hit, stored in widths, used by open_match (fallback to range width). Test would fail without it (tab-widened range selects extra text).
- Esc: new branch is gated on app.is_remote() && running(), so local search is unchanged; clear_results cancels the run. Test checks the cancel flag.
- Note (minor, no action): in a remote window Esc with a running search also clears the results list; acceptable for a cancel.
APPROVED
