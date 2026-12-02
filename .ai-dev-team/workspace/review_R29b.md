# Review R29b — remote lifecycle part 2

Branch team/r29b (worktree .claude/worktrees/r29b), `git diff master...HEAD` (merge base = master 895839f).
Reviewer: read-only code + security + design QA.

## Verdict: CHANGES_REQUESTED

Counts: HIGH 2, MEDIUM 2, LOW 3.

## Checks run
- Merge check: `git merge-tree --write-tree master HEAD` clean; merge base = master tip.
- `run-heavy.sh cargo test -p vr-ide --lib -- remote_lifecycle session remote_connect place` (CARGO_TARGET_DIR=<wt>/target-rev): `test result: ok. 289 passed; 0 failed`.
- `run-heavy.sh cargo test -p vr-ide --test remote_guard`: `test result: ok. 7 passed; 0 failed`.
- target-rev deleted; worktree status clean.

## Key decision: `remote.disconnect` turns the window local (SEC-R8)
The decision itself is sound and matches spec step 9 ("returns to the empty welcome state"). A fenced empty window
that cannot open a local folder would be worse. Checked state by state:
- Docs, views, syntax, undo history: closed by `close_doc` (unconditional). OK.
- Terminals, AI sessions, AI picker, pending AI add: `close_sessions` + `ai::roots_changed`. OK.
- Place jobs, ws job: cleared. Search: `roots_changed` + `clear_stale`. File index: rebuilt on empty roots. OK.
- Recent lists: `remember_recent` / `remember_workspace` never store server paths (pre-existing guard). OK.
- Explorer `copied` / `children`: cleared by `explorer::attach` when the fs kind changes. `paste` calls `ensure_loaded`
  (so `attach`) first, so a server path in `copied` never reaches LocalFs. OK.
- Session: snapshot of a remote window writes only `[remote]` + layout; `sanitize` clears local fields whenever
  `[remote]` is present and drops a section the recent-remote validator refuses; restore records a recent row only, no
  connect. Loads safely with the server gone. OK.
- NOT OK: the folder picker, git's server binding, the place watcher and (sometimes) the explorer fs survive the switch.
  See findings 1-4. "Window empty" is enforced only by caller convention plus a `debug_assert` (finding 6).

## Findings

### 1. HIGH (SEC-R8): an open server folder picker survives disconnect and picks into the local disk
- `remote/lifecycle.rs:359-361` `ask_not_same` only checks `app.dialog`. It opens the question over an open server
  picker (`PickFor::AddFolder` / `AiAddFolder`, which read the server). The dialog takes keys before the picker
  (`app.rs:1620-1629`).
- `app_workspace.rs:1089` `empty_for_disconnect` does not clear `app.folder_picker`.
- Sequence: Add Folder picker open on the server → link drops → reconnect reaches another folder or server → "Not the
  same" → Disconnect → `disconnect_now` → `become_local` disarms the fence → the picker is still shown with server paths
  → Enter → `answer_folder_picker` → `add_root_checked(<server path>)` (`app_workspace.rs:159-160`, or
  `ai::add_folder_picked`) on the local disk with the fence down. A path named by the server reaches a local fs call.
- Fix: in `empty_for_disconnect`, set `folder_picker = None`, `palette` closed, `explorer.menu = None` (and drop any
  other modal). Also let `ask_not_same` treat an open folder picker like an open dialog (close it, or show only the
  notice). Add a test: open a server picker → not-same → Disconnect → `folder_picker.is_none()` and nothing local was
  touched (fence trap on).

### 2. HIGH: git stays bound to the old server after disconnect (local git broken, local paths sent to the remote exec)
- `git.rs:543-575` `sync_place` sets `git.server` once (`git.server.is_some()` → return). Nothing resets it.
  `App::become_local` (`place.rs:227`) leaves `git.server` and `no_git_noticed` in place.
- After disconnect, opening a local folder runs discovery through `ServerGit.exec` of the closed Remote
  (`git.rs:641-644`). Local repos show no branch or status (and a "git not found on host" state can mark them NoRepo).
  If that exec ever answered, local path names would go to the server: SEC-R8 in the other direction.
- A second connect from the welcome screen: `sync_place` returns early, so the new remote window's git uses the old,
  closed link.
- Fix: in `become_local` (or `remote::disconnect`), shut git down and clear the server binding (`git.shutdown()` keeping
  `started`, `git.server = None`, `no_git_noticed = false`, then `git::roots_changed`). Tests: disconnect → open a local
  repo → branch shown; disconnect → connect again → git runs on the new link.

### 3. MEDIUM: the old server watch set is kept, so a second connect gets no server watches
- `app.rs:669-670` `ensure_place_watcher` returns when `place_watcher.is_some()`. `become_local` never drops it.
- After disconnect → connect, the new remote window keeps the dead watch set of the old link: no change events
  (late listings, R23 change notices) in the second window. Until then, events already queued from the old set reach a
  local window with server paths. They are harmless today only because no root matches.
