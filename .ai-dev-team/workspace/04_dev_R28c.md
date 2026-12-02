# R28c Remote connect core (no app wiring)
Worktree: .claude/worktrees/r28c (branch r28c-task, base 65e45af). Side fe.

## Progress
- start: notes created; reading R28a notes and inputs.
- code: remote_recent.rs, connect.rs, mod.rs, remote_view.rs written. i18n fragment at qa-artifacts/R28c/i18n-keys.toml; TEMPORARILY appended to en/vi.toml for testing (originals in qa-artifacts/R28c/*.toml.orig, restore before hand-back).
- tests: remote_connect_tests.rs written (22 tests), mod registered in lib.rs (one line). First run started.
- related run: `cargo test -p vr-ide remote_connect` → 23 passed (qa-artifacts/R28c/run2.log); 7 new snapshots generated once after the code was final (pending-step indent fix before).
- red proof (BASE-51): copies in qa-artifacts/R28c/{connect,remote_recent}.rs.orig; 3 mutations (install-dir check → unwrap_or_default; details sanitize → raw; recent unsafe-char check removed) → exactly 3 tests failed (red.log); restored with cp, cmp → "restored".
- place_audit 11 passed, no new MARKED; i18n 30 passed (with the fragment applied). Whole vr-ide + guard running via run-heavy (background).
- whole vr-ide (run-heavy, fragment applied): 1564 passed, 0 failed, 7 ignored (+ 3/4/7/4 in the other targets), exit 0 (qa-artifacts/R28c/full.log).
- guard exactly `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy: `Finished dev profile ... in 1m 07s`, guard exit 0 (guard.log).
- catalogs restored from qa-artifacts/R28c/*.toml.orig, cmp → identical. Bare branch (no fragment): `i18n_tests::every_key_a_call_site_names_has_an_english_entry` FAILS and 7 remote_connect snapshots would show keys → **the fragment must be merged together with this branch** (i18n-bare.log).
- hand-back: DONE. Nothing running. No staging/commits.

## Files changed (git -C .claude/worktrees/r28c diff 65e45af)
- crates/vr-ide/src/remote/connect.rs — `Backend` trait (plan / login / master_alive / connect / close), `SshBackend` (vr-remote find_ssh, user_config, ControlMaster::plan/check/close, install::connect), `Link`, `PlanRequest`, `HelperSource::from_env` (AC-R21: exe dir + `$XDG_CACHE_HOME`/`~/.cache`, `download` = remote.helper_download), `Request{target, folders, install_dir, helper, state_dir, runtime_dir, path_env, env_remove}` + `Request::from_env`, `StartError`, `Event::{OpenLogin, HideLogin, CloseLogin, Connected(Box<Connected{target, link, remote, folders, root}>)}`, `Stage::{Planning, Login, Progress, Cancelling, Root(RefCell<ConfirmDialog>), Failed{message, details, open}}`, `Connect` stage machine (workers over mpsc; master watch every 300 ms; Esc during install → Cancelling, master closed only after the install returned; RootRefused → root question with Cancel selected; AuthNeeded/MasterGone → login once more, then Failed; every exit closes the master on a worker), `clean_details` (newest 200 lines, safe_text::sanitize).
- crates/vr-ide/src/remote/mod.rs — `RemoteUi{connect, backend, events, recent_file, recent}` (manual Default/Debug), `load_recent`, `record_recent`, `start(app, Request)`, `tick` (forward-agent notice once), `take_events`, `login_exited`, `abort`, `busy`, `modal`, `handle_key/handle_mouse/handle_paste` (modal swallow), `host_rows(app, config_hosts, typed)` + `HostRow/HostPick` (AC-R1).
- crates/vr-ide/src/ui/remote_view.rs — progress popup (all states), details with tail-keeping on short screens, root question via the shared DialogWidget (button areas kept for the mouse).
- crates/vr-ide/src/ssh/remote_recent.rs — `Entry{host, folders}`, `load`, `record` (0600/0700, atomic rename, ≤20 entries, ≤32 folders, ≤64 KiB, foreign/group-writable/link files ignored, target re-validated, folders absolute/no `..`/no control or BIDI chars).
- crates/vr-ide/src/remote_connect_tests.rs (23 tests, Fake backend) + 7 snapshots `src/snapshots/vr_ide__remote_connect_tests__*.snap`.
- crates/vr-ide/src/lib.rs — one line `mod remote_connect_tests` (needed to compile the tests; lib.rs is otherwise R28d's).

## i18n keys (fragment: .ai-dev-team/workspace/qa-artifacts/R28c/i18n-keys.toml; append-ready parts en-part.toml / vi-part.toml)
New section `[rconnect]`: title, planning, checking, downloading, copying, starting, keys_progress, cancelling, details, keys_failed, keys_failed_plain, keys_details, root_title, root_message, root_yes, login_label, login_failed, cancelled, busy, bad_install_dir, forward_agent, no_hosts. Reused: ssh.err_not_valid, ssh.row_connect, ssh.row_recent, ssh.row_config, dialog.cancel.
Merge: append en-part.toml to crates/vr-ide/src/i18n/en.toml and vi-part.toml to vi.toml (pure append, new section). Not adding `rconnect.already` ("Already connected to …") — R28d's command uses it, so R28d adds it with its call site (an unused key fails `every_english_entry_is_used`).

## Contract for R28d (wiring)
- `remote::start(app, Request::from_env(target, folders, &settings.remote.install_dir, settings.remote.helper_download, vr_config::state_dir()))` on the host-list pick; `RemoteUi::load_recent(state_dir)` at load.
- After `App::tick` drain `remote::take_events(app)`: OpenLogin → spawn the tab (label, program, args, cwd, PATH, env_remove) and call `remote::login_exited(app)` when its process ends; HideLogin → take the tab out of view, keep it alive; CloseLogin → close it; Connected → folder picker on `remote.info().home` (or open `folders`), switch the window, `record_recent(target, folders)`; Esc in the picker / Cancel of the unsaved question → `backend.close(&link)` + close the login tab.
- Route keys/mouse/paste through `remote::handle_key/handle_mouse/handle_paste` before the window when `remote::modal(app)`; call `remote::abort(app)` on window close.

## Deviations / notes
- Failure messages are vr-remote's fixed English `Display` texts (sanitized), not catalog keys: translating all ConnectError variants is out of this task's file scope (vr-remote). Popup chrome is translated.
- The SshBackend is not exercised against the fake-ssh shim in this task (it is a thin pass-through to vr-remote functions covered by R14's tests); R28d's wiring tests or QC can add a shim test.
- Keys: none bound (USER-5; R28d binds).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| ssh argv, master, install | R28a notes, vr-remote ssh::{argv,control,install} | reused (SshBackend delegates) |
| target validation / words | ssh::Target, ssh::args::Line | reused |
| private atomic list file | ssh/recent.rs, recovery::create_private_{dir,file} | same pattern, helpers reused |
| popup / confirm | ui/dialog.rs DialogWidget, wrap | reused |
| screen-safe text | ui/safe_text::sanitize, is_unsafe_char | reused |
| VR_IDE_* withheld env | ai::spawn::internal_vars | reused |
| in-process helper for tests | vr_remote::testkit::remote_with_info | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (TDD/red proof, BASE-3/51) | pass | red.log: 3 mutations → 3 target tests failed; restored, cmp "restored" |
| BASE-10 related tests + guards | pass | remote_connect 23 passed; place_audit 11 passed; i18n 30 passed (fragment applied) |
| BASE-14/15/COST-9 | pass | long runs in background tasks, ended turn; nothing killed; nothing left running |
| BASE-16 reuse | pass | Reuse table |
| BASE-19 notes | pass | progress lines above |
| BASE-25 guard exact | pass | guard.log exit 0 |
| BASE-38 formatters own files | pass | rustfmt on the 5 files only |
| BASE-54 / COST-13 scratch | pass | qa-artifacts/R28c and worktree target only |
| COST-15 snapshots once | pass | generated after code final (progress ones regenerated once after the indent fix, before any review) |
| REAL | pass | snapshots show real render: progress, cancelling, starting, planning, failed, details, root |
| EASE | pass | Esc cancels at every popup stage; Enter toggles details; root defaults to Cancel; key hint row on every state |
| AC-R1 | pass | remote_connect_host_rows_list_recent_then_config_and_filter, _host_rows_empty_state, _a_bad_target_starts_nothing (palette wiring: R28d) |
| AC-R2 | pass | remote_connect_opens_a_visible_login_and_a_cancelled_login_leaves_the_window_unchanged (one notice, window unchanged, nothing read from the tab) |
| AC-R3 | pass | remote_connect_progress_lists_each_step_..., _an_installed_helper_shows_no_download_or_copy_row (install itself: R14) |
| AC-R4 | pass | remote_connect_an_unsupported_system_is_named_..., _details_show_only_sanitized_server_text |
| AC-R5 | pass (core part) | remote_connect_hands_the_helper_and_the_recent_folders_to_the_window, root tests; picker/switch: R28d |
| AC-R21 | pass (core part) | HelperSource carries helper_download into HelperOptions; download itself R33 |
| SEC-R1 (setting re-check) | pass | remote_connect_a_bad_install_dir_starts_nothing_and_is_not_echoed (plan count 0) |
| SEC-R10 | pass | details snapshot shows ^[ / <U+202E> / <U+2028>; assertion no raw ESC/BEL/CR |
| SEC-R17 | pass | remote_connect_loading_the_recent_list_never_connects |
| SEC-R24 | pass | master closed on cancel/fail/abort/login fail (closes spy), not on hand-over; ssh cwd = state dir |
| SEC-R27 | pass | remote_connect_recent_list_is_private_and_kept_apart_from_local_recents (0600/0700 under umask 022, only remote-recent file) + refuses_bad_entries_and_foreign_files |
| USER-2/3 | pass | layout chosen per R28a notes, terminal render snapshots |
| USER-4 | pass | no ~/.ssh or system config touched; fake backend only |
| USER-5 | n-a | no key bound (R28d) |
- DONE gate (coordinator): i18n fragment now appended in the branch (en.toml +24, vi.toml +24, new [rconnect] section). `cargo test -p vr-ide i18n` → 30 passed; `cargo test -p vr-ide remote_connect` → 23 passed; guard via run-heavy (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`) → Finished, exit 0 (qa-artifacts/R28c/{i18n-final,rc-final,guard-final}.log). The earlier "must merge with the fragment" caveat no longer applies. A4b also appends to these catalogs: the second branch to merge resolves the conflict.
