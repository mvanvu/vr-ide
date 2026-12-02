# Review R28d: remote connect wiring

Verdict: **CHANGES_REQUESTED** (1 major, 3 minor)

Scope: worktree `.claude/worktrees/r28d`, uncommitted diff against bd15311 plus 2 untracked files. Ran `cargo test -p vr-ide --lib -- remote_connect` in the worktree: 40 passed, 0 failed.

## Findings

1. **[major] crates/vr-ide/src/session.rs:827 (with event_loop.rs:160-164, remote/mod.rs open_login): the connect's login tab is saved in the session and comes back as a local shell**
   Scenario: during `Stage::Login` the login tab is a normal entry in `app.terminal.tabs` (`ssh: None`, `remote: false`, only `connect_login` is set). `session::snapshot` skips only `tab.ssh.is_some() || tab.is_remote()`, so the periodic save (`session::tick`) and `save_on_quit` record it. `save_on_quit` runs before the new `remote::shutdown`, so quitting during the login is enough. The folder saved is `/proc/<ssh pid>/cwd`, which is vr-ide's state folder (`cwd: req.state_dir`, connect.rs:101). On the next start a local shell tab opens in `~/.local/state/vr-ide`. Nobody asked for it, and it sits in the folder that holds the accounts.
   Fix: in `snapshot`, skip `tab.connect_login.is_some()` along with ssh and remote tabs. Add a test: start a connect, save while in Login, and assert that `terminal.folders` does not contain the login tab.

2. **[minor] crates/vr-ide/src/remote/mod.rs:687: if `become_remote` fails, `switch_workspace` still installs the server paths in the local window, and the user is not told**
   Scenario: `take_place` returns `()`. In the `Err(_)` branch it closes the master and the login, and then `switch_workspace` (app_workspace.rs:912-913) sets `self.workspace = ws` with server paths in a local window. That is local path confusion, with no notice. This cannot happen today: the connect is refused in a remote window and `RemoteFs` always reports itself as remote. It is a defensive gap for later callers (R28e, R29).
   Fix: return `bool` (or `Result`) from `take_place`. On failure, `switch_workspace` returns before replacing the workspace and shows `rconnect.open_failed`. Or check `!app.is_remote()` in `poll_handover` before calling `open_workspace`.

3. **[minor] crates/vr-ide/src/remote/mod.rs:651-712 (`shutdown` -> `end_handover`, `close_login`): masters and logins are closed on detached threads while the process is exiting**
   Scenario: the window closes during Picking, Opening or Switching, or during the Login stage. `backend.close(&link)` runs in `std::thread::spawn`, and the login tab goes through `close_later`/`drop_later`, which is also a detached thread. Neither is reaped by `terminal::shutdown`. The process can exit before those threads run. ssh still gets SIGHUP when the PTY master closes, so the processes end. The `cm/<window>` control folder that `close` removes may be left behind (uncertain: I have not checked whether the next start cleans it).
   Fix: in `shutdown`, call `backend.close` synchronously (it is bounded), and put a visible or hidden login tab back into `app.terminal.tabs` so `terminal::shutdown` reaps it, as the established-window path already does.

4. **[minor] crates/vr-ide/src/remote/mod.rs:612: the folder-opening worker vanishing shows `?` as the error**
   Scenario: the open thread panics, so `Disconnected` is turned into `open_failed` with `error = "?"`. The user sees "could not open the folder (?)" in both languages.
   Fix: use a catalog text, for example the `rconnect.err_master_gone` key or a new `rconnect.err_worker` key in en and vi.

## Answers to the brief

- **The `vr_remote::fs as remote_fs` alias**: acceptable. `remote/mod.rs` has no local-disk call: a grep finds no `std::fs`, `File::`, `metadata`, `canonicalize` or `exists`. The only use is `RemoteFs`, and all I/O goes through the helper. The audit's `fs::` pattern is a plain substring match, so `vr_remote::fs::RemoteFs` gave a false hit. The alias does not hide a real call. It does set a pattern that could hide `use std::fs as x` in the future. Follow-up for the leader, not a finding against R28d: make `place_audit` ignore the `vr_remote::fs` path explicitly, or catch `as` aliases of `std::fs`.
- **ctrl+f1 (USER-5)**: bound in `[global]` only. With a terminal or AI session focused, the key goes to the program (D8), the same as `shift+f1`. `f1` then `/remote` works from those focuses. The legacy bytes `ESC[1;5P` are tested. Docs row is present.
- **D104 case 2 (refusing uid 0)**: enough at task level. The helper's rule is a pure function with a unit test (`vr-server/tests/conn.rs:634-657`: root without allow is `Refusal::Root`, with allow it is Ok). The client side (RootRefused, the question with Cancel as the default, retry with allow_root) is covered by the fake tests. The only part not run is the real helper starting as uid 0 on a real host. Keep it `unverified` for sign-off on a host that can run as root.
- **Hunt items checked, no defect found**: the target is checked by `Target::parse`, `Line::parse` and `InstallDir::parse` in `Connect::start` before any argv is built, including recent `#n` rows read from the file. The recent list is only read on load and written by R28c's `record_recent` (unchanged). Server paths are never resolved locally: `Workspace::single`/`add_checked`, the picker's home and typed path are lexical, and `remember_workspace` skips remote windows. Esc during Planning, in the picker, on the sessions or unsaved question, and a login that ended all close the master. When the popup is modal, keys, mouse and paste are caught before the dialog, the picker and the terminal. `config_reload` applies `[remote]` only when load gave no warnings, and an invalid install_dir refuses the whole reload. The en and vi key sets are identical (41 keys each). The four R28c snapshots changed only in width, and the new server-picker snapshot shows the server's home as `~`.

