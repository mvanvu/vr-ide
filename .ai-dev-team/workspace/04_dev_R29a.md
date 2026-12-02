# R29a — remote status/lifecycle part 1

## Progress
- start: notes file created; reading spec/plan/notes.
- step 2: read done; code written (connect.rs connector hook + reconnect opts, remote/mod.rs life/busy/shutdown, lifecycle.rs, status_bar.rs segment + remote flags, app.rs title + after_disk_check catalog, file.rs prompt_deleted remote wording, i18n [rlife]). Next: compile.
- step 3: tests written (remote_lifecycle_tests.rs 14 tests); first run started.
- step 4: related run 336 passed, 1 failed (place_audit orch/store.rs baseline, not this task); red proof 11 targeted FAILED, restored (cmp). Building binary for real --tui check (fake-ssh + real helper, temp HOME/state).
- step 5: real --tui check passed in en/vi 120x40 + 80x24 (connected, reconnecting (1), back, login needed; title [SSH: bob@fakehost]; quit leaves nothing). Link notices now replace each other. rustfmt on own files; guard next.
- step 6: guard green; final verify 24 passed; target-r29a deleted; nothing left running. Hand-back DONE, no staging/commits.

Worktree .claude/worktrees/r29a (branch team/r29a, base team/r28e e3e4d4c). Side fe. Mode implement.

## AC mapping (the row's AC-R10/11/12 were a guess)
Real ACs in 01_spec-remote.md and 02_plan-remote.md: AC-R5 (title `vr-ide — [SSH: host] <folder>`, status `SSH: host`), the spec's "Status row segment" states (connected, stalled, disconnected/reconnecting (n), login needed, failed) and AC-R13 (status during a drop), AC-R14 (one notice lists the changed files, open files re-checked), the spec's root edge case (`SSH: root@host`), AC-R8 (the deleted-file question, worded for the server), SEC-R10/SEC-R21 (title and status from the validated target, never the helper's host), SEC-R17 (the supervisor re-runs only the user's connect). Not built here, left for R29b: the Retry action of "failed", the login tab opened again on LoginNeeded, the "not the same server/folder" dialog (shown as a notice for now), disconnect, the close question, the session [remote] section, close_root.

