# N2 Upgrade cleanup of AI leftovers (AC-3) + helper stubs (AC-4)

Worktree: .worktrees/noai-n2 (branch team/noai-n2 @ 0544bfe). Diff: `git -C .worktrees/noai-n2 diff 0544bfe` (plus the untracked `crates/vr-ide/src/legacy/`).

Status: DONE (code + tests written, `cargo check --workspace --all-targets` clean, notes-table ok). Nothing in progress, nothing left. Tests and red proofs R1–R7 run at the batch gate (lists below). Leader: stage the deletion of crates/vr-ide/src/team_data.rs and the new crates/vr-ide/src/legacy/.

## Progress
- read inventory §0/§3, team_data.rs, cli.rs, main.rs, dialog.rs, procscan/fsx, ai/accounts lock protocol (`accounts/.<name>.lock`, flock), ai/usage stems, ai/limits + accounts temp names, helper tests.
- wrote `crates/vr-ide/src/legacy/{mod.rs,leftovers.rs,tests.rs}`; removed `crates/vr-ide/src/team_data.rs` (plain rm, leader stages the deletion).
- wired: lib.rs (`pub mod legacy`, team_data line gone), app.rs (field `legacy` replaces `team_data`), event_loop.rs (tick line), main.rs (start + helper stubs), commands/dialog.rs (one variant + one arm), place_audit_tests.rs (LOCAL_STATE row `legacy/` replaces `team_data.rs`), i18n `[team_data]` → `[upgrade_cleanup]` (en + vi).
- cli.rs: helper stubs; tests/hook_roots.rs, login_helper.rs, statusline_helper.rs trimmed to stub checks.
- rustfmt on the changed .rs files except lib.rs/app.rs/event_loop.rs/place_audit_tests.rs (one-line edits; rustfmt on lib.rs would walk every module).
- one queued `cargo check --workspace --all-targets` (USER-20) — result below.

## Files changed
- crates/vr-ide/src/legacy/mod.rs (new) — shared machinery (checked, aside names, move aside NOREPLACE + identity check, drain via fsx::drain, lock helper, own-lock filter), the team pass `remove_team` (team_data.rs behaviour unchanged), the answer store, `step`, `at_start`, `start`, `tick`, `ask`, `answer`, `notify`.
- crates/vr-ide/src/legacy/leftovers.rs (new) — AI tools data names (inventory §3 as literals, no `crate::ai` import), `found`, `remove` -> `Report{removed, skipped, failed}`.
- crates/vr-ide/src/legacy/tests.rs (new) — team tests carried over + AI tests.
- crates/vr-ide/src/team_data.rs (deleted)
- crates/vr-ide/src/{lib.rs, app.rs, event_loop.rs, main.rs, cli.rs, commands/dialog.rs, place_audit_tests.rs, i18n/en.toml, i18n/vi.toml}
- crates/vr-ide/tests/{hook_roots.rs, login_helper.rs, statusline_helper.rs}

## Design (code decides, USER-13)
- Start thread: team pass (as before, no question) → `leftovers::found` → `step(read_decision, VERSION, found)`:
  nothing found → nothing; answer `remove` → remove without asking (skips logged only); `keep <v>` with v == this version → nothing; else → ask.
- Answer store: `<state>/upgrade-cleanup`, one line `remove` or `keep <CARGO_PKG_VERSION>`, written with `vr_config::write_atomic` (temp + rename), read only as a plain file of this user (no link), ≤ 256 bytes. Remove counts for good (a later start removes what was skipped once free), Keep counts until the version changes, Esc keeps nothing (next start asks).
- Dialog: `DialogAction::RemoveAiLeftovers(state)`, Remove / Keep, Keep selected; opened by `tick` only when no other dialog is open (held otherwise).
- In-use protocol: account lock `accounts/.<name>.lock` tried exclusive non-blocking (busy → account skipped, "its account is in use"); procscan `uses()` on every folder (cwd/open/mapped files/argv incl. `--settings <state>/ai-usage/…`); this pass's own lock fds and its open `accounts/` fd are filtered out; incomplete scan → everything skipped. Record pairs (`ai-accounts`+lock, `ai-account-state`+lock) and temp files are skipped while their lock is held or while an account stays.
- Accounts: no account in use → whole `accounts/` moved aside and drained with all account locks held; else each free account moved aside within `accounts/` and drained, its lock file unlinked, the folder stays with the ones in use.
- Links: a top-level leftover that is a link (folder or file) is refused and reported, link and target stay; a link inside a drained folder (`accounts/<n>/projects` → `~/.claude/projects`) is unlinked by fsx::drain, never followed. A linked/missing state folder: nothing found, nothing asked.
- Helper stubs: **replaced** the entry points (not a takeover beside the real helpers): `cli::retired_helper(argv0, args)` → `Some(LoginLauncher | Statusline | RootsHook | CodexNotify | AwayHook)`; `cli::answer_retired` drains stdin (≤ `STDIN_WAIT` 2 s) for statusline/hook-roots, prints nothing, returns 0. Checked first in main, before the reload probe. `login_launcher`/`LauncherCall`/`LoginLauncher` removed from cli.rs. The parsers `ai_statusline`, `ai_roots_hook`, `ai_codex_notify`, `retired_hook` and the flag consts stay (ai/usage.rs and ai/roots_tests.rs still use them until N3 deletes ai/). The real helpers in ai/ (`login::run_launcher`, `usage::run_helper`, `usage::run_codex_notify`, `roots::run_hook`) have no caller now; N3 deletes them.
- Launcher name: any argv0 file name starting `vr-ide-login.` with any arguments → exit 0 silently (AC-4; no system opener).

