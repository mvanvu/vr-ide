# Review R22: explorer, watcher and file index through `fs()`

Reviewer tools: Read, Bash (read-only git/grep plus one run-heavy test), Skill, SendMessage, SubagentHandback. Skills loaded: code-review-checklist, security-review-checklist. ui-ux-design was not loaded: design QA used the two new snapshots and the dialog test against the task row.
Diff: `git -C .claude/worktrees/r22 show HEAD` (4763bb3). Test run: `cargo test -p vr-ide --lib remote_explorer`, 11 passed, 0 failed.

## Findings

[major] crates/vr-ide/src/commands/explorer.rs:368 + :986 — late-listing re-read never stops when a listing takes more than 300 ms
Scenario: a remote window has an expanded folder whose `List` always takes more than `LIST_WAIT` (300 ms). That happens on a link with 250 ms or more round trip (a Vietnam to EU/US server), or with a large folder such as `node_modules`. `reload` calls `children`, which waits 300 ms on the UI thread and returns `Answer::Stale` with a notice registered. `list` marks the folder pending because more than 250 ms went by. The fetch ends and announces `Modified(dir)`. The `:986` arm marks it dirty, `flush` re-reads it, and `fs_cache::list` starts a new fetch because `inflight` was cleared when the last one completed (fs_cache.rs:200). That fetch also takes more than 300 ms, so the answer is Stale again with a new notice, and the cycle repeats. The result is a request per round trip per such folder, with no user action, for as long as the folder stays expanded. Each cycle also blocks the UI thread for 300 ms per folder, so the editor stutters all the time.
Fix (in this row): re-read once per announcement. Keep a set `announced` (moved from `pending` in the `:986` arm). When `list` re-reads a folder from that set, accept the answer as final: do not add it to `pending` again. The cache already holds the answer that was just announced, so the data is fresh. The next notice then falls into the plain `Modified` arm, where the folder is known, so nothing more happens. Add a test with a fake `WorkspaceFs` whose `children` always takes 300 ms or more and announces: after one announcement, `reload_count()` goes up by exactly 1 and stays there. A better long-term fix belongs in vr-remote: keep a completed fetch's result as `Fresh` for about 1 s, so the re-read after an announcement does not fetch again.

[major] crates/vr-ide/src/commands/explorer.rs:385-399 — empty-root check can freeze the UI for up to 30 s
Scenario: a remote window has an empty root (a new project, or only hidden files with hidden files off), and the link stalls (Wi-Fi switch, laptop wakes, the 30 s silence window not reached yet). Any re-read of that root (expand, `flush` after a watcher event, `refresh_after`) gets the cached empty listing after 300 ms. It then calls `remote.browse(dir, false)` on the UI thread, which uses `fs_cache::fetch` with `LIST_DEADLINE` = 30 s. The window freezes for up to 30 s. Deviation 1 says UI blocking is bounded by the 10 s RemoteFs deadline, which is wrong for this call. The browse also runs again on every re-read of an empty root.
Fix: call `empty_root` only when the listing came back in time (`started.elapsed() < LATE_LISTING`). A stale answer is re-read on its announcement anyway. Also give the by-name check a short deadline: a `Remote::browse_with_deadline`, or put the check into the same budgeted cache path. Long term, the helper should report a removed root (as the note says).

[low] crates/vr-ide/src/commands/explorer.rs:1784-1787 — CWE-451: the permanent-delete dialog names the host the server reports, with no length cap
Data path: `Welcome.host` (server text, HostInfo docs: "raw server text") → `sanitize` → title "Delete permanently on {host}?" and the "deleted … on {host}" notices.
Exploit: a compromised or misconfigured helper reports `host = "staging"` (or a long string that pushes the real meaning out of the title). The user confirms a permanent delete believing it targets a different machine. This is the only guard before an irreversible delete (D35). SEC-R21 already keeps `host` out of the title and status bar for this reason, and SEC-R10 asks for a length cap.
Impact: the user misidentifies the target of an irreversible delete. Sanitizing blocks escape sequences, not a spoofed name.
Fix: cap the shown host (for example 64 chars with `…`). When the connect flow keeps the validated ssh destination in the place (R18/R19 or later), use that in the dialog instead of `info().host`. Until then, uncertain: it depends on whether the place gains the target in this phase.

