# BUG-SSHSEC — connect via SSH: Connect to Host succeeds but the explorer shows no SSH section
Task base: 864cc1997522f7725556466f659bf9a3d79a136d (tree at 0712996). Mode: bug (reproduce first). Side: be.

## Progress
- read spec 01_spec-bug-sshsec.md, remote/mod.rs (start, poll_handover, add_place, end_handover), places.rs (add_ssh, refill_ssh, place_up), commands/explorer.rs (sync_places, rebuild, section_title), ui/explorer.rs, session.rs (restore_places, ssh_sections, SshSection::checked), ssh/mod.rs (Target::parse, same_place), app_workspace.rs (answer_folder_picker), folder_picker.rs (keys)
- live setup: private sshd on 127.0.0.1:<free port> with its own host key, authorized_keys, known_hosts and `SetEnv HOME=<scratch>/srvhome`; an `ssh` wrapper first on PATH runs `/usr/bin/ssh -F <scratch>/ssh_config` (own key, own known_hosts); own HOME / XDG_STATE_HOME / XDG_CONFIG_HOME / XDG_CACHE_HOME / XDG_RUNTIME_DIR; own build driven in a GNU screen session `bugsshsec` (tmux is not installed). Nothing under ~/.ssh, /etc/ssh, localhost:22 or the installed vr-ide was used. XDG_STATE_HOME is a symlink in the session scratchpad pointing into qa-artifacts/BUG-SSHSEC/live/state (the scratch path is too long for an ssh control socket).
- live repro (TUI, own build of 0712996, target `user@127.0.0.1:<port>` = user@host[:port]): the connect itself works on every path tried — local folder, window without a folder (welcome), IDE reload then connect again (refill of the restored section), recent row `#1`, Forget Target then connect again, passphrase login typed in the login tab, picker path typed + ctrl+o, Enter into a folder + ctrl+o. The place, its section, its `SSH:` tab and the status row are all added.
- reproduced the user's symptom: with a local tree taller than the explorer (40 files expanded), after the connect the explorer shows no SSH section: it is appended below the local rows, out of view, and the explorer's cursor and scroll stay on the local tree (live/before_long_tree.txt). In a window without a folder (and after a reload, which does not keep the explorer shown) the explorer stays hidden after the connect, so no section is shown at all; ctrl+e then goes to the focused `SSH:` terminal.
- red tests written in remote_connect_wiring_tests.rs; red run: the long-tree test FAILED (screen shows only file00..file27); after a fix of the test helper, all three new tests FAILED on a mutation of remote/mod.rs (below)
- fix written; related tests green (448 passed); live replay after the fix: section in view (live/after_long_tree.txt), explorer opens with the section in a window without a folder (live/after_welcome.txt)
- sshd stopped (TaskStop), screen session quit; guard + check run below

## Root cause
The connect does add the place: `remote::add_place` → `App::add_ssh` → `place_up` → `explorer::sync_places` pushes the
section, and `Explorer::rebuild` appends its rows after every row of the window's own tree. Nothing then brings that
section into view:
- the explorer's `cursor` / `top` stay on the local tree, so with a local tree taller than the panel (the user's IDE has
  this repository open) the `SSH: <target>` header is below the last visible row; render keeps only the cursor visible
  (`ui/explorer.rs` `follow_cursor`), never the new section;
- `explorer.visible` is never set by the connect, so a window whose explorer is hidden (no folder / welcome screen;
  a reloaded window starts with it hidden) shows no section at all, and `place_up` gives the keys to the new `SSH:` tab,
  where ctrl+e is typed into the shell.
The target form is not involved: `user@host` and `user@host:port` go through `Target::parse` once, the same string is the
place's target, `section_title` shows it verbatim (`host_label`), `place_of_target` / `live_place_of` compare that same
validated string, and `remote_recent::Entry::new` / `SshSection::checked` accept it (live: `user@127.0.0.1:<port>`
round-trips through remote-recent, the session and a reload; tests use `bob@h` and `dev@192.0.2.10`).

Second finding (AC-2): `poll_handover` ended a connect whose opening brought no folder for a new place with
`end_handover(app, false)` — master closed, no notice. That branch is reached only when the opening got an empty folder
list (the picker always sends one folder), so it is not the user's path, but it was the one silent end left.