- Fix: `become_local` sets `self.place_watcher = None`. A test that connects twice and asserts a server change is
  announced in the second window.

### 4. MEDIUM: the explorer can keep the old RemoteFs across disconnect → connect
- `commands/explorer.rs:604-608` `attach` compares only the fs *kind*. `empty_for_disconnect` runs `sync_roots` →
  `attach` while still remote (no-op). After `become_local`, only an explorer render or command re-attaches.
- With the explorer hidden and no fs event, the next connect's `become_remote` → `sync_roots` → `attach` sees
  Remote == Remote and keeps the closed link's `ExplorerFs` and its `children` cache. The second window lists through a
  dead helper, or shows the old server's cached listing for the same path.
- Fix: call `commands::explorer::attach(app)` at the end of `become_local` (or compare the `Remote` identity, not only
  the kind). Cover it in the connect-twice test of finding 3.

### 5. LOW: `counts` can underflow
- `remote/lifecycle.rs:477` `app.terminal.running() - remote_terminals - login`: `running()` reads each tab's status
  again. The status is shared state set by the reader thread (`vr-term/src/terminal.rs:672`). A remote tab that exits
  between the reads makes the subtraction underflow: a panic in debug, a huge "local terminals" number in release.
- Fix: classify every tab in one pass (`for t in tabs { if !t.running() {continue}; match (t.is_remote(),
  t.connect_login.is_some()) ... }`), or use `saturating_sub`.

### 6. LOW: "window empty" before the fence comes down is only a `debug_assert`
- `place.rs:228`: in release, `become_local` disarms the fence whatever is still open. Today the only caller is
  `disconnect_now`, right after `empty_for_disconnect`, so it holds by convention. Finding 1 shows that "empty" was
  incomplete.
- Fix: make it a real guard. Check workspace, docs, terminal tabs, AI sessions, folder picker and place jobs. If any is
  left, keep the fence armed (stay fenced, show an error notice) instead of disarming.

### 7. LOW: helper roots of a `/ws open` whose switch aborts are not closed
- `commands/dialog.rs:165-171` releases only on Cancel. `answer_open_workspace` (`app_workspace.rs:882-910`) also
  returns without switching when Save all meets a non-`Saved` outcome (always `Pending` for a server save) or when
  `keep_discarded` fails, and `replace_allows_switch` can refuse. Those folders stay open on the helper until the window
  closes.
- Fix: release `ws.paths()` on those early returns too.

## Verified OK (no finding)
- `-O exit` once: disconnect takes `remote_ui.link`, so a later quit's `shutdown` has no link. The test asserts
  `closes == 1`. Quit in a remote window → `shutdown` → `end_server` then one close per link.
- Master, helper and login tab after disconnect and quit: `end_server` (bounded supervisor stop + `shutdown(true)`),
  `close_now`, `close_login`. The test checks that server processes are gone. The tui evidence shows ops.log `['exit']`
  and no ssh left. m2 bounded stop has a mutation test.
- Login reopen does not leak a master: `reopen_login` refuses while a login tab exists; `hide_login` swaps out and
  `close_later`s the old hidden tab; an ended tab is closed with one notice.
- Retry only messages the window's own supervisor and only in `Failed(GaveUp|Connect)` (SEC-R17).
- close_root rider: D31 refuse (ReplaceNested / ReplaceNestedUnsaved), `remove_root`, D31 replace in the apply, and a
  `/ws open` switch or cancel. Paths still roots are filtered.
- Close question: Cancel is the default; counts name unsaved files (sanitized display path), remote terminals, local
  terminals, agents; the link's login tab is excluded. Target from the validated target only (SEC-R10).
- i18n: `[rleave]` has the same 33 keys in en and vi; vi text is complete. The 8 snapshots (q_leave / q_not_same,
  en/vi, 120x40 / 80x24) wrap cleanly in the box.
- Off-row files (`commands/remote.rs`, `place_table.rs`, `commands/dialog.rs`, `app_workspace.rs`, `place.rs`,
  `commands/terminal.rs`) are needed and small. `spawn_link_login` only starts the link's own ssh in the state folder
  (never a server-named program).

## Requested before re-review
Fix 1-4 (5-7 may go in the same pass). Add tests for: picker over not-same → Disconnect; disconnect → local git repo;
connect → disconnect → connect (git, watcher, explorer on the new link). Rerun the related set and remote_guard.

## Round 1

Commit 03a4eb3 ("Reset to a fresh local window on disconnect and refuse while anything is still open").

### Verdict: APPROVED

Counts: open HIGH 0, MEDIUM 0, LOW 0; 1 INFO (not blocking).

### Checks run
- `git merge-tree --write-tree master HEAD`: clean. Master moved to db2c6f4 since the merge base (895839f), so merge master again before the final merge.
- `run-heavy.sh cargo test -p vr-ide --lib -- remote_lifecycle session remote_connect place` (CARGO_TARGET_DIR=<wt>/target-rev): `test result: ok. 292 passed; 0 failed`.
- `run-heavy.sh cargo test -p vr-ide --test remote_guard`: `test result: ok. 7 passed; 0 failed`.
- target-rev deleted; worktree clean.