[minor] crates/vr-ide/src/commands/explorer.rs:1336-1340 — SEC-R10: the Rename prompt's input holds the raw server name
Scenario: a server name holds U+202E or U+2028. The prompt label is sanitized, but the editable value `row.name()` is drawn as-is. ratatui drops C0 controls but not bidi or format characters, so the text in the input is reordered. Editing has to keep the raw name, so the fix is in how the input is drawn: draw the value through `safe_text` (caret/`<U+XXXX>` forms) while keeping the raw value in the buffer, or refuse in-place rename of such names with a notice. The developer listed the Move prompt's initial value as the same case.

[minor] crates/vr-ide/src/commands/explorer.rs:180 — the 250 ms rule copies a constant from another crate by hand
Scenario: if `fs_cache::LIST_WAIT` drops below 250 ms, or the cache waits longer, Stale answers are no longer marked pending. Their announcements then hit the "known path" arm and are dropped, so the explorer shows the old listing until another event comes. Fix: derive the threshold from `vr_remote::fs_cache::LIST_WAIT` (for example `LIST_WAIT - 50 ms`) and add a compile-time assert. Better: have `WorkspaceFs::children` say whether its answer is stale.

[minor] crates/vr-ide/src/ui/explorer.rs:151-153 — a remote link always shows `↗`, so broken and looping links lose their marks
Scenario: a server link that is broken or loops looks the same as a working one, while a local window shows `✗` or `↻`. Fix: keep `↻`/`✗` for `Symlink(Loop|Broken)` and use `↗` for the others. This costs one match arm.