## Fix
- `commands/explorer.rs` `reveal_section(app, place)`: shows the explorer, loads it, puts the cursor on the place's
  section header and scrolls so the header and as many of its rows as fit are on screen (`top = min(header, rows -
  height)`); the keys stay with the new `SSH:` tab. Called once by `remote::add_place` when a connect added or refilled a
  place (not by `place_up`, so `add_server_place` harness tests are unchanged).
- `remote/mod.rs` `poll_handover`: the no-folder end now goes through `open_failed` (handover ended, master closed, one
  error notice "SSH <target>: the folder could not be opened (no folder was opened); the window is unchanged"); the
  existing open-failed branch uses the same helper. `#[cfg(test)] open_no_folder` drives that end in a test.
- i18n `rconnect.err_no_folder` in en.toml and vi.toml.
- docs/remote.md step 5: the explorer shows the new section at once (opens if hidden, scrolls to it, cursor on its header,
  keys stay with the new tab).

## Files changed
- crates/vr-ide/src/commands/explorer.rs (+24: reveal_section)
- crates/vr-ide/src/remote/mod.rs (poll_handover no-folder notice, open_failed helper, reveal call in add_place, cfg(test) open_no_folder)
- crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml (+1 key each)
- crates/vr-ide/src/remote_connect_wiring_tests.rs (+3 tests, 2 helpers)
- docs/remote.md (step 5, 3 lines)

## Tests added (remote_connect_wiring_tests.rs)
- `remote_connect_wiring_the_new_section_is_in_view_below_a_long_local_tree` — the reported path: explorer shown with a
  60-file local tree, `bob@h` typed in the host list (ctrl+f1), server folder typed in the picker + ctrl+o; the explorer
  column of the whole window (`ui::render`) shows `SSH: bob@h` and `proj`; the `SSH:` tab keeps the keys; with the
  explorer focused the cursor is on the section and `remote.forget` opens the forget question (AC-1, AC-4).
- `remote_connect_wiring_a_window_without_a_folder_shows_the_new_section` — welcome window (no folder, explorer hidden),
  `dev@192.0.2.10`: the explorer column shows `SSH: dev@192.0.2.10` and `proj` after the connect (AC-1).
- `remote_connect_wiring_a_connect_that_opened_no_folder_says_so` — the no-folder end: no place, no section, master
  closed once, one notice (AC-2).

## Reproduction before / after
Before (live/before_long_tree.txt, explorer column, 24-row terminal):
```
▾ home              /home/…/qa-artifacts
    file01.txt       vr-ide v0.1.0  master
    …
    file22.txt
 SSH: user@127.0.0.1:38793  TERM  …            <- status row says connected, no section in the explorer
```
After (live/after_long_tree.txt):
```
    file36.txt     user@devbox:~/proj$
    …
    file40.txt
SSH: user@127… x
▾ proj
  ▸ src
    main.rs
 SSH: user@127.0.0.1:38793  TERM  …
```
After, window without a folder (live/after_welcome.txt):
```
SSH: user@127… x  /home/…/qa-artifacts
▾ proj               vr-ide v0.1.0
  ▸ src              …
    main.rs           + Add workspace         shift+f1
```

## Commands run + result (trimmed)
Red (before the fix, tests only):
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-SSHSEC/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib remote_connect_wiring
test remote_connect_wiring_tests::remote_connect_wiring_the_new_section_is_in_view_below_a_long_local_tree ... FAILED
the section header shows:
▾ .tmp37i30s            │
    file00.txt          │ … file27.txt