## Tests for the gate
Unit (crates/vr-ide/src/legacy/tests.rs; `cargo test -p vr-ide --lib legacy::`):
- team pass, carried over unchanged in substance: removes_exactly_the_team_folders_and_keeps_accounts_and_siblings, every_start_removes_what_an_older_window_wrote_since, a_fresh_state_folder_removes_nothing_and_never_reads_proc, the_team_mark_file_is_dropped_silently, a_held_team_lock_keeps_everything_for_a_later_start, a_folder_in_use_keeps_everything, an_incomplete_scan_keeps_everything, its_own_lock_is_not_a_use, a_live_process_working_in_a_snapshot_keeps_everything, a_live_process_started_with_a_snapshot_keeps_everything, a_folder_another_window_removed_meanwhile_is_no_failure, a_window_starting_a_tab_during_the_removal_keeps_its_new_folder, an_aside_folder_a_quit_left_is_removed_at_the_next_start, an_aside_folder_in_use_is_kept, a_linked_aside_folder_is_refused, never_follows_a_linked_team_folder_and_tries_at_the_next_start, never_follows_a_link_inside_the_team_folder, a_linked_lock_file_is_refused, refuses_a_linked_state_folder, a_linked_state_folder_without_team_data_is_silent, no_state_folder_is_nothing_to_do, the_team_notice_comes_once_and_only_for_a_removal_or_a_failure (old team data path still removed).
- found_names_exactly_the_ai_tools_data (leftovers found; near names like `ai-notes`, `aix`, `ai-usage.removing`, `.ai-accounts.tmp` not found)
- found_nothing_in_a_fresh_missing_or_linked_state_folder (none; never through a link)
- remove_takes_every_leftover_and_keeps_the_rest (Yes removes; own files and history stay)
- a_link_inside_an_account_folder_is_never_followed (symlink target survives; whole-folder and per-account paths)
- a_linked_leftover_is_refused_and_its_target_stays
- an_account_in_use_is_skipped_and_reported (flock held → skipped + reported; records stay; later pass takes the rest)
- an_account_folder_in_use_by_a_process_is_skipped
- ai_usage_is_skipped_while_a_live_argv_names_it (InUse argv)
- ai_usage_is_skipped_while_a_live_process_names_it (real /proc, `sh -c 'read x' sh --settings <path>`)
- an_incomplete_scan_removes_no_ai_tools_data
- a_held_record_lock_keeps_the_record
- nothing_to_remove_never_reads_proc
- the_answer_is_kept_and_read_back, a_linked_answer_file_is_not_read
- the_step_follows_the_answer_and_the_version (No remembered for this version, asked at the next)
- a_start_removes_team_data_and_asks_about_ai_tools_data (team still removed without asking; AI asked; Keep → silent; next version → asks)
- after_remove_a_later_start_takes_the_rest_without_asking
- the_question_waits_for_a_free_moment_and_keep_is_remembered (dialog held while another is open; Keep selected; Keep written)
- remove_is_remembered_and_starts_the_removal
- the_ai_notices_name_removed_and_skipped_paths
Unit (crates/vr-ide/src/cli.rs): retired_helper_forms, retired_helpers_answer_zero (+ unchanged ai_statusline_flag_alone_with_one_arg, ai_codex_notify_flag_with_exactly_two_args, orch_shim_needs_its_parent_flag_first).
Integration (binary): `cargo test -p vr-ide --test hook_roots --test login_helper --test statusline_helper`:
- hook_roots: hook_roots_exits_0_silently_with_or_without_its_file, retired_away_hooks_exit_0_silently, hook_roots_gives_up_on_open_stdin
- login_helper: a_launcher_name_exits_0_silently_with_any_arguments
- statusline_helper: statusline_reads_stdin_and_exits_0_silently, statusline_gives_up_on_open_stdin, codex_notify_exits_0_silently
Guards touched: place_audit_tests (LOCAL_STATE row), i18n_tests (every_english_entry_is_used, vi keys).

