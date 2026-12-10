# Review N2 — upgrade cleanup of AI leftovers + helper stubs (78150cc)

Verdict: **CHANGES_REQUESTED**

## Findings

[major] crates/vr-ide/src/legacy/mod.rs:85, :548, :724 (+ i18n en/vi `ask_message`) — AC-3 / USER-13: "Keep until the next version" in practice means never
Scenario: the Keep answer is stored as `keep <CARGO_PKG_VERSION>`. The workspace version has been `0.1.0` since the scaffold commit (Cargo.toml:6) and nothing bumps it. vr-ide tells installs apart by binary ctime (newest.rs), not by version. So once the user presses Keep, every later install still reads `keep 0.1.0` == VERSION → `Step::Nothing`, and the user is never asked again. The dialog promises "Keep: vr-ide asks again after its next update", so the old OAuth credentials in `accounts/` stay on disk for good with no reminder.
Fix: key Keep on an install identity that changes with every build or install. Option 1: a build stamp from a `build.rs` (git commit or build time) in an env var. Option 2: the running exe's (dev, ino, ctime), the identity newest.rs already uses. Store `keep <stamp>`. Add a test where a different stamp asks again.

[major] crates/vr-ide/src/legacy/tests.rs — missing tests for changed behavior
Scenario: these paths have no test, so a regression would pass the gate:
(a) Esc on the question (`Outcome::Cancelled` → `dialog::answer` `_ => {}`) writes no answer and the next start asks again.
(b) `notify_ai` with a non-empty `report.failed` gives the warning notice (LIFE "partial failure reported"). `the_ai_notices_name_removed_and_skipped_paths` passes `failed: Vec::new()`.
(c) Concurrent-writer coverage exists only for the team pass. Nothing tests the AI pass while an older window recreates `ai-usage/` or adds `accounts/<new>` between the check and the drain (the shared `take_away` is not driven through `leftovers::remove`).
(d) A per-account aside folder left by a quit (`accounts/work.removing-…`) is never exercised.
Fix: one test per item. For (c), add a `moved` hook to `leftovers::remove` the way `remove_team_with` has one.

[minor] crates/vr-ide/src/legacy/leftovers.rs:222 — a missing account lock is not held, so an older window can start that account's first session mid-pass
Scenario: `try_lock(.., create=false)` returns `Ok(None)` when `accounts/.<n>.lock` does not exist. The old `accounts::create` never makes it; the first `hold()` does. While this pass runs on such an account, an older window's `take_hold` can create the lock, take it shared and pass its identity check. Then this pass moves `accounts/` (or `accounts/<n>`) aside and drains the credentials under a claude about to start with `CLAUDE_CONFIG_DIR` there. AC-3 says to skip what an old claude uses.
Fix: `create=true` (O_CREAT|O_NOFOLLOW, 0600), the way old `open_account_lock` does it. The exclusive lock then makes the old `hold()` fail with "busy", and the lock file goes with the folder (or is unlinked in the per-account path, which already does this when `acc.lock.is_some()`).

[minor] crates/vr-ide/src/legacy/leftovers.rs:372-381 — `ai-usage/` can be moved aside between an older window writing a run's settings and spawning its claude
Scenario: the older window writes `ai-usage/<pid>-<n>-<hex>.json` and the scan does not see it (no argv yet). This pass then renames `ai-usage` aside and drains it, and the window spawns `claude --settings <missing>`. That one session fails to start. No lock guards `ai-usage/`.
Fix (code decides): the stem starts with the writing window's pid. Skip `ai-usage/` ("an older vr-ide window is running") while any stem's pid is a live process of this user whose exe or comm is vr-ide. The InUse data is already in hand.

[minor] crates/vr-ide/src/legacy/leftovers.rs:109-134 vs :287-297 — a refused top-level entry asks and warns at every start
Scenario: `found()` counts any listed name, including a link or a non-folder (for example a link named `ai`, or a file named `ai-usage`). `remove()` refuses it and reports it as failed. With no answer the user is asked at every start. With `remove` stored, an `ai_failed` warning is shown at every start, and nothing in the app can clear it.
Fix: `found()` lists only entries `remove()` would act on (a real folder for DIRS, a regular file for LOCKED/temps). Report a refused entry once in the Yes report and log it only after that.