test result: FAILED. 21 passed; 2 failed   (the welcome test failed on its own "no explorer before" check: helper fixed to trim)
```
Red-proof on the final tests (copy of remote/mod.rs in qa-artifacts/BUG-SSHSEC/mod.rs.orig; reveal call removed and the
no-folder branch put back to `end_handover(app, false)`; restored with cp, `cmp` identical):
```
$ … cargo test -p vr-ide --lib -- remote_connect_wiring_the_new_section remote_connect_wiring_a_window_without remote_connect_wiring_a_connect_that
test remote_connect_wiring_tests::remote_connect_wiring_a_connect_that_opened_no_folder_says_so ... FAILED   (left: [] right: ["SSH bob@h: the folder could not be opened (no folder was opened); …"])
test remote_connect_wiring_tests::remote_connect_wiring_a_window_without_a_folder_shows_the_new_section ... FAILED   (the section header shows: <empty>)
test remote_connect_wiring_tests::remote_connect_wiring_the_new_section_is_in_view_below_a_long_local_tree ... FAILED   (▾ .tmpqffWFL / file00.txt …)
test result: FAILED. 0 passed; 3 failed
restored-identical
```
Green (final code, related tests of the changed files: remote_*, explorer, i18n in one crate):
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-SSHSEC/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib -- remote_ explorer i18n
test remote_connect_wiring_tests::remote_connect_wiring_a_connect_that_opened_no_folder_says_so ... ok
test remote_connect_wiring_tests::remote_connect_wiring_a_window_without_a_folder_shows_the_new_section ... ok
test remote_connect_wiring_tests::remote_connect_wiring_the_new_section_is_in_view_below_a_long_local_tree ... ok
test result: ok. 448 passed; 0 failed; 4 ignored; 0 measured; 2790 filtered out; finished in 15.12s
```
Formatter: `rustfmt --edition 2024 crates/vr-ide/src/remote_connect_wiring_tests.rs crates/vr-ide/src/remote/mod.rs crates/vr-ide/src/commands/explorer.rs`.
Guard (final code):
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-SSHSEC/target $TEAM_BIN/run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'
run-heavy: all 1 heavy slot(s) busy, waiting; held by: … (another worktree)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 52s
exit 0            (fmt check printed nothing; 0 warnings, 0 errors)
```
Check (final code, one queued compile):
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-SSHSEC/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets
    Finished `dev` profile [unoptimized] target(s) in 49.53s
exit 0            (0 warnings, 0 errors)
```
Nothing left running: `pgrep -af "qa-artifacts/BUG-SSHSEC/live|bugsshsec"` → empty; sshd task stopped (TaskStop
bunbukh8y), screen session quit, helper processes of the repro ended on their own grace; scratchpad symlink removed.