## Files changed
- crates/vr-ide/src/remote/lifecycle.rs: `Life` (event receiver, supervisor, notice state); `attach` (subscribes, starts `Supervisor` with the backend's connector and `SystemClock`); `tick` (events → notices; `FilesChanged` → `place_jobs::files_changed`; each link-state notice replaces the earlier ones); `fail_text`; `shown_target` (`root@host` when uid 0 and the target names no user); `title_tag`; `segment`/`segment_for` (3 text tiers + tone per state); `deleted_wording`, `kept_notice`.
- crates/vr-ide/src/ui/status_bar.rs: remote segment at the left edge for every focus (longest tier that fits half the bar; warning/error tone); `[changed on server]` / `[deleted on server]` flags in a remote window.
- crates/vr-ide/src/app.rs: `title()` with the `[SSH: target]` tag; `after_disk_check` notices from the catalog (local English text unchanged, remote names the target).
- crates/vr-ide/src/commands/file.rs (not on the row; the R23 rider needs it): `prompt_deleted` uses the remote wording in a remote window.
- crates/vr-ide/src/remote/connect.rs (not on the row): `Backend::connector` (default `None`; `SshBackend` → `SshConnector` with the same endpoint, master and options), `Connected.reconnect` (the connect's `ConnectOptions`), `Connect::options()`.
- crates/vr-ide/src/remote/mod.rs (not on the row): `RemoteUi.life`; `tick` calls `lifecycle::tick`; `take_place` starts the lifecycle; `busy` counts place jobs (R23 rider); `shutdown` stops the supervisor first.
- crates/vr-ide/src/i18n/{en,vi}.toml: new section `[rlife]` (36 keys each), placed after [rconnect].
- crates/vr-ide/src/lib.rs: `mod remote_lifecycle_tests`.
- NEW crates/vr-ide/src/remote_lifecycle_tests.rs (15 tests) + 8 snapshots `vr_ide__remote_lifecycle_tests__remote_lifecycle_{connected,reconnecting}_{en,vi}_{120x40,80x24}.snap`.

## New states
| State | Shown | Keys / exit |
|---|---|---|
| Connected | ` SSH: bob@h ` (root: `SSH: root@h`) | — |
| Stalled | `SSH: bob@h — not responding` (warning) + notice "connection to bob@h lost…" | supervisor |
| Reconnecting n | `SSH: bob@h — disconnected, reconnecting (n)` → `SSH: reconnecting (n)` → `SSH (n)` | supervisor |
| LoginNeeded | `SSH: bob@h — login needed` + notice | R29b opens the login tab |
| Failed | `SSH: bob@h — failed` (error) + notice with the reason | Retry is R29b |
| Closed | `SSH: bob@h — closed` | — |
| Deleted on server, modified tab | question "File Deleted on bob@h", default Keep; flag `[deleted on server]` | Save / Close / Keep (Esc) |
Esc dismisses notices as before; a remote window without a validated target (tests only) shows no segment and the title tag `[SSH]`.

## Evidence (trimmed real output)
- `cargo test -p vr-ide --lib -- remote_lifecycle status_bar` → `test result: ok. 24 passed; 0 failed` (15 remote_lifecycle + 9 status_bar). Each link state is driven for real (testkit kill, vr-remote Supervisor with test connectors/clocks): 7 states counted in `remote_lifecycle_status_row_shows_every_link_state`.
- Related `-- remote_lifecycle status_bar remote_connect remote_file remote_terminal remote_explorer i18n place_audit place title disk deleted external_change` → `336 passed; 1 failed`. The failure is `place_audit_no_file_rises_above_its_baseline`, and it lists only orch/store.rs. That file is not touched here; R28e saw the same.
- Red proof (BASE-51): mutations made `segment`, `tick`, `deleted_wording` and `title_tag` return early, and dropped place jobs from `busy` → `11 failed`. The 4 that passed test only catalog/text functions. Restored, cmp "restored".
- Snapshots recorded once (INSTA_UPDATE=always, 8 files), checked by eye: `" SSH: root@h — mất kết nối, đang kết nối lại (1)  ĐỌC main.rs · Dòng 1, Cột 1 · LF · UTF-8"`.
- Real --tui (qa-artifacts/R29a/: setup.sh, tui_r29a.py, tui-{en,vi}-{120x40,80x24}/ + .log): the real binary is built with `VR_SERVER_MANIFEST=<main>/dist/server/manifest.toml`, with the real helper beside it, and vr-remote's tests/bin/fake-ssh as `ssh`. That runs the remote side locally: no network, no ~/.ssh, temp HOME/state under /tmp/r29a-tui (removed). Flow: ctrl+f1 → bob@fakehost → picker → ctrl+o → remote window → helper killed by pid → reconnect → master file removed + helper killed → login needed → ctrl+q. en 120x40 log:
  title: vr-ide — [SSH: bob@fakehost] /tmp/r29a-tui/home/proj
   SSH: bob@fakehost  /tmp/r29a-tui/home/proj
   SSH: bob@fakehost — disconnected, reconnecting (1)  /tmp/r29a-tui/home/proj
   SSH: bob@fakehost  /tmp/r29a-tui/home/proj
   SSH: bob@fakehost — login needed  /tmp/r29a-tui/home/proj
  alive after ctrl+q: False
  80x24 shows `SSH: reconnecting (1)`; vi shows `mất kết nối, đang kết nối lại (1)` / `cần đăng nhập`. After quit, `ps | grep r29a-tui` → nothing.
  Found and fixed on the way: stale "lost" warnings stayed behind "reconnected". Each link notice now replaces the window's earlier ones (tests assert this).
  Note: one discarded vi run typed the folder before the picker had loaded, so it opened the account's real home read-only as the server folder (only a listing, nothing written). The driver now waits for the vi picker title, and the rerun is the one kept.
- Guard via run-heavy `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile ... in 16.02s`, exit 0.

## Deviations
- Files outside the row: remote/connect.rs, remote/mod.rs, commands/file.rs, lib.rs (reasons above). Without a supervisor started for the window, no state after Stalled and no FilesChanged could ever happen, so "supervisor events → notices" needed the start.
- The title keeps the workspace label (full path), as in a local window; the spec's `<folder>` is that label.
- app.rs: besides the title, `after_disk_check`'s notices (the rider names it).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| reconnect | vr-remote Supervisor / SshConnector | reused, started per window |
| changed-files notice + re-check | place_jobs::files_changed | reused, wired to FilesChanged |
| connect error texts | remote::connect::error_text | reused for Failed(Connect) |
| test helper world | remote_connect_wiring_tests world/run_until/pick | reused |
| tui driver | qa-artifacts/R28e-qc screen_head.py | adapted (title capture, no sshd) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| REAL | pass | real states via testkit + Supervisor; real --tui with the real helper, 4 configs |
| EASE | pass | segment shrinks in 3 tiers and keeps the file name (60/30 cols test); one current link notice; deleted question defaults to Keep |
| AC-R5 (title, status) | pass | title tests, connect-flow test, tui title |
| AC-R13 (status states) | pass | 7 states test + tui reconnecting/login needed |
| AC-R14 (changed files) | pass | drop/reconnect test: a.txt reloaded, b.txt marked, one notice |
| AC-R8 wording (deleted on server) | pass | dialog test + status flag |
| SEC-R8 | pass | no local fs/process call added; place_audit only the pre-existing orch/store.rs line |
| SEC-R10 / SEC-R21 | pass | title/status from the validated target; helper host "evil-host" never shown (asserted) |
| SEC-R17 | pass | supervisor only via the connect's own connector/options |
| USER-2 | pass | code/comments/catalog in English, vi catalog filled |
| USER-8 | pass | CARGO_TARGET_DIR=target-r29a, deleted |
| BASE-3/51 | pass | red proof 11 failed, restored |
| BASE-10/25 | pass | related set, guard exit 0 |
| BASE-14/15/COST-9 | pass | background runs; helper killed by its recorded pid only; nothing left running |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | progress lines |
| BASE-38 | pass | rustfmt only on my files |
| COST-15 | pass | snapshots recorded once |
Counts: pass 18, n-a 0.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