## Rule check R28d
| Rule | Result | Note |
|---|---|---|
| BASE (tests, red proof, guard, notes) | pass | red.log 4 mutations -> 4 failures; guard.log exit 0; the remote_connect run reproduced (40 ok) |
| BASE-16 reuse | pass | the picker, `push_tab`, `open_workspace` and the recent list are reused |
| REAL | pass | real renderer snapshots; e2e against a real sshd (e2e1/e2e2.log) |
| EASE | pass | Esc ends every stage; the popup width is fixed; the bad-target message stays in the palette |
| AC-R1 | pass | palette, `/remote`, `#n` and the key are each tested |
| AC-R2 | fail | the login is visible and kept out of view, but it leaks into the session save (finding 1) |
| AC-R20 | pass | remote-recent 0600; no local recent entry (unit + e2e) |
| SEC-R1 | pass | install_dir checked again in `Connect::start`; reload refuses a bad value |
| SEC-R8 | pass | place_table rows; refusal in a remote window; no new local fs call (see the alias answer) |
| SEC-R10 | pass | `error_text` and errors from browse and open are sanitized |
| USER-5 | pass | ctrl+f1 global, KEYSET_V2, docs |
| D102 | pass | every ConnectError has a catalog text; test covers all variants |
| D104 | n-o (case 2) | case 1 pass (e2e2.log); case 2 covered by the helper unit test and the fake tests, real run left for sign-off |

## Files read
- crates/vr-ide/src/remote/mod.rs, remote/connect.rs, ui/remote_view.rs: read
- crates/vr-ide/src/app.rs, app_workspace.rs, folder_picker.rs, place.rs, place_table.rs, config_reload.rs, event_loop.rs: read
- crates/vr-ide/src/commands/remote.rs, commands/slash.rs, commands/terminal.rs, commands/explorer.rs: read
- crates/vr-ide/src/i18n/en.toml, vi.toml: read (key sets compared)
- crates/vr-config/defaults/keymap.toml, docs/keymap.md, crates/vr-ide/src/app_tests.rs, slash_tests.rs, lib.rs: read
- crates/vr-ide/src/remote_connect_wiring_tests.rs: read (test list and the parts the brief names)
- crates/vr-ide/src/remote_connect_tests.rs: skimmed (Fake changes only)
- snapshots (5): read
- docs/commands.md: skipped (docs prose; the keymap row was checked)
- Followed: session.rs snapshot, place_audit_tests.rs PATTERNS, vr-server check_ids tests, vr-remote fs::open_root deadline

## Round 1

Verdict: **APPROVED**. All 4 findings are fixed and the place_audit change is narrow and correct. Nothing new found.

Scope: `git diff master...HEAD` on r28d-task (d4b8b21 plus the merge 3420c8a); I read only the fix areas. Ran `cargo test -p vr-ide --lib -- remote_connect place_audit session` on the merged tree: 135 passed, 0 failed.

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | major: login tab saved in the session | fixed | session.rs snapshot skips `tab.connect_login.is_some()`. Both the periodic save and save_on_quit call snapshot. New test `..._the_login_tab_is_not_saved_in_the_session` |
| 2 | minor: a failed become_remote installs server paths locally | fixed | `take_place` returns `bool` (remote/mod.rs:671). `switch_workspace` returns before `self.workspace = ws`; the master and login close; one notice `open_failed` + `rconnect.err_place` (en and vi, inside `[rconnect]`, so no clash with the other `err_place` key at line 80). Test added |
| 3 | minor: closes on detached threads at exit | fixed | `shutdown` (mod.rs:725) collects the connect link through `take_link` (so `finish` closes nothing twice), the handover link and the window link, and closes each with `close_now` (at most 2 s each). Shown and hidden login tabs stay in or go back to the panel, so `terminal::shutdown` reaps them. The test asserts closes==1 when shutdown returns |
| 4 | minor: `?` error text | fixed | `rconnect.err_worker` in en and vi (mod.rs:611) |
| — | place_audit allow-list | ok | `has()` ignores `fs::` only directly after `vr_remote::`. That is narrower than the alias, which is now gone (`use vr_remote::fs::RemoteFs;`). `std::fs` and plain `fs::` are still caught. The scanner test covers the new line |

Notes, not findings:
- When `take_place` returns false, docs and sessions have already been closed by the switch the user agreed to, and the window keeps its old local roots. That is acceptable: the path cannot be reached from the UI.
- An established remote window can delay exit by up to 2 s per link (at most 3 links) if `-O exit` hangs. This is bounded and documented.

Rule check changes from the first review: AC-R2 is now pass. D104 case 2 stays n-o, waiting for sign-off on a host that can run as root.