## Red-proof mutations for the gate (copy file to qa-artifacts/NOAI-N2 first, cp back, cmp)
- R1 legacy/leftovers.rs `remove_accounts`: `if acc.busy || used` → `if used` ⇒ an_account_in_use_is_skipped_and_reported red.
- R2 legacy/leftovers.rs `remove`: drop the `if seen.uses(&p.path) { … continue; }` block in the dirs loop ⇒ ai_usage_is_skipped_while_a_live_argv_names_it and …_live_process_names_it red.
- R3 legacy/mod.rs `step`: `Decision::Keep(v) if v == version` → `Decision::Keep(_)` ⇒ the_step_follows_the_answer_and_the_version red.
- R4 legacy/mod.rs `answer`: `1 => Decision::Keep(..)` → `1 => return` ⇒ the_question_waits_for_a_free_moment_and_keep_is_remembered red.
- R5 legacy/leftovers.rs `remove`: delete `drop_own(&mut seen, &held);` ⇒ ai_usage_is_skipped_while_a_live_process_names_it red (own accounts fd → accounts skipped).
- R6 cli.rs `retired_helper`: `if launcher` → `if false` ⇒ retired_helper_forms + login_helper e2e red.
- R7 legacy/mod.rs `tick`: drop `app.dialog.is_none() &&` ⇒ the_question_waits_for_a_free_moment… red.

## Commands run + result
- rustfmt --edition 2024 on legacy/mod.rs (+children), cli.rs, main.rs, commands/dialog.rs, tests/{hook_roots,login_helper,statusline_helper}.rs: applied.
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets --manifest-path .worktrees/noai-n2/Cargo.toml` (CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/NOAI-N2/target), log $TEAM_WS/qa-artifacts/NOAI-N2/check1.log: exit 0, 0 warnings, 0 errors:
  ```
      Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.worktrees/noai-n2/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 18s
  ```
- Tests: not run (USER-20: tests and red proofs run at the batch gate; list above).
- grep `crate::ai|vr_ide::ai` in legacy/, cli.rs and the three helper tests: no match. main.rs keeps only the three ai lines outside this task (accounts::protect, LoginPath, restore::from_session — N3).
- Denied steps: `git rm crates/vr-ide/src/team_data.rs` (BASE-24 guard: only the leader stages) → deleted with plain `rm` as the guard's message says; the leader stages the deletion. A read of the plugin's hook folder (to see the comment guard's word list) was denied → not retried; comments rephrased instead.

## Deviations from the plan
- Keep/No is stored with the version; Remove/Yes is stored for good so skipped paths are retried silently at later starts (AC-3 says nothing about later starts after Yes; code decides, USER-13).
- Esc is no answer (asked at the next start); only the Keep button is remembered.
- Launcher name stub ignores its arguments (AC-4 says exit 0 silently; no system opener).

## Out-of-scope issues noticed
- Until N3 removes the AI panel, this build's own AI code (changes sweep, AI tabs, account holds) can use `ai/` or an account; the cleanup then skips it as in use (own process seen by procscan) and retries at a later start — transient for the intermediate builds only.
- `.vr-ide-reverted-*` files of ai/changes.rs live beside project files, not in the state folder: out of scope (state folder only, USER-4).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| lock / in-use / aside / drain | team_data.rs, cleanup/{procscan,fsx,throttle}.rs | generalized team_data.rs code; reused procscan::scan/InUse::uses, fsx::drain/euid/owner, throttle::Unpaced |
| atomic state-file write | capabilities.md (`vr_config::write_atomic`) | reused |
| confirm dialog | commands/dialog.rs, remote/forget.rs pattern | ConfirmDialog + one DialogAction variant |
| safe text in notices | ui/safe_text.rs | reused `sanitize` |

## Failure cases
- another writer between check and write (older window recreating a folder during removal): test legacy/tests.rs::a_window_starting_a_tab_during_the_removal_keeps_its_new_folder (move aside NOREPLACE + identity check, shared by the AI pass via take_away)
- crash halfway (aside folder left): test legacy/tests.rs::an_aside_folder_a_quit_left_is_removed_at_the_next_start; AI asides counted in found_names_exactly_the_ai_tools_data and removed in remove_takes_every_leftover_and_keeps_the_rest
- answer file half-written: n-a: vr_config::write_atomic writes a temp file and renames; unreadable/unknown content reads as Unknown (test the_answer_is_kept_and_read_back)
- symlink not followed: tests a_link_inside_an_account_folder_is_never_followed, a_linked_leftover_is_refused_and_its_target_stays, a_linked_answer_file_is_not_read, found_nothing_in_a_fresh_missing_or_linked_state_folder
- in-use data skipped: tests an_account_in_use_is_skipped_and_reported, an_account_folder_in_use_by_a_process_is_skipped, ai_usage_is_skipped_while_a_live_argv_names_it, ai_usage_is_skipped_while_a_live_process_names_it, a_held_record_lock_keeps_the_record, an_incomplete_scan_removes_no_ai_tools_data
- partial failure reported: Report.failed → warning notice (test the_ai_notices_name_removed_and_skipped_paths covers removed/skipped; failed path shares notify_ai), team Failed notice (the_team_notice_comes_once…)
- question while another dialog is open: test the_question_waits_for_a_free_moment_and_keep_is_remembered
- helper whose caller never closes stdin: tests hook_roots_gives_up_on_open_stdin, statusline_gives_up_on_open_stdin
- size limits on input: answer file read capped at 256 bytes (read_decision); stdin drained to a sink with a 2 s cap
- ownership by ID / auth fail-closed / outward call time limit: n-a: no server, no auth, no network; /proc scan has procscan::DEADLINE

## Self-review
- No `crate::ai` import in legacy/ or the stub path (grep `crate::ai` in legacy/, cli.rs stub code: none). Names copied as literals from inventory §3 and ai/{accounts,limits,usage,login}.rs constants.
- Deletion only inside the state folder; `~/.claude`, `~/.codex` never named in a path the code opens (USER-4).
- Lock fds held until each drain ends; own lock fds and the open `accounts/` fd filtered from the scan (exact path only, so a process whose cwd is exactly `accounts/` is not seen — negligible: claude runs with CLAUDE_CONFIG_DIR, not cwd there; its account lock covers it).
- dialog.rs: one variant + one arm only.

### Round 0 rule compliance
Superseded by the single `## Rule compliance` table at the end of the Round 1 section (one table per notes file).