[minor] crates/vr-ide/src/legacy/mod.rs:507, :518, :547 — a `remove` answer is not tied to the set of kinds the user agreed to
Scenario: the user said Yes to today's set of kinds (DIRS/LOCKED/temps). Silently removing later entries of the same kinds is fine. But a future build that adds a name to `DIRS` would delete that new kind without asking, under the old `remove`. This build cannot reach it, but nothing in the stored answer prevents it.
Fix: store `remove <set id>` (a `LEFTOVER_SET: u32` constant bumped whenever the lists grow). In `step`, treat a different set id as `Unknown`.

[minor] crates/vr-ide/src/legacy/mod.rs:728, :773, :810-813 — failure texts are shown without `sanitize`
Scenario: `report.failed`, `Outcome::Failed` and the `write_decision` error contain `path.display()` and are shown raw, while removed and skipped paths go through `sanitize`. A state dir from `VR_IDE_STATE_DIR` with control bytes would garble the notice. The notes' BASE-9 evidence ("user-visible paths through sanitize") covers only part of this.
Fix: `sanitize` the joined error text before `tf`.

Checked and fine: NOREPLACE rename with a dev/ino check after the rename (fallback stat + rename only on EINVAL/ENOSYS with a fresh random name). Top-level links refused. `accounts/<n>/projects` → `~/.claude/projects` unlinked by `fsx::drain` (no descent, same mount, owner checked; tested for both the whole-folder and per-account paths). An incomplete scan deletes nothing (`remove` returns before any unlink; `uses()` is true when incomplete). Own fds are dropped by exact and canonical path (the accounts dir fd and own lock fds; locks held by others are not in `held`, so they still block). The index lock is held while present, which blocks an old `create()`. Keep is the default button. The question opens only when `app.dialog.is_none()`. The stubs are the first statement of `main`, print nothing, exit 0, and drain stdin for at most 2 s. Old team data removal is unchanged.

