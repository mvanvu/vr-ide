# Review R28c — connect core (code + security + design QA of the popup)

Diff: `git -C .claude/worktrees/r28c show 3a2ae26` (base 65e45af). Reviewer: opus.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/remote/connect.rs | read |
| crates/vr-ide/src/remote/mod.rs | read |
| crates/vr-ide/src/ui/remote_view.rs | read |
| crates/vr-ide/src/ssh/remote_recent.rs | read |
| crates/vr-ide/src/remote_connect_tests.rs | read (fake, stage-machine, root, abort, popup tests; host/recent tests skimmed) |
| crates/vr-ide/src/lib.rs | read (one `mod` line; R28d's file, needed to compile the tests) |
| crates/vr-ide/src/i18n/en.toml, vi.toml | read (new `[rconnect]` section) |
| 7 snapshots `vr_ide__remote_connect_tests__*.snap` | read |

Followed callees: vr-remote `ControlMaster::{plan,check,close}`, `argv::login`, `install::ssh_failed`, `InstallDir::parse`; `recovery::create_private_{dir,file}`; `safe_text::sanitize`; master `vr_config::valid_install_dir` (D98).

## Findings

[minor] crates/vr-ide/src/remote/connect.rs:404-410 — Esc during Planning leaves the window's control socket folder behind
Scenario: user picks a host, presses Esc while `ssh -G` runs → `finish()` sees `link == None`, the Connect is dropped; the plan worker then finishes `ControlMaster::plan`, which created `<state>/cm/<window>/` (0700), and its `Msg::Planned` goes to a closed channel. Nobody calls `close`, so one empty folder stays per cancelled planning (no master exists, so SEC-R24 itself holds).
Fix: in the worker, `if worker_tx.send(Msg::Planned(planned)).is_err()` and the plan was `Ok`, call `worker_backend.close(&link)` (keep the link out of the moved result first). A fake-backend test: Esc at Planning, let the plan finish, `closes == 1`.

[minor] crates/vr-ide/src/ui/remote_view.rs:162-171 — the progress popup changes width while it runs
Scenario: the inner width follows the widest current row → planning 33 cells ("Reading the ssh configuration"), then 23 cells at "Checking the server", then 33 when "Downloading the helper (5 %)" appears, then +1 cell at 10 % and +1 at 100 %; the centred box shifts and redraws its border several times during one connect (compare snapshots planning_60x9, starting_60x10 and copying_60x12).
Fix: for Planning/Progress/Cancelling compute `wanted` from the widest possible label set (planning, checking, downloading and copying at `pct = 100`, starting, keys and cancelling) so the box keeps one width from start to end. Cost: a few lines plus re-recording 4 snapshots.

[minor] crates/vr-ide/src/remote/connect.rs:615 — failure messages stay English in the Vietnamese UI (declared deviation)
Scenario: `lang = vi`, a server with FreeBSD → popup shows "the remote host runs FreeBSD on amd64; …" while the frame and keys are Vietnamese. Visible, so filed for the user to decide, not as a known limit.
Options: (a) keep it (cost 0); (b) map `ConnectError` variants to `rconnect.err_*` keys in connect.rs — this file is in the task's scope, no vr-remote change needed (`Unsupported{os,arch}`, `BadInstallDir`, `NoSsh`, `Ssh{code}`, the folder-check variants with sanitized path, etc.; roughly 15–20 keys × 2 catalogs plus one test per group).

[minor] crates/vr-ide/src/remote_connect_tests.rs:446-504 — "esc stops the install before the master" does not prove the order
Scenario: a regression where `escape()` on Progress also closes the link at once (then waits) still passes: the test only asserts `closes == 1` after the connect ended. The code is right today (close only in `finish()` on `Done` in Cancelling).
Fix: right after the Esc, while the stage is `Cancelling` and before the fake sees the flag (gate `UntilCancelled` on a channel the test releases), assert `fake.closes == 0`; then release and assert `1`.

Checked and fine (no finding):
- Stage machine: every ending path (Esc at Planning/Root/Failed, login exit before the master, Cancel on root, Cancelled, abort) goes through `finish()` → `CloseLogin` if the tab is open and `close` on a worker; only `Done(Ok)` hands the link over without closing. Esc during install → `Cancelling`, keys swallowed, master closed only when the install returns. `AuthNeeded`/`MasterGone` reopen the login once (`relogged`), then `Failed`; no loop. `RootRefused` with `allow_root` already true → `Failed`, no second question.
- Root question: `selected = 1` (Cancel); Enter alone cancels (test); Esc/Cancel → `escape()`.
- No UI-thread blocking ssh call: `plan`, `master_alive`, `connect`, `close` all on spawned threads; `login()` only builds argv.
- SEC-R10: `fail()` sanitizes the message; `clean_details` sanitizes every kept line (newest 200 of vr-remote's 4 KiB tail); details snapshot shows `^[`, `^G`, `<U+202E>`, `<U+2028>`; the host list sanitizes typed text and recent folders; titles/labels use the validated target only.
- Recent list: 0600 file / 0700 dir via the shared helpers, `create_new` temp + rename (a link at the path is replaced, not followed), load refuses link/non-file/foreign owner/group-or-other writable/> 64 KiB, target re-validated and folders re-checked (absolute, no `..`, no control or BIDI/invisible chars) on read, ≤ 20 entries, own file only (no local recent write).
- Install dir: `InstallDir::parse` from vr-remote — one of the two copies D98 ties with the agreement test, not a fourth rule; value never echoed.
- No auto-connect: `load_recent` only reads; a row connects only through `start`.

## Rule check R28c
| Rule | Status | Evidence |
|---|---|---|
| BASE (TDD, red proof BASE-51) | pass | red.log: 3 mutations → 3 target tests fail; worktree clean after restore |
| BASE-10 related tests | pass | rc-final.log 23 passed; i18n-final.log 30 passed; place_audit 11 (notes) |
| BASE-16 reuse | pass | Target/Line, safe_text, DialogWidget, recovery helpers, InstallDir::parse reused |
| BASE-25 guard | pass | guard-final.log: fmt + clippy -D warnings, Finished |
| BASE-50 project tree | pass | `git status` of the worktree clean besides the commit |
| REAL | pass | 7 snapshots from the real renderer |
| EASE | pass | Esc ends every popup stage; key row on every state; root defaults to Cancel |
| AC-R1 | pass (core) | host_rows tests: typed / recent / config order, filter, bad target row, empty state |
| AC-R2 | pass | visible login argv in state dir, keys not taken during login, one notice, window unchanged |
| AC-R3 | pass (core) | step rows, download/copy only when seen; install itself R14 |
| AC-R4 | pass | unsupported system named; details only sanitized (vi text: finding 3) |
| AC-R5 | pass (core) | Connected carries link, remote, folders, root; picker/switch R28d |
| AC-R21 | pass (core) | HelperSource → HelperOptions.download |
| SEC-R1 (setting re-check) | pass | bad install dir → no plan call, not echoed |
| SEC-R10 | pass | see above; details snapshot |
| SEC-R17 | pass | loading the recent list never connects (test) |
| SEC-R24 | pass | master closed on every exit, on a worker; not on hand-over (orphan empty folder: finding 1) |
| SEC-R27 | pass | recent file private, separate from local recents (umask 022 test) |
| USER-2 / USER-3 | pass | terminal snapshots; layout per R28a notes (width jitter: finding 2) |
| USER-5 | n-o | no key bound (R28d) |

APPROVED