[minor] crates/vr-ide/src/app.rs:639-646 — the place watcher depends on the local watcher being created
Scenario: the local `Watcher::new` fails (the user's inotify instance limit is reached). `fs_tx` stays `None`, so no place watcher is made, late listings are never announced (a "reading…" row that never resolves), and server changes never show. The user does see one "watch off" notice. Fix: in a remote window, create a channel for the place watcher even when the local watcher fails.

## Judgement of the developer's deviations
1. Blocking ops on the UI thread until R23: acceptable as temporary only if it is recorded as a D-entry owned by R23, with the real bound. The `browse` path is 30 s, not 10 s (see the second major).
2. Doc watches still local: acceptable. In production the fence refuses `Document::open` of server paths, so nothing local is read, and opening from the tree is R23's job. R23 has to route doc watches through `ws_watcher()`.
3. Empty-root extra browse call: acceptable as a workaround for a helper limit, but not while it is unbounded and runs after a stale answer (second major).
4. The 250 ms "on its way" rule: the idea is right (the explorer cannot see Stale from Fresh), but together with the `:986` arm it produces the endless re-read (first major), and the constant is fragile (minor).
5. Sanitizing in local windows too: acceptable. Normal names are unchanged, local snapshots are unchanged, and local names can hold escapes too.

## Other checks (no finding)
- Points 1 and 7: every new local call sits in a `!is_remote` branch (`sync_explorer_watches` metadata, `really_in_another_root`, `below_root_of`, `check_tab_free`, `not_shown_reason`, `folder_under_cursor`, `report_leftovers`, `active_root`, `refresh_root_info`). The one `// place: local-state` line only removes local inotify watches. `start_index` uses `Remote::file_list`. Local windows keep `LocalFs::children`, which is the same `Tree::new(root,…).children`. Trash, `missing` and `pending` behave the same locally (LocalFs never returns WouldBlock).
- Point 2: `DialogAction::Trash` is built only in `delete()` (explorer.rs:1842), and `answer_trash` is reached only through `Outcome::Chosen(0)` (dialog.rs:185). Keyboard, menu and multi-select all go through the dialog. `selected = 1` (Cancel), and the test checks both Cancel and the delete.
- Point 3: rows, notices, `describe`, the dialog message, the unsaved list and palette titles are sanitized. Links are never expanded (`expandable()`, `push_children` `!link`), and activating one gives a notice.
- Point 4: the "reading…" row is skipped by `activate`, `rename` and `targets` (copy, cut, delete, move), and `expandable()` is false for it.
- Point 6: the late-listing event and `list` both run on the UI thread, so `pending` is always set before the announcement is handled. The place watcher and the config watcher share one channel. Apart from the loop above, no ordering problem.

## Files read
- crates/vr-ide/src/app.rs — read
- crates/vr-ide/src/app_workspace.rs — read
- crates/vr-ide/src/commands/explorer.rs — read
- crates/vr-ide/src/commands/explorer_menu.rs — read
- crates/vr-ide/src/commands/palette.rs — read
- crates/vr-ide/src/i18n/en.toml — read
- crates/vr-ide/src/i18n/vi.toml — read
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/remote_explorer_tests.rs — read (delete test and helpers; the rest skimmed through the test run)
- crates/vr-ide/src/snapshots/vr_ide__remote_explorer_tests__remote_explorer_names_30x5.snap — read
- crates/vr-ide/src/snapshots/vr_ide__remote_explorer_tests__remote_explorer_reading_30x6.snap — read
- crates/vr-ide/src/ui/explorer.rs — read
- crates/vr-ide/src/workspace.rs — read
- Followed contracts: vr-remote/src/fs.rs (children, watcher, browse), fs_cache.rs (list, spawn, LIST_WAIT/LIST_DEADLINE), remote.rs (HostInfo), vr-core/src/fence.rs, commands/dialog.rs:185, place.rs, place_table.rs.

## Rule check R22
| Rule | Status | Evidence |
|---|---|---|
| AC-R6 | fail | Server ops, the D35 dialog and changes within 2 s all pass (tests). But a slow folder causes an endless re-read and 300 ms UI blocks (first major), and the empty-root check can freeze the UI for up to 30 s (second major). |
| AC-R11 | pass | `start_index` → `Remote::file_list`. Test `remote_explorer_goto_file_lists_the_servers_files`, with the decoy absent. Titles sanitized. |
| AC-R17 | pass | All new local calls are behind `!is_remote`. Decoy snapshots are unchanged in every remote test. File opens are fenced (R23). |
| SEC-R8 | pass | Listing, ops, delete, watches and index all go through `app.fs()` / `Remote`. Only one local-state line (unwatch). |
| SEC-R10 | pass (minor gaps) | Rows, notices, dialog and palette are sanitized (snapshot names_30x5). Gaps: raw value in the Rename prompt input, and the host has no length cap. |
| SEC-R12 | pass | Links get `link=true`, are never expanded, and activating one gives a notice. No local canonicalize of server paths. |
| REAL | pass (minor) | "reading…" is dim italic and aligned with its siblings (snapshot reading_30x6). The `↗` mark hides broken and looping links (minor). |
| EASE | pass | Placeholder instead of an error. Cancel is the default on the permanent delete. Host and "cannot be undone" are in the dialog. |
| BASE-3 | pass | Red step (4 compile errors) in note c1, green 11/11 (re-run here). |
| BASE-16 | pass | Reuse table. `sanitize`, `WorkspaceFs`, `file_list`, `ConfirmDialog` reused. |

CHANGES_REQUESTED

## Fix round 1 re-check
Scope: `git -C .claude/worktrees/r22 diff HEAD` (explorer.rs, app.rs, ui/explorer.rs, remote_explorer_tests.rs). Re-ran `cargo test -p vr-ide --lib remote_explorer`: 17 passed, 0 failed.

| Earlier finding | Status | Evidence |
|---|---|---|
| [major] endless re-read | fixed | `on_fs_event` moves the folder from `pending` to `announced`. `list` treats the next listing as final (`late && !announced`). The follow-up notice falls into the plain `Modified` arm, where the folder is known, so it is ignored. `announced` is pruned by `set_roots`, `collapse` and `attach`. Test checks reload_count +1. |
| [major] empty-root check up to 30 s | fixed | Runs only for an answer that came in time (`!late`). `browse` runs on its own thread and the UI waits at most `recv_timeout(LIST_WAIT)`. Test on a hung link takes less than 2 s. |
| [low] host from the server, no cap | fixed (cap) | `host_label`: sanitized and cut to 64 chars with `…`. Using the validated ssh target is left to R28, as the code comment says. Fine, since the place does not hold that target yet. |
| [minor] raw name in the Rename prompt | fixed | The prompt shows the sanitized name. `answer_rename` keeps the real name when Enter is pressed on unchanged text. An edited name is exactly what the user saw (WYSIWYG). |
| [minor] hand-copied 250 ms | fixed | `LIST_WAIT - 50 ms` plus a compile-time assert. |
| [minor] link icon | developer's reply accepted | See below. |
| [minor] place watcher needs the local watcher | fixed | `ensure_place_watcher` creates its own channel. `start_watcher` reuses it and also starts the place watcher on its error path. `attach` starts it as well. No receiver is lost. |

**Link icon disagreement: the developer is right.** vr-server/src/fs_read.rs:409-415 sends a folder link that leaves the root as `LinkTo::Loop`, by design ("the kind the client never expands"), and an outside target it cannot resolve as `Broken`. On a server row, `↻`/`✗` would label working links as loops or broken. Keeping `↗` and dimming Broken/Loop rows gives the hint without the wrong label. A real in-root loop and an outside link now look alike (dimmed `↗`), but activating either gives the same link notice, so nothing misleads the user into an action. Phase 2 could separate them by having the helper send a distinct `Outside` kind. That is a vr-proto change and no finding here.

**Can the detached browse threads pile up on a hung link?** In practice, no. A thread is spawned only after a `List` on the same session answered within 250 ms, and every `List` is a new round trip (the cache's `inflight` is cleared after each fetch). On a hung link, `List` comes back late, so `empty_root` is skipped and no thread starts. For threads to stack, `List` would have to keep answering fast while `Browse` hangs. Even then the count is limited to the re-reads of empty roots within one 30 s window, and each thread ends at `browse`'s own deadline. No finding. A possible later refinement: skip spawning while a check for the same root is still running (an `AtomicBool` per root).

**Is "no answer in 300 ms = still there" the right fail direction?** Yes. The missing mark is advisory. A false "missing" would show ✗ and the notice "Remove Folder takes it out of the workspace", which pushes the user to remove a valid folder, and it would also change `active_root`. A false "present" only shows an empty root, which is what the listing returned anyway. The next re-read checks again, and a real removal causes one: the place watcher reports `Removed(root)`, `touch` marks the expanded root dirty, it is re-read, and the check runs again. Wrongly showing a root as present is the safe error.

**New issues:** none found. On the error path, a re-read of an announced folder can return `WouldBlock` again only when the cache holds no last listing and the fetch failed slowly. That retries once per fetch deadline (up to 30 s apart), not in a tight loop. Accepted.

### Rule check R22 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-R6 | pass | Both majors fixed. Re-read-once and hung-link tests pass, 17/17. |
| AC-R11 | pass | Unchanged since round 0. |
| AC-R17 | pass | No new local calls this round. |
| SEC-R8 | pass | Place watcher channel independent of the local watcher. No local path calls added. |
| SEC-R10 | pass | Host capped at 64 and sanitized. Rename prompt sanitized. |
| SEC-R12 | pass | Links are still never expanded. The server's Loop/Broken meaning is respected. |
| REAL | pass | `↗` plus dim for Broken/Loop rows. Snapshots unchanged. |
| EASE | pass | Unchanged since round 0. |

APPROVED