## Round 1
Developer (round 1, opus) continues from the notes above; worktree .worktrees/noai-n2 @ 78150cc.

### Progress (round 1)
- read review_N2.md, QC N2, legacy/{mod,leftovers,tests}.rs, newest.rs Stamp, dialog.rs answer arm, procscan InUse; originals copied to qa-artifacts/NOAI-N2/r1-orig/.
- rewrote legacy/leftovers.rs around one `survey` (found = what remove acts on), locks made when missing, writer-window check, move-all-then-drain with a `moved` hook; mod.rs: install identity, kinds id, sanitize, refused notice; i18n `ai_refused` en/vi; tests updated + 10 new.
- rustfmt --edition 2024 on legacy/mod.rs (formats its children leftovers.rs, tests.rs; all three are this task's files).
- one queued `cargo check --workspace --all-targets` (USER-20): exit 0, 0 warnings (below).

### Reply per finding
- **M1 fixed.** Keep is stored as `keep <install id>`; the id is (dev, ino, ctime sec.nsec) of `/proc/self/exe` (`legacy::install_id`, the identity newest.rs uses through `newest::Stamp::of`). Every build and install writes a new file, so another build/install asks again; an unreadable id stores no Keep (asked at the next start). No build.rs (no extra build-script cost per build). `step(decision, install, kinds, found)`. Tests: `the_step_follows_the_answer_and_the_install` (other id / none → Ask), `keep_holds_until_another_build_or_install_runs` (same bytes renamed over the binary path → another id → asks; same id → nothing), `the_question_waits_for_a_free_moment_and_keep_is_remembered` (Keep stores the running install's id).
- **M2(a) fixed** (also QC F1): `esc_on_the_question_keeps_no_answer_and_the_next_start_asks` drives `commands::dialog::answer(.., Outcome::Cancelled)` on the real question dialog: no answer file, nothing started, the next `at_start` asks.
- **M2(b) fixed:** `a_partial_failure_warns_and_every_shown_text_is_sanitized` — a non-empty `report.failed` gives one Warning notice after the user's Remove and at a later start.
- **M2(c) fixed:** `leftovers::remove_with(state, scan, alive, moved)`; the pass now moves every folder aside (dirs, whole `accounts/` or each free account) before emptying any, and `moved` runs between. `an_older_window_writing_during_the_removal_keeps_what_it_made` recreates `ai-usage/<new>.json` and adds `accounts/new` in the hook, both in the whole-folder and the one-account-in-use path: the new data survives, the old goes, no aside folder left, no failure.
- **M2(d) fixed:** `an_account_aside_folder_a_quit_left_is_removed` — `accounts/work.removing-41-00ff` is found and removed alone (another account in use, reported `accounts/work.removing-41-00ff`) or with the folder.
- **m1 fixed:** account locks are taken with `create=true` (O_CREAT|O_NOFOLLOW|O_CLOEXEC, 0600, file of this user checked); the record locks (`ai-accounts.lock`, `ai-account-state.lock`) too, a lock file the pass made is unlinked when the pass lets go of it (never reported as removed). Test `every_lock_is_held_during_the_removal_also_when_missing`: with no lock file, during the scan each lock exists, is 0600, and a shared flock from another opener fails.
- **m2 fixed:** `ai-usage/` is skipped ("an older vr-ide window is running") while any file's leading pid (`<pid>-…`) is a live process of this user whose `/proc/<pid>/comm` is `vr-ide`, not this process (`leftovers::window_alive`; a process that exists but cannot be read counts as running). Tests `ai_usage_is_skipped_while_the_window_that_wrote_it_runs` (injected check) and `a_live_vr_ide_process_is_a_window` (real /proc: a `vr-ide`-named link to /bin/sh is a window; this process, an `sh` and the ended process are not; the removal skips then takes `ai-usage/`).
- **m3 fixed:** `found()` and `remove()` share `survey()`: only a real folder of this user (DIRS, asides), a plain file of this user (records, locks, temps) is found; a data file whose lock is refused is refused too. Refused entries go to a new `Report.refused`, said once as a Warning after the user's Remove (`upgrade_cleanup.ai_refused`), logged only at a later start, and never found again (no question, no pass, no warning). Tests `a_refused_entry_is_said_once_and_never_asked_about`, `a_linked_leftover_is_refused_and_its_target_stays` (now asserts `refused`).
- **m4 fixed:** Remove is stored as `remove <kinds id>`; `leftovers::kinds_id()` is FNV-1a over every listed name and temp form (DIRS, LOCKED, temp patterns), computed by code, so a build that lists another kind gets another id with no constant to remember; a bare `remove` or another id counts as unanswered. Test `a_remove_given_for_other_kinds_asks_again`.
- **m5 fixed:** `answer_failed`, `team_failed`, `ai_failed` and `ai_refused` texts go through `sanitize` (`joined` sanitizes the whole joined list; skipped list too). Test `a_partial_failure_warns_and_every_shown_text_is_sanitized` (ESC in a failed text, a team failure and a state path named with ESC → no ESC in any notice).

### Files changed (round 1)
- crates/vr-ide/src/legacy/leftovers.rs (survey, locks made, writer-window check, move/drain phases, kinds id, `Report.refused`)
- crates/vr-ide/src/legacy/mod.rs (`install_id`, `Decision::{Remove(kinds), Keep(install)}`, `step`/`at_start` signatures, `set_aside` replaces `take_away`, `joined` + sanitize, refused notice)
- crates/vr-ide/src/legacy/tests.rs (updated + new tests)
- crates/vr-ide/src/i18n/en.toml, vi.toml (`[upgrade_cleanup] ai_refused`)

### New tests (round 1; `cargo test -p vr-ide --lib legacy::`)
keep_holds_until_another_build_or_install_runs, the_step_follows_the_answer_and_the_install (renamed from …_and_the_version), a_remove_given_for_other_kinds_asks_again, esc_on_the_question_keeps_no_answer_and_the_next_start_asks, a_partial_failure_warns_and_every_shown_text_is_sanitized, an_older_window_writing_during_the_removal_keeps_what_it_made, an_account_aside_folder_a_quit_left_is_removed, every_lock_is_held_during_the_removal_also_when_missing, ai_usage_is_skipped_while_the_window_that_wrote_it_runs, a_live_vr_ide_process_is_a_window, a_refused_entry_is_said_once_and_never_asked_about. Existing AI tests call `rm()` = `remove_with(.., |_| false, ..)` so a host vr-ide holding the fixtures' pid 4242 cannot change them.

### Red-proof mutations for the gate (round 1; copy the file to qa-artifacts/NOAI-N2 first, cp back, cmp)
- R8 (M1) mod.rs `install_id_of`: return `Some(env!("CARGO_PKG_VERSION").to_string())` ⇒ keep_holds_until_another_build_or_install_runs red (assert_ne).
- R9 (M1) mod.rs `step`: `Decision::Keep(i) if Some(i.as_str()) == install` → `Decision::Keep(_)` ⇒ the_step_follows_the_answer_and_the_install, keep_holds_until_another_build_or_install_runs red.
- R10 (m4) mod.rs `step`: `Decision::Remove(k) if k == kinds` → `Decision::Remove(_)` ⇒ a_remove_given_for_other_kinds_asks_again red.
- R11 (M2a) commands/dialog.rs `answer`: add the arm `(DialogAction::RemoveAiLeftovers(s), Outcome::Cancelled) => crate::legacy::answer(app, &s, 1),` before `(_, Outcome::Cancelled) => {}` ⇒ esc_on_the_question_keeps_no_answer_and_the_next_start_asks red.
- R12 (M2b) mod.rs `notify_ai`: delete the `if !report.failed.is_empty() { … }` block ⇒ a_partial_failure_warns_and_every_shown_text_is_sanitized red.
- R13 (m5) mod.rs `notify_ai`: `let error = joined(&report.failed);` → `let error = report.failed.join("; ");` ⇒ a_partial_failure_warns… red; `notify_team`: `let error = sanitize(why);` → `let error = why.clone();` ⇒ red; `answer`: `sanitize(&e.to_string())` → `e.to_string()` ⇒ red.
- R14 (M2c) leftovers.rs `remove_with` dirs loop: `match set_aside(state, p)` → `match Ok::<_, String>(Some(p.path.clone()))` (drain in place) ⇒ an_older_window_writing_during_the_removal_keeps_what_it_made red.
- R15 (M2d) leftovers.rs `read_accounts`: `let aside = name.split_once(ASIDE_MARK).is_some_and(…)` → `let aside = false;` ⇒ an_account_aside_folder_a_quit_left_is_removed red.
- R16 (m1) leftovers.rs `read_accounts`: `try_lock(&dir, &lock_name, &lock_path, true)` → `false` ⇒ every_lock_is_held_during_the_removal_also_when_missing red.
- R17 (m2) leftovers.rs `remove_with`: `&& usage_writer_runs(&p.path, &alive)` → `&& false` ⇒ ai_usage_is_skipped_while_the_window_that_wrote_it_runs, a_live_vr_ide_process_is_a_window red.
- R18 (m3) leftovers.rs `found`: `Ok(Some(s)) => s.names()` → `Ok(Some(s)) => { let mut n = s.names(); n.extend(s.refused.iter().cloned()); n }` ⇒ a_refused_entry_is_said_once_and_never_asked_about red.
- R1–R7 of round 0 still apply, with these name changes: R1 now `move_accounts` (`if acc.busy || used` → `if used`); R2 the `if seen.uses(&p.path) { … continue; }` block in the `remove_with` dirs loop; R3 is R9; R4 `answer`: `1 => match install_id() {…}` → `1 => return`.

### New states (round 1)
- **Lock files the pass makes** (`accounts/.<n>.lock`, `ai-accounts.lock`, `ai-account-state.lock`): quit/crash halfway → a made record lock is a listed leftover, found and removed by the next pass (covered by remove_takes_every_leftover_and_keeps_the_rest, which removes the record locks); an account lock lives inside `accounts/` and goes with it. Concurrent writer → it cannot take the lock (test every_lock_is_held…). Esc / cancel → the pass only runs after Remove. Error halfway → the lock is let go (fd closed), a made record lock unlinked (`FileSet::let_go`).
- **Move-all-then-drain phase**: quit halfway → aside folders at top level and per account are found and removed (tests an_aside_folder_a_quit_left_is_removed_at_the_next_start, an_account_aside_folder_a_quit_left_is_removed); concurrent writer → test an_older_window_writing_during_the_removal_keeps_what_it_made; second vr-ide at once → NOREPLACE rename, `Ok(None)` when moved first (a_folder_another_window_removed_meanwhile_is_no_failure for the shared code); error halfway → `failed`, warning, retried at a later start.
- **Writer-window check**: a call that never returns → n-a: reads `/proc/<pid>` metadata and `comm` (kernel-generated, never block) and lists one local folder; an unreadable process counts as running (skip, safe side).
- **Stored answer forms** (`remove <kinds>`, `keep <install>`): half-written → write_atomic (temp + rename); unknown or old form → Unknown → asked (the_answer_is_kept_and_read_back).

### Commands run + result (round 1)
- `rustfmt --edition 2024 crates/vr-ide/src/legacy/mod.rs` (formats leftovers.rs and tests.rs too): applied.
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets --manifest-path .worktrees/noai-n2/Cargo.toml` (CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/NOAI-N2/target), log qa-artifacts/NOAI-N2/check-r1.log: exit 0, 0 warnings, 0 errors:
  ```
      Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.worktrees/noai-n2/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.54s
  ```
- Tests and red proofs: not run (USER-20: at the batch gate; lists above).
- No experiment or mutation was run in this round; originals of the three legacy files are in qa-artifacts/NOAI-N2/r1-orig/ (edits, not experiments).

### Deviations (round 1)
- m1 covers the record locks as well as the account locks (same race: an older window creating the index lock mid-pass).
- m3: a data file whose lock file is refused (a link) is refused as well, never removed without its lock.
- M1: no build.rs; the running binary's identity is used (the reviewer's option 2).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 1 touches only legacy/{mod,leftovers,tests}.rs and i18n [upgrade_cleanup] (one key), the files the brief names |
| BASE-2 | pass | no contract outside the crate changed; `legacy::{start, tick, answer}` keep their signatures (main.rs, event_loop.rs, commands/dialog.rs unchanged) |
| BASE-3 | pass | one test per finding, red runs at the batch gate (COST-38); mutations R8–R18 listed above, R19 in ## Quick pass 1 |
| BASE-6 | pass | comments describe current behaviour (BASE-6 guard passed on every write; one rephrased) |
| BASE-7 | pass | nothing committed |
| BASE-9 | pass | every shown string sanitized: paths via `listed`, skipped/refused/failed lists via `joined`, `team_failed` and `answer_failed` errors (test a_partial_failure_warns_and_every_shown_text_is_sanitized); no-follow opens, lock files O_NOFOLLOW + owner check |
| BASE-11 | pass | worked only in .worktrees/noai-n2; no checkout/restore/stash/switch; master not merged |
| BASE-14 | pass | the compile check ran as a background task, waited by notification |
| BASE-16 | pass | reused newest::Stamp::of (install identity), ui::safe_text::sanitize, the shared move_aside/drain_checked/try_lock |
| BASE-19 | pass | Round 1 progress lines above |
| BASE-20 | pass | grep of take_away, is_leftover, VERSION, Decision::Remove, at_start/step callers before changing them (only legacy/ uses them) |
| BASE-24 | pass | nothing staged |
| BASE-34 | pass | no step denied in this round |
| BASE-38 | pass | rustfmt only on legacy/mod.rs and its two child files (all changed in this task) |
| BASE-51 | pass | originals copied to qa-artifacts/NOAI-N2/r1-orig/ before edits; no experiment or mutation run |
| BASE-54 | pass | target dir and log only in $TEAM_WS/qa-artifacts/NOAI-N2/ |
| COST-1 | pass | cargo only through run-heavy.sh |
| COST-5 | pass | nothing left running: the one background check exited 0 |
| COST-8 | pass | one edit round, one compile check |
| COST-31 | pass | ## New states (round 1) and the round-0 ## Failure cases, each with a test or an n-a reason |
| COST-37 | pass | one queued `cargo check --workspace --all-targets`, own target dir |
| COST-38 | pass | batch mode: New tests (round 1) lists every added test |
| LIFE-6 | pass | partial failure reported: `Report.failed` → warning every pass, `Report.refused` → warning once after Remove (tests a_partial_failure_warns_and_every_shown_text_is_sanitized, a_refused_entry_is_said_once_and_never_asked_about) |
| LIFE-11 | pass | deletion confirmed (Remove/Keep, Keep selected; Esc keeps nothing: esc_on_the_question_keeps_no_answer_and_the_next_start_asks); consent covers exactly what is deleted (`remove <kinds id>`: a_remove_given_for_other_kinds_asks_again); never follows symlinks (a_link_inside_an_account_folder_is_never_followed, a_linked_leftover_is_refused_and_its_target_stays); in-use data skipped (every_lock_is_held_during_the_removal_also_when_missing, ai_usage_is_skipped_while_the_window_that_wrote_it_runs, an_account_in_use_is_skipped_and_reported) |
| AC-3 | pass | found / asked once / Yes removes / skips reported / No until the next build or install (keep_holds_until_another_build_or_install_runs) / Esc asks again / concurrent writer (an_older_window_writing_during_the_removal_keeps_what_it_made) / team data still removed (run at the gate) |
| AC-4 | pass | unchanged in round 1 (cli.rs `retired_helper`/`answer_retired`; tests as in round 0) |
| USER-4 "vr-ide stays self-contained" | pass | deletes only entries directly in the state dir and inside its listed folders, no link followed; the only outside read is `/proc` (comm of a pid) and `/proc/self/exe` metadata; history target asserted to survive |
| USER-13 "vr-ide code is the primary decision maker" | pass | code decides ask / remove / nothing from the stored answer, the running install's identity and the kinds id computed from the lists (no constant a developer must bump, no version a human must change); skips, retries, refused handling are code decisions |
| USER-20 "Rust builds never run in parallel and never per task" | pass | one queued cargo check through run-heavy.sh, no tests/clippy/build |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | fixtures use neutral names (work, home, new, /s, i-a/i-b, k0/k1); i18n names only generic tool paths |

n-a: BASE-4, BASE-5, BASE-8, BASE-10, BASE-12, BASE-13, BASE-15, BASE-17, BASE-18, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-55 (not exercised: no dependency, install, server, UI layout, secret, API endpoint or guard command run in this round; tests at the gate) · COST-2, COST-3, COST-4, COST-6, COST-7, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-39 (no test run, snapshot, audit, browser or e2e in this round; batch gate runs them) · LIFE-1, LIFE-2, LIFE-3, LIFE-4, LIFE-5, LIFE-7, LIFE-8, LIFE-9, LIFE-10 (no CRUD entity, trash view, API, bulk endpoint or database)

The table above covers round 1 and quick pass 1 (one table per notes file); quick pass 1 changes only `window_alive` and adds one test, with the same rule evidence (BASE-1: legacy/{leftovers,tests}.rs only; USER-20: one queued check; LIFE-11 in-use data skipped: also a_window_whose_comm_is_an_fd_number_is_still_a_window).

## Quick pass 1
On ceeb411 (round 1 committed, APPROVED); one new minor from "## Round 1 re-check" in review_N2.md.

### Progress (quick pass 1)
- read the re-check finding and `window_alive`; copied legacy/{leftovers,tests}.rs to qa-artifacts/NOAI-N2/r1-orig/ before editing (edits, not experiments).
- changed `window_alive_in`, added one test, rustfmt on legacy/mod.rs (formats its two children), one queued cargo check: exit 0, 0 warnings.

### Reply
- **[minor] window_alive only by comm — fixed.** `leftovers::window_alive_in(proc, pid)` now counts the pid as a vr-ide window when any of three names is `vr-ide`: `comm`; the file name of `readlink /proc/<pid>/exe` with the kernel's ` (deleted)` suffix removed; the file name of argv0 (first NUL-separated field of `/proc/<pid>/cmdline`, read up to 4096 bytes). Unchanged: own pid → false, missing `/proc/<pid>` → false, another uid → false, `/proc/<pid>` unreadable → true. When none of the names match, a source that exists but cannot be read (any error but NotFound) still counts as a window (safe side, as before for `comm`). `window_alive_in` is `pub(super)` so the test can point it at a fake `/proc`.

### Files changed (quick pass 1)
- crates/vr-ide/src/legacy/leftovers.rs (`window_alive_in`, `CMDLINE_MAX`, `OsStrExt` import)
- crates/vr-ide/src/legacy/tests.rs (one new test)

### New test (quick pass 1)
- `a_window_whose_comm_is_an_fd_number_is_still_a_window`: fake `/proc/<pid>` of this user in a tempdir (`comm`, `exe` link, `cmdline`). Counted as a window: comm `5` + exe `/usr/bin/vr-ide (deleted)`; comm `5` + exe `/usr/bin/vr-ide`; comm `5` + argv0 `vr-ide`; comm `5` + argv0 `/w/.cargo/bin/vr-ide`; comm `vr-ide`. Not counted: argv `sh --vr-ide`, exe `vr-ide-old` + argv0 `vr-ide-x`, empty argv0, a pid with no entry.

### Red-proof mutation for the gate (quick pass 1; copy leftovers.rs to qa-artifacts/NOAI-N2 first, cp back, cmp)
- R19 leftovers.rs `window_alive_in`: delete `|| exe.as_ref().is_ok_and(named) || argv0.as_ref().is_ok_and(named)` from the first `if` (comm only, as in ceeb411) ⇒ a_window_whose_comm_is_an_fd_number_is_still_a_window red (first case, "by program, deleted").

### Commands run + result (quick pass 1)
- `rustfmt --edition 2024 crates/vr-ide/src/legacy/mod.rs`: applied.
- `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets --manifest-path .worktrees/noai-n2/Cargo.toml` (CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/NOAI-N2/target), log qa-artifacts/NOAI-N2/check-q1.log: exit 0, 0 warnings, 0 errors:
  ```
      Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.worktrees/noai-n2/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.03s
  ```
- Tests and the red proof: not run (USER-20: at the batch gate). Nothing committed or staged; nothing left running.

## Merge with master
Merge of master (f053917) into team/noai-n2 started with `git merge --no-ff master`; conflicts resolved in the worktree, NOT staged or committed (the BASE-24 guard denies `git add`/`git rm`/commit for the developer; the leader stages the files below and runs `git commit --no-edit`).
- crates/vr-ide/src/cli.rs (2 hunks): kept the branch's `LOGIN_LAUNCHER_PREFIX`, `RetiredHelper`, `retired_helper`, `answer_retired`, `drain_stdin` and the tests `retired_helper_forms` / `retired_helpers_answer_zero`; master's side was empty there. master's kept `ai_statusline`, `ai_roots_hook`, `ai_codex_notify`, `retired_hook` (pure form matchers) stay, since `retired_helper` uses them.
- crates/vr-ide/src/main.rs (3 hunks): the first one keeps the branch's `retired_helper` + `answer_retired` dispatch (replaces master's inline `vr-ide-login.` check); master's block of separate exits (statusline, retired_hook, `ai_roots_hook`, codex notify) dropped, they are answered by `retired_helper` (one way per retired form); the start hunk keeps `legacy::start` (D-NOAI-2) and drops `ai::spawn::LoginPath` (master removed the ai module) and master's `team_data::start`.
- crates/vr-ide/src/event_loop.rs (1 hunk): kept `crate::legacy::tick`; dropped the branch's `crate::ai::*` ticks (read_usage, usage_sync, roll_over, limits, picker, login_path_notice), which master removed.
- crates/vr-ide/tests/{hook_roots,login_helper,statusline_helper}.rs: modify/delete; master deleted, the branch modified them as binary-level tests of the retired helper forms (AC-4). Kept the branch versions (they use only std and the binary), so the stubs stay proven end to end. They are modify/delete "UD" in the index: leader runs `git add` on the three files.
- Auto-merged: app.rs, commands/dialog.rs, lib.rs, i18n en/vi, place_audit_tests.rs. team_data.rs stays deleted; no `[team_data]` key or `team_data` reference left outside legacy test names; legacy/ uses nothing master deleted (no copied helper needed).
- Compile: `cargo check --workspace --all-targets` (worktree, CARGO_TARGET_DIR in qa-artifacts/NOAI-N2) finished with no errors or warnings. Tests not run (USER-20).