## Files read
- crates/vr-ide/src/legacy/mod.rs — read
- crates/vr-ide/src/legacy/leftovers.rs — read
- crates/vr-ide/src/legacy/tests.rs — read (fixtures, AI tests, dialog/answer tests; team tests carried over by name only)
- crates/vr-ide/src/cli.rs — read (diff)
- crates/vr-ide/src/main.rs — read (diff + head)
- crates/vr-ide/src/commands/dialog.rs — read
- crates/vr-ide/src/app.rs, event_loop.rs, lib.rs, place_audit_tests.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/team_data.rs — skipped (deleted, logic carried into legacy/mod.rs and reviewed there)
- crates/vr-ide/tests/hook_roots.rs — read (first 120 lines: harness + main cases)
- crates/vr-ide/tests/login_helper.rs, statusline_helper.rs — skipped (test-only, covered by cli unit forms and the notes' list)
- Followed: cleanup/procscan.rs (InUse::uses, arg paths), cleanup/fsx.rs (drain), vr-config write_atomic, base ai/accounts.rs (hold/create lock protocol), vr-core private::protect, newest.rs header, Cargo.toml version

## Rule check N2
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | fail | finds, asks, Yes removes, skips reported, team data kept: pass (leftovers.rs, mod.rs `step`, tests). "No … until the next version": Keep is keyed on CARGO_PKG_VERSION, fixed at 0.1.0, so it never asks again (finding 1). Missing-lock race (finding 3) |
| AC-4 | pass | cli.rs `retired_helper`/`answer_retired`; main.rs first statement; no output; tests retired_helper_forms + hook_roots e2e |
| LIFE (deletion confirmed) | pass | Remove/Keep confirm, Keep selected (mod.rs:703-717); Esc keeps nothing (untested, finding 2) |
| LIFE (partial failure reported) | pass | `Report.failed` → `ai_failed` warning (mod.rs:809); not asserted by a test (finding 2) |
| LIFE (never follow symlinks) | pass | `checked` symlink_metadata, O_NOFOLLOW opens, `unlink_file` refuses links, fsx::drain unlinks inner links; tests a_link_inside_an_account_folder_is_never_followed, a_linked_leftover_is_refused_and_its_target_stays |
| LIFE (in-use data skipped) | pass | account flock, procscan cwd/fds/argv, incomplete → skip all; minor races in findings 3–4 |
| USER-4 | pass | deletes only entries in the state dir by fixed names; drain stays on the same mount, no link followed; history target asserted to survive |
| USER-13 | fail | the "ask again next version" decision is made on a value that never changes (finding 1) |
| USER-21 | pass | fixtures use work/home, /s, /w; i18n names only generic tool paths |

## Round 1 re-check (ceeb411)

Verdict: **APPROVED** (one new minor finding, below)

| Earlier finding | Status | Evidence |
|---|---|---|
| M1 Keep tied to version | fixed | mod.rs `install_id`/`install_id_of`: (dev, ino, ctime.nsec) of `/proc/self/exe` via `newest::Stamp::of`; `step` matches `Keep(i)` against `Some(install)`; an unreadable id stores no Keep (`answer` returns) and `None` never matches, so the next start asks. Test keep_holds_until_another_build_or_install_runs (rename-over gives a new id) |
| M2a Esc | fixed | esc_on_the_question_keeps_no_answer_and_the_next_start_asks goes through `commands::dialog::answer(.., Cancelled)` |
| M2b failed notice | fixed | a_partial_failure_warns_and_every_shown_text_is_sanitized |
| M2c concurrent writer in the AI pass | fixed | `remove_with(.., moved)`: every folder (dirs, the whole `accounts/` or each free account) is moved aside before any drain; an_older_window_writing_during_the_removal_keeps_what_it_made covers both account paths |
| M2d per-account aside | fixed | an_account_aside_folder_a_quit_left_is_removed |
| m1 missing lock | fixed | `try_lock(.., true)` for account and record locks. A record lock this pass made is unlinked in `FileSet::let_go` on every path (incomplete scan, kept, removed). A made account lock goes with the folder or is unlinked after its drain. It stays only inside a kept or failed `accounts/`, where it is a listed leftover of the same kind; harmless |
| m2 ai-usage writer race | fixed (see N1) | `usage_writer_runs` + `window_alive`: pid from the stem, own pid excluded, other uid ignored, an unreadable process counts as running (safe side). A reused pid only causes a skip (safe side) |
| m3 refused loop | fixed | `found()` and `remove()` share `survey()`; refused entries are said once after Remove, logged only later, never found again; a data file whose lock is refused is refused too |
| m4 unscoped remove | fixed | `remove <kinds_id>` (FNV-1a over DIRS, LOCKED and the temp forms); another id or a bare `remove` reads as unanswered. Test a_remove_given_for_other_kinds_asks_again |
| m5 sanitize | fixed | `joined()` sanitizes the failed, skipped and refused lists; `team_failed` and `answer_failed` are sanitized |

New in this round:

[minor] crates/vr-ide/src/legacy/leftovers.rs:339-342 — `window_alive` recognises an older window only by `comm == "vr-ide"`
Scenario: newest.rs starts the newest install with `execveat(fd, "", AT_EMPTY_PATH)`. On kernels before 6.14 that sets `comm` to the fd number (for example "5"), not the file name. An older window started that way on such a kernel (Ubuntu 24.04 ships 6.8) is not seen as running, so the narrow m2 race (settings written, claude not yet spawned) comes back for that window. On safe failure paths (unreadable process) it still returns true.
Fix: also count the pid when the file name of `/proc/<pid>/exe` (minus a trailing " (deleted)") or of argv0 is `vr-ide`.

Checked and fine: the move-all-then-drain path keeps the account locks (`AccountsPlan.list`) and the record locks (`files`) until their drains end, and identity is checked at the rename and in `fsx::drain`. An aside of the whole `accounts/` left by a quit is drained as a plain dir, as in round 0. Every refused entry is reported once and never retried. A ctime change without a new install (chmod, xattr) only asks again, never less often.

### Files read (round 1)
- crates/vr-ide/src/legacy/mod.rs — diff read
- crates/vr-ide/src/legacy/leftovers.rs — read in full
- crates/vr-ide/src/legacy/tests.rs — new tests keep_holds…, esc_on_the_question…, answers_of read; other new tests checked against the notes by name
- crates/vr-ide/src/i18n/en.toml — read; vi.toml — skipped (one parallel key, checked by i18n_tests at the gate)
- Followed: newest.rs `Stamp::of` and its execveat start

### Rule check N2 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | Keep until another install runs (install id), Esc asks again, Yes removes with skips and refusals reported, team pass unchanged; tests listed above |
| AC-4 | pass | unchanged this round |
| LIFE (deletion confirmed) | pass | Remove/Keep with Keep selected; consent scoped by kinds_id |
| LIFE (partial failure reported) | pass | `ai_failed` warning, tested |
| LIFE (never follow symlinks) | pass | `survey` refuses links; O_NOFOLLOW lock creation with an owner check; drain unchanged |
| LIFE (in-use data skipped) | pass | locks made and held, procscan, writer-window check (minor N1) |
| USER-4 | pass | outside reads limited to `/proc` (comm, metadata, self/exe); deletes only in the state dir |
| USER-13 | pass | ask / remove / nothing decided by code from the stored answer, the install id and the computed kinds id |
| USER-21 | pass | neutral fixture names |

## Quick pass 1 re-check (baedc27)

Verdict: **APPROVED**

- N1 (window recognised by comm only): **fixed**. `window_alive_in` (leftovers.rs:335-373) now matches `comm`, the file name of `/proc/<pid>/exe` without " (deleted)", or the file name of argv0 (cmdline read capped at 4096 bytes).
  - An unreadable source counts as running. NotFound (a kernel thread's exe, a zombie's empty cmdline) does not.
  - Own pid and other uids are excluded, as before.
- Test a_window_whose_comm_is_an_fd_number_is_still_a_window uses a fake `/proc`. It covers the program (deleted and present), argv0 (bare and path) and comm cases, plus negatives (`--vr-ide` argument, `vr-ide-old`, `vr-ide-x`, empty cmdline, missing pid).
- Note, not a finding: if a dead window's pid is reused by a non-dumpable process of the user (gpg-agent, ssh-agent), its unreadable `exe` now counts as running. `ai-usage/` is then kept as "an older vr-ide window is running" while that process lives. This errs on the safe side, holds no credentials, and is unlikely.

### Files read (quick pass 1)
- crates/vr-ide/src/legacy/leftovers.rs — diff read
- crates/vr-ide/src/legacy/tests.rs — diff read

### Rule check N2 (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| LIFE (in-use data skipped) | pass | the writer-window check now sees windows started via execveat; unreadable means skip |
| AC-3 | pass | unchanged otherwise |
| USER-4 | pass | reads only `/proc/<pid>/{comm,exe,cmdline}` |
| USER-21 | pass | fixture paths are neutral |

## Merge re-check (13f7aaa = baedc27 + master f053917)

Verdict: **APPROVED**

- Retired helpers: main.rs:17-19 `cli::retired_helper` + `answer_retired` is the first statement, before the reload probe. No other place in src/ or tests/ matches a retired form outside cli.rs, legacy/ and the three helper tests (grep for `ai-statusline`, `"hook-roots"`, `ai-codex-notify`, `away-hook`, `vr-ide-login`). master's separate exits and its inline launcher check were dropped. Each form is answered once.
- Wiring: `lib.rs:20 pub mod legacy`; main.rs:147 `legacy::start` and :179 `app.legacy = legacy`; event_loop.rs:289 `legacy::tick`; dialog.rs:151/253 `RemoveAiLeftovers` → `legacy::answer`; app.rs:299/426 field.
- No `crate::ai` or `vr_ide::ai` left in crates/. `team_data` appears only in legacy test names.
- `git diff baedc27 13f7aaa` is empty for cli.rs, legacy/ and tests/{hook_roots,login_helper,statusline_helper}.rs. So the stub code, the e2e tests and the legacy behaviour are exactly what was approved in round 1 + quick pass 1.
- i18n: the en/vi diff does not touch `[upgrade_cleanup]` (en.toml:1059, vi.toml:1054); no `[team_data]` section.
- master's resolution beside N2: the account folder is now protected in `App::load_workspace_in` (app.rs:478, `PRIVATE_ACCOUNTS`) instead of main.rs. That keeps D-NOAI-3 revised. `protect` does not create the folder, so `found()` is unaffected.

### Files read (merge)
- `git show --cc 13f7aaa` (event_loop.rs, main.rs hunks); `git diff baedc27 13f7aaa` for main.rs, app.rs, commands/dialog.rs, i18n (`[upgrade_cleanup]` keys); empty-diff check for cli.rs, legacy/ and the three helper tests

### Rule check N2 (merge)
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | legacy/ unchanged by the merge; start/tick/answer wired |
| AC-4 | pass | one dispatch first in main; e2e tests unchanged |
| USER-4 | pass | unchanged |
| USER-13 | pass | unchanged |
| USER-21 | pass | unchanged |