## Deviations from the plan
- docs/remote.md step 5 gained one sentence (the behaviour the user sees changed); not in the board row's file list.
- The fix makes the explorer visible on a successful connect. That is the reading of AC-1 ("an `SSH: <target>` section in
  the explorer") for a window whose explorer was hidden; if the user prefers the explorer to stay hidden, only the
  `app.explorer.visible = true` line of `reveal_section` goes.

## Out-of-scope issues noticed
- The explorer's shown/hidden state is not kept across an IDE reload (`Session` has no field for it): after `/reload`
  the explorer starts hidden.
- In the server folder picker the start folder `~` is the account's passwd home (the live picker listed the real home),
  while the server shell and the helper install use `$HOME` (sshd `SetEnv HOME`); harmless here, noted only.
- `/tmp` scratch is refused for the control folder and the scratch state path was too long for the socket
  ("makes the control socket path too long"); worked around with a short symlinked XDG_STATE_HOME for the repro only.
- The machine hit the OS inotify limit during the after-run ("explorer: OS file watch limit reached"): other agents'
  watchers; not caused by this change.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| connect flow harness with fake backend and in-process helper | remote_connect_wiring_tests.rs, remote_connect_tests.rs | reused `world`, `run_until`, `picker_ready`, `connect_from_palette`, `notices`, `wait_for`, `Fake` |
| window without a folder | `grep -rn "fn empty_app"` | reused `crate::app_tests::empty_app` |
| screen of the real component | empty_workspace_tests.rs `screen` | same pattern (`ui::render` on a TestBackend), cut to `app.layout.explorer` |
| open-failed notice | en.toml `rconnect.open_failed` | reused, new `err_no_folder` text only |
| private sshd for live repro | crates/vr-remote/tests/e2e_sshd.rs | same config shape, as a scratch script (live/setup.sh) |

## Self-review
- Every connect end without a place: login cancelled/failed (`rconnect.login_failed`), Esc while planning/login/root
  (`rconnect.cancelled`), Esc after a failure (the failure popup was the message), picker Esc (`rconnect.cancelled`),
  open failed / folder missing for a new place (`rconnect.open_failed`), place refused (`rconnect.open_failed` +
  `err_place`), no folder (now `rconnect.open_failed` + `err_no_folder`). None ends silently.
- `reveal_section` touches only explorer view state (visible, cursor, anchor, top); focus and the active tab are not
  changed; selection kept (rebuild already restricts it to shown rows).
- New states: none (no thread, no cached value).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: commands/explorer.rs, remote/mod.rs, i18n en/vi (+1 key), remote_connect_wiring_tests.rs, docs/remote.md (step 5); unrelated findings only in "Out-of-scope issues noticed" |
| BASE-2 | pass | no contract changed: `add_ssh`/`refill_ssh`/`place_up` untouched; behaviour follows docs/remote.md step 5 (doc sentence added for the visible section) |
| BASE-3 | pass | long-tree test FAILED before the fix (red.txt); all 3 new tests FAILED on a mutation of the fix (red2.txt), green after |
| BASE-4 | pass | trimmed real output of red, red-proof, green, guard and check in this file; raw in qa-artifacts/BUG-SSHSEC/{red,red2,green,guard,check}.txt |
| BASE-5 | pass | every cargo command (build, test, clippy, check) through `$TEAM_BIN/run-heavy.sh` with CARGO_TARGET_DIR in qa-artifacts |
| BASE-6 | pass | code comments, docs and notes in English; vi.toml text in Vietnamese as the catalog requires |
| BASE-9 | pass | no new input boundary; the notice text goes through the existing `rconnect.open_failed` (target is the validated one); nothing logged |
| BASE-10 | pass | related tests only: `cargo test -p vr-ide --lib -- remote_ explorer i18n` (448), no full suite |
| BASE-11 | pass | no git checkout/restore/stash/reset/switch; the mutation was undone from a copy (BASE-51) |
| BASE-13 | pass | ~/.ssh, /etc/ssh, localhost:22, the installed vr-ide and its state untouched; own sshd, HOME and XDG dirs under qa-artifacts/BUG-SSHSEC/live |
| BASE-14 | pass | builds and test runs started as background tasks, turn ended until each notification; no sleep loops on them |
| BASE-15 | pass | stopped only my own: sshd task `bunbukh8y` via TaskStop, screen session `bugsshsec` via `screen -S bugsshsec -X quit`; no pkill/killall |
| BASE-16 | pass | `## Reuse` table: test harness, empty_app, open_failed text, e2e_sshd setup reused |
| BASE-17 | pass | nothing installed (tmux missing → used the installed GNU screen) |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes file created before the first change, progress lines after each step |
| BASE-21 | pass | no secrets: the repro key passphrase is a throwaway for a throwaway key in qa-artifacts; no tokens in notes |
| BASE-22 | pass | new tests named `remote_connect_wiring_*` like their neighbours; `reveal_section` beside `sync_places`; key `err_no_folder` beside `err_place` |
| BASE-23 | pass | both entry paths of a new place covered: typed `user@host` in the host list (long tree) and the welcome window (no folder); refill path calls the same `add_place` branch; live: `/remote #1` and refill after reload |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` through run-heavy: exit 0 (guard.txt) |
| BASE-35 | pass | USER-4 (own sshd/HOME, no system edits), USER-13 (the no-folder end is decided and reported by code), USER-20 (one compile at a time through run-heavy), USER-21 (neutral names: bob@h, dev@192.0.2.10 (TEST-NET), host.example style) |
| BASE-37 | pass | live repro on my own build before (live/before_long_tree.txt) and after (live/after_long_tree.txt, live/after_welcome.txt); tests render the real window (`ui::render`) and read the explorer column |
| BASE-38 | pass | `rustfmt --edition 2024` on the 3 changed .rs files only |
| BASE-44 | pass | the fake backend walks the changed flow (palette → picker keys → ctrl+o → place); `open_no_folder` drives the no-folder end |
| BASE-45 | pass | AC-1..AC-4 taken from 01_spec-bug-sshsec.md, each mapped below |
| BASE-46 | pass | green, guard and check ran on the final code (after the mutation was restored, cmp identical) |
| BASE-48 | pass | state read back: screen hardcopies after each live step, `pgrep` after stopping (nothing left), `cmp` after the restore |
| BASE-51 | pass | remote/mod.rs copied to qa-artifacts/BUG-SSHSEC/mod.rs.orig before the mutation, copied back, `cmp` → identical |
| BASE-54 | pass | target dir, binaries, logs, screens, scripts only in qa-artifacts/BUG-SSHSEC/ (plus a symlink in the session scratchpad for the short state path, removed) |
| COST-1 | pass | heavy commands through run-heavy (see BASE-5) |
| COST-2 | pass | developer work only; no review or QC role |
| COST-3 | pass | no polling loops; background tasks with notifications |
| COST-5 | pass | sshd and screen stopped, scratchpad symlink removed; helper processes ended on their own 60 s grace (pgrep empty) |
| COST-7 | pass | screen hardcopy for the live UI; tests with the fake backend |
| COST-8 | pass | edits batched per file; tests appended in one write |
| COST-9 | pass | nothing left running: `pgrep -af "qa-artifacts/BUG-SSHSEC/live|bugsshsec"` empty |
| COST-10 | pass | related set includes every test module naming the changed files (remote_*, explorer, i18n catalogue tests) |
| COST-13 | pass | throwaway scripts in qa-artifacts/BUG-SSHSEC/live (setup.sh, run.sh, scr.sh) |
| COST-16 | pass | outputs written to files and trimmed with grep/tail |
| COST-19 | pass | one guard, one check, one related test run on the final code |
| COST-26 | pass | related tests of the changed files only, one crate filter |
| COST-31 | pass | `## Self-review` section |
| COST-36 | pass | one compile at a time, queued through run-heavy (it waited for another worktree's slot) |
| COST-37 | pass | compiler commands through run-heavy with the brief's CARGO_TARGET_DIR |
| COST-39 | pass | run-heavy reported no leftover processes; pgrep empty after the live runs |
| AC-1 | pass | `remote_connect_wiring_the_new_section_is_in_view_below_a_long_local_tree`, `remote_connect_wiring_a_window_without_a_folder_shows_the_new_section`; live after screens; status row shows `SSH: <target>` in all screens |
| AC-2 | pass | `remote_connect_wiring_a_connect_that_opened_no_folder_says_so`; other ends already notify (Self-review list; existing tests `…esc_in_the_server_picker…`, `…a_login_that_ends…`) |
| AC-3 | pass | the long-tree test reproduces the reported path (user@host typed, folder picked) and was red before the fix |
| AC-4 | pass | long-tree test: explorer focused, cursor on the section, `remote.forget` opens the forget question |
n-a: BASE-7 (no commit), BASE-8 (no dependency change), BASE-12 (no other repository), BASE-20 (nothing removed), BASE-26 (no rewrite), BASE-27 (no shared test data), BASE-28 (no third-party code), BASE-29 (no browser), BASE-30 (checks wrote only scratch data), BASE-31 (no containers), BASE-32 (no decision recorded for this bug), BASE-33 (no deploy target), BASE-34 (no step was blocked), BASE-36 (no app-scope change), BASE-39 (no schema), BASE-40 (no outward writes), BASE-41 (no credentials), BASE-42 (no test settings change), BASE-43 (no access fix), BASE-47 (no fixed value changed), BASE-49 (no usage read), BASE-50 (not a verifier), BASE-52 (no request closed by decision), BASE-53 (no stored value), BASE-55 (no e2e suite change)
n-a: COST-4 (no suite run), COST-6 (no audit), COST-11 (no e2e spec), COST-12 (no outside requests), COST-14 (no CI/deploy), COST-15 (no snapshots regenerated), COST-17 (no generated images), COST-18 (no full run), COST-20 (no re-check round), COST-21 (no unrelated failure), COST-22 (no worktree), COST-23 (no long verification run), COST-24 (one build only), COST-25 (no load generator), COST-27 (no merge), COST-28 (no flakes), COST-29 (no sign-off), COST-30 (not a review), COST-32 (not QC), COST-33 (no checkpoints), COST-34 (no slow round), COST-35 (not the leader), COST-38 (build mode not batch: red/green run directly)

DONE