### Findings re-checked
1. HIGH, server picker survives disconnect: **fixed**. `ask_not_same` (`remote/lifecycle.rs:363-370`) takes the picker before it asks, and drops a pending AI add. `become_local` (`place.rs`) also closes the dialog, palette, folder picker and explorer menu before it disarms the fence. Test `remote_lifecycle_not_same_over_a_server_picker_closes_it_and_nothing_local_follows` (remote_lifecycle_tests.rs:1402).
2. HIGH, `git.server` kept: **fixed**. `git::reset_place` shuts the old state down, puts in a fresh `GitState` (server binding and `no_git_noticed` gone, settings-like fields carried over) and restarts it when started. The test checks the local repo branch and the git binding after the second connect (`ptr_eq` with the new fs) (:1443).
3. MEDIUM, place watcher: **fixed**. `place_watcher = None` and `explorer.watched` cleared. The second connect's server change reloads the tab through the new watch set (same test).
4. MEDIUM, explorer fs: **fixed**. `explorer::attach` runs inside `become_local`, giving a fresh LocalFs with its caches cleared. After the second connect the explorer lists through the new link (same test).
5. LOW, `counts` underflow: **fixed**. Tabs are classified in one pass, with no subtraction.
6. LOW, `debug_assert` only: **fixed**. A runtime guard (`place_leftovers`: folders, tabs, terminals, AI sessions, place or ws jobs) refuses with a notice and keeps the fence armed. Test at :1430. The i18n keys (`not_empty`, `left_*`) are in both en and vi.
7. LOW, `/ws open` aborts: **fixed**. `release_roots(ws.paths())` runs on every early return of `open_workspace`, `open_workspace_closing_sessions` and `answer_open_workspace`.

### Disconnect paths re-tried (place-bound state after the reset)
- `remote::reset` gives a fresh `RemoteUi` with the same backend; the recent list is read again; events, handover, login_tab, link, life and leaving are gone. The login tabs were closed by `remote::disconnect` before that.
- Place jobs are recreated with `Default` and `ws_job` is None. Docs, views, syntax, undo, terminals and AI sessions are removed synchronously (`close_doc`, `take_tab`, `sessions.remove`). Search and the file index are rebuilt for empty roots. The recent lists never held server paths. The session snapshot is local and empty after the reset.
- Nothing else was found that holds a server path or a Remote handle past the reset: TerminalPanel and AiPanel hold only startup or state-folder paths.

### INFO (not blocking)
- I1: `disconnect_now` ends the link (`remote::disconnect`) before `become_local` runs its guard. If the guard ever refused, the window would stay fenced with a dead link (fail-closed, quit still works). Today the guard is unreachable after `empty_for_disconnect`, because every leftover it checks is removed synchronously. It is fine as defence in depth; a later change could run `place_leftovers` before ending the link.

## QC fix

Commit 9ee538c (config_kind in a remote window, the place-audit rule, the flake fix). Read-only review of the code. Tests were not rerun here; QC_PASS and the strace rerun come from QC.

### Verdict: APPROVED

Counts: HIGH 0, MEDIUM 0, LOW 0; 2 INFO.

1. **Local windows are unchanged.** The new branch in `config_reload.rs` `config_kind` runs only when `self.is_remote()` and returns before the old code. A local window still runs `identity(p)` (canonicalize, or canonicalize of the parent) exactly as before, so a symlink to a config file is still detected. The new test checks this at its end (`local.is_config_file(&link)`). In a remote window only the local config path is canonicalized (`identity(&c)`, short-circuited after `c == p`); the tab or server path is compared as given and never resolved. The local watcher keys a symlinked config by its real path, and that path still matches.
2. **The place-audit rule is sound for its scope.** It finds the function, cuts it at the first method-indent `}` (inner blocks close at 8 spaces, so the cut is right) and asserts that the guard text comes before the first disk-call token. A false hit (for example `vr_fs::` matching `fs::`) only makes it fail-closed. It is a text check: it proves the guard comes first, not that the guard returns, and it covers only the rows listed (config_kind today).
3. **The flake fix does not weaken the test.** `drive` only adds one more `tick` after the state settles, so more events are applied, never fewer. The LoginNeeded assert became `settle(...)`, which still requires the exact notice and panics after 10 s (`remote_lifecycle_tests.rs:108-123`). Only the timing changed. The other failure cases keep their direct asserts.

### INFO
- I2: the audit rule is a lexical before/after check of one listed function. New LOCAL_STATE helpers that take workspace paths need a row, and the rule's doc comment already says so.
- I3: in a remote window, a server path whose text equals the local config path is still taken for the config file. The effect: no unwatch on close, and a server event reloads vr-ide's own local config. Nothing server-named is read on this disk, so this is harmless.
