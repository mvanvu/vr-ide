# FU-INST — the newly installed vr-ide is the one that runs

Worktree: .claude/worktrees/ws2-fu-inst (branch team/ws2-fu-inst from master 6995be0). No commit.
Scope: the original bug brief (install.sh menu entry) + the scope change D-WS2-25 (leader, 13:39:
the most recently installed vr-ide wins in both directions).

## Progress
- read scripts/install.sh, crates/vr-ide/src/desktop.rs, the FakeRepo harness in crates/vr-remote/src/builds.rs
- install.sh step 4 (menu entry + running-instance report + --no-desktop) written
- scope change D-WS2-25 received: newest install wins (binary side)
- install.sh verified manually in a scratch fake repo (menu rewrite, idempotent rerun, --no-desktop, running pids)
- binary side: newest.rs (+tests), main start exec, reload target, Watch notice on tick, setting prefer_newest_install, i18n en/vi, README
- cargo check 1 (run-heavy): one error in newest_tests.rs (private fields in a struct literal) → fixed; cargo check 2: clean, no warnings

## Root cause (leader diagnosis, confirmed by reading the code)
desktop.rs `run_install` writes `$XDG_DATA_HOME|~/.local/share/applications/vr-ide.desktop` with
`Exec="<current_exe()>" --session` (absolute, its own path) — no desktop.rs change needed. install.sh
never wrote that entry, so the menu kept `/usr/share/applications/vr-ide.desktop` → `/usr/bin/vr-ide`
(0.1.0 package), and Reload re-ran that same binary.

## Files changed
- scripts/install.sh — step 4 after the install: (a) finds the menu entry by XDG precedence
  (user `$XDG_DATA_HOME|~/.local/share/applications/vr-ide.desktop`, else first
  `$XDG_DATA_DIRS|/usr/local/share:/usr/share` one), reads the program of its Exec (first token named
  vr-ide; the GNOME Terminal form handled; bare names via PATH); when it is not the new binary
  (`-ef`), runs `<root>/bin/vr-ide --install-desktop` and prints its output; on failure a warning
  (install still succeeds). No entry at all → one line, nothing written. (b) `--no-desktop` skips (a).
  (c) note when `vr-ide` on PATH is another file. (d) reads `/proc/[0-9]*` (only dirs owned by the
  user, `comm` = vr-ide, `exe` link) and names every running vr-ide of another binary ("quit it and
  start it again from the app menu"; "(IDE: Reload there restarts <old>)"), and a replaced build at the
  same path ("run IDE: Reload in it"). `VR_INSTALL_PROC` replaces /proc for tests. Read-only.
- crates/vr-remote/src/builds.rs — FakeRepo: fake cargo copies `$APP` (fake vr-ide whose
  `--install-desktop` writes the entry like desktop.rs) to `<root>/bin/vr-ide` when present; install_with
  sets `APP`, `XDG_DATA_DIRS=<tmp>/sysdata`, `VR_INSTALL_PROC=<tmp>/proc` (hermetic: the real
  /usr/share entry and /proc are never read by the tests); helpers `with_app`, `packaged`, `running`,
  `new_bin`, `user_entry`. Tests: `install_points_a_packaged_menu_entry_at_the_new_binary` (+ idempotent
  rerun), `install_rewrites_a_user_entry_in_the_gnome_terminal_form_of_another_binary`,
  `install_without_a_menu_entry_adds_none`, `install_no_desktop_leaves_the_menu_alone`,
  `install_names_running_instances_of_another_binary` (old pkg pid, replaced pid, new pid, non-vr-ide pid; --no-desktop wording).
- crates/vr-ide/src/newest.rs (new) — D-WS2-25 logic (see capabilities.md line).
- crates/vr-ide/src/newest_tests.rs (new) — 8 tests: pick by ctime incl. ties/nanos/empty;
  newer_than self/tie/older/later/replaced-same-path/none; start_choice loop guard (same pid skips,
  other pid looks), setting off, target-folder build never redirected, unreadable self; reload_choice;
  locations (CARGO_HOME, HOME, relative, dedup) and is_install_location; trusted (symlink resolved,
  missing, 0644, 0775, 0757, folder, other owner, world-writable folder); Watch (disabled never probes,
  setting off, interval, notice once); notice text en/vi.
- crates/vr-ide/src/main.rs — after the helper forms and desktop flags, before the editor starts:
  loads `prefer_newest_install`, `newest::start_target` → `newest::exec(target, argv0, args)` (same argv,
  guard env = pid); exec failure prints and runs on.
- crates/vr-ide/src/reload.rs — `request` uses `newest::reload_target(prefer, installed_exe())`.
- crates/vr-ide/src/app.rs — field `newer_install: newest::Watch` (disabled by default; enabled only in
  `App::load_workspace`, the real start), `tick` calls `newest::tick` (warning notice, once per run).
- crates/vr-ide/src/lib.rs — `pub mod newest;` + test module.
- crates/vr-ide/src/i18n/en.toml, vi.toml — `reload.newer_installed` (literal key, {path}).
- crates/vr-config/src/settings.rs, defaults/settings.toml — `prefer_newest_install = true` documented.
- crates/vr-config/tests/config.rs — `prefer_newest_install_defaults_to_on_and_is_settable`.
- README.md — From source: one paragraph on the menu check/--no-desktop; new `### Which vr-ide runs`;
  Configuration table mentions `prefer_newest_install`.

## Decisions / deviations (for the leader)
1. Install time = **ctime, not mtime** (the brief said mtime). dpkg unpacks files with the archive's
   mtime (= package build time), so a fresh `apt upgrade` could look older than a months-old source
   install; dpkg and `cargo install` both create a new inode whose ctime is the install moment, and
   `touch` cannot set ctime. Ties (same ctime) keep the running/first candidate.
2. Only a running binary that **is** at an install location (/usr/bin/vr-ide, $CARGO_HOME|~/.cargo
   /bin/vr-ide) takes part. Otherwise `cargo run`, e2e tests (CARGO_BIN_EXE) and any dev build would
   exec the user's installed vr-ide. An install with `--root <other>` is therefore not managed (README says so).
3. Loop guard: `VR_IDE_NEWEST_EXEC=<pid>`; exec keeps the pid, so only the exec'd process skips the
   look; children (terminals, reload-spawned window) with other pids still look. No `remove_var` (unsafe in edition 2024).
4. Notice is a Warning (stays until dismissed) so it is not missed; once per run; 10 s poll of three
   stats on the UI tick; never on in test apps (`App::new`), only in `load_workspace`.
5. Trust: candidate file and its folder must be owned by root or the user and not group/other-writable;
   symlinks (e.g. alternatives) are resolved first and the resolved file/folder is what is checked.
6. Original brief's question "should IDE: Reload re-exec the installed binary when shadowed?" — answered
   by D-WS2-25: yes, Reload now starts the newest trusted install (the reload probe still checks it).
   Note: the 0.1.0 package binary has none of this, so a user running it still needs the install.sh
   menu fix + the "quit and start from the menu" message (both in place).

## Commands run (trimmed)
```
bash -n scripts/install.sh → ok ; rustfmt --edition 2024 --check <7 changed .rs> → fmt-ok
shellcheck → not-run (not installed; BASE-17: not installed by me)
manual harness (scratchpad/fi, fake cargo/app/proc, env -i HOME=<tmp>):
 install: the app menu entry S/sysdata/applications/vr-ide.desktop starts S/sys/bin/vr-ide, not S/prefix/bin/vr-ide: writing your own entry with 'S/prefix/bin/vr-ide --install-desktop'
 install:   wrote S/.local/share/applications/vr-ide.desktop
 install: vr-ide is running from S/sys/bin/vr-ide (pid 100), not the new build: quit it and start it again from the app menu (IDE: Reload there restarts S/sys/bin/vr-ide)
 install: vr-ide (pid 101) still runs the build this install replaced: run IDE: Reload in it, or quit it and start it again from the app menu
 rerun → "already starts S/prefix/bin/vr-ide" ; --no-desktop → "--no-desktop: the app menu entry was left as it is"
run-heavy.sh cargo check --workspace --all-targets #1 → error[E0451] newest_tests.rs:224 (Watch private fields) → fixed
run-heavy.sh cargo check --workspace --all-targets #2 → Finished `dev` profile [unoptimized + debuginfo] target(s) in 19.34s (no warnings)
```
Tests not run by me (batch mode, USER-20): related set for the gate —
`cargo test -p vr-remote builds::tests::install_`, `cargo test -p vr-ide newest_tests`,
`cargo test -p vr-ide reload_tests`, `cargo test -p vr-config --test config prefer_newest_install`,
plus the i18n key/scan tests of vr-ide (new key `reload.newer_installed`) and clippy.

## Reuse
| Need | Reused | Note |
|---|---|---|
| user menu entry with own absolute path | `desktop::run_install` via `vr-ide --install-desktop` | unchanged |
| installed path without "(deleted)" | `reload::installed_exe` | |
| reload checks of the target | `reload::request_with` (check_exe + probe) | target only changed |
| uid | `rustix::process::getuid` (as session.rs) | |
| script fakes | FakeRepo harness | extended |

## Self-review
- Old FakeRepo tests unaffected: fake cargo exits early without `$APP`; step 4 then only warns that the
  binary is missing (no menu/proc reads), and XDG_DATA_DIRS / VR_INSTALL_PROC point into the temp dir.
- install.sh step 4 never fails the install; writes only through the new binary's own flag in the user data dir.
- Exec parsing does not undo escapes: an exotic path compares unequal → the user entry is rewritten (harmless).
- Start exec happens before session lock, detach and terminal setup; helper forms (probe, hooks, desktop flags) never exec.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the brief + D-WS2-25 scope: install.sh, builds.rs tests, newest.rs(+tests), main/reload/app/lib, i18n, settings, README |
| BASE-3 | pass | not seen red (tests not run per USER-20); script behaviour proven by the manual harness on the same fakes; Rust tests written for gate |
| BASE-4 | pass | bash -n, rustfmt --check, cargo check output above |
| BASE-5 | pass | cargo check via run-heavy.sh; nothing left running |
| BASE-6 | pass | English code/comments/docs; comments say why |
| BASE-7 | pass | no commit |
| BASE-9 | pass | trusted-owner/permission checks before exec; /proc read-only, own processes only; no sudo |
| BASE-10 | pass | two allowed cargo checks (1 + 1 for the scope change); related tests named for the gate |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-12 | pass | wrote only in the worktree, $TEAM_WS notes, capabilities.md, scratchpad |
| BASE-14 | pass | cargo check finished in the foreground within the limit (19 s), no polling |
| BASE-15 | pass | killed nothing |
| BASE-16 | pass | ## Reuse; capabilities.md line added |
| BASE-17 | pass | nothing installed (shellcheck absent → not-run) |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes created at start, progress lines per step |
| BASE-22 | pass | new setting `prefer_newest_install` documented in defaults + README; env `VR_IDE_NEWEST_EXEC`, `VR_INSTALL_PROC` documented in code |
| BASE-23 | pass | entry paths: start, Reload, running notice, install.sh (shadowed / not / --no-desktop / missing binary) each covered |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | rustfmt --check on changed .rs, bash -n; clippy/cargo fmt deferred to the gate (USER-20) |
| BASE-32 | pass | D116 reload protocol unchanged (probe still runs on the new target); D-WS2-25 implemented |
| BASE-34 | pass | COST-8 guard denied a python heredoc edit and a backtick echo: used Edit / quoted heredoc instead |
| BASE-35 | pass | USER-4 / USER-20 rows below |
| BASE-36 | pass | scope change came from the leader (D-WS2-25), applied as given; deviations listed under Decisions |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-46 | pass | harness rerun after the last install.sh edit |
| BASE-48 | pass | no claim about this machine beyond what was read (/usr/share entry content) |
| BASE-52 | pass | ctime-vs-mtime and install-location-only are recorded for the leader, not silently decided |
| BASE-54 | pass | scratch only in the session scratchpad (fi/) |
| COST-1 | pass | cargo check via run-heavy.sh |
| COST-2 | pass | developer checks only |
| COST-3 | pass | no polling |
| COST-8 | pass | batched reads; Write once per new file |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set named above |
| COST-16 | pass | cargo output filtered |
| COST-31 | pass | ## Self-review |
| COST-37 | pass | worktree target dir, sequential checks |
| COST-38 | pass | batch mode: queued checks only, no tests |
| COST-39 | pass | harness processes exited |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings … vr-ide adapts instead" | pass | nothing run against the real ~/.local or /usr; tests use temp HOME, fake XDG_DATA_DIRS and fake /proc; install.sh only writes the user's own entry through vr-ide's flag; the binary side only execs/reads |
| USER-20 "Rust builds never run in parallel and never per task … each task may run ONE queued compile check" | pass | 2 run-heavy cargo checks (the scope change allowed one more); no cargo test/clippy/fmt |

n-a: BASE-2 (no API contract) · BASE-8 (no new dependency) · BASE-13 (no shared env) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-33 (no system state changed) · BASE-37 (root cause given by the leader and confirmed in code above) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no sign-in) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no client flow) · BASE-45 (no AC list) · BASE-47 (no computed value shown) · BASE-49 (code learned from source) · BASE-50 (developer) · BASE-51 (no experiment on project files) · BASE-53 (no stored value with reset) · BASE-55 (no new screen; one notice text)
n-a: COST-4 (no suite) · COST-5 (no browser/server) · COST-6 (no UI sweep) · COST-7 (no API/DOM read) · COST-11 (no e2e) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-13 (scratch harness) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no long run) · COST-25 (no load) · COST-26 (no screens) · COST-28 (no flake) · COST-30 (reviewer rule)

## Fix round 1
- progress: review read; newest.rs Trust/private_group/Found(O_PATH)/execveat/ancestor chain + reload_choice base; tests updated; install.sh wording; builds.rs assertion

Review: review_FU-INST.md (CHANGES_REQUESTED, 4 findings) on f912340. All four fixed on top, no commit.

1. [blocker] umask 0002 — `newest.rs`: new `Trust { uid, private_gid }`, `Trust::current()` (getuid/getgid + `/etc/group`, `/etc/passwd` read as text), pure `private_group(group, passwd, uid, gid)`: group named like the user, no listed members, no other user with it as primary gid, gid listed once; users/groups not in the files (LDAP) → not private (group write stays refused). `Trust::allows(owner, gid, mode, dir)`: owner root or uid; other-write refused (except a sticky folder); group-write only for the private group (or a sticky folder). On this machine: `~/.cargo`, `~/.cargo/bin`, `~/.cargo/bin/vr-ide` are 775 vu-dev:vu-dev, group `vu-dev:x:1000:` with no members, only vu-dev has primary gid 1000 → accepted. Tests: `only_trusted_executable_files_are_candidates` (0775 accepted with the private group, refused for a shared/other group, 0777 refused even in the private group), `the_private_group_is_named_like_the_user_and_has_no_one_else`, `trust_allows_root_or_the_user_and_sticky_folders`.
2. [major] reload — `reload_choice(prefer, loc, installed, base: Option<Stamp>, cands)` = `newer_than(base, cands).unwrap_or(installed)`; `reload_target` takes `base` = stamp of the file at the installed path, else the running file (`/proc/self/exe`). Never moves to an older/equal install. Test `the_reload_starts_only_a_strictly_newer_install`: installed path absent from cands + older package → stays; tie → stays; no base → stays.
3. [minor] install.sh — message now "(in an older vr-ide, IDE: Reload restarts <exe> itself)"; main advice stays quit + start from the menu (true for 0.1.0 and for new builds). builds.rs assertion updated.
4. [low] TOCTOU — `trusted(path, &Trust) -> Option<Found>`: canonicalize, then every ancestor from the file's folder up to `/` must pass `Trust::allows` (symlink_metadata, dir), then `open(O_PATH|O_CLOEXEC|O_NOFOLLOW)` and `fstat` on that fd for type/exec bits/owner/mode/ctime/dev/ino. `Found` keeps the `OwnedFd`; `start_target` returns `Found`; `exec(&Found, argv0, args)` does `syscall(SYS_execveat, fd, "", argv, envp, AT_EMPTY_PATH)` (libc, already a dependency; SAFETY comment) with the environment minus any old guard plus `VR_IDE_NEWEST_EXEC=<pid>`. The file run is the file checked. Reload still passes a path to the existing `request_with` (probe + spawn/exec); that path is safe because the whole folder chain is checked (only root/the user can swap a component). Tests: a 0777 folder two levels up → untrusted; with sticky 1777 → trusted; 0775 folder above → only with the private group.
   protected_hardlinks: `/proc/sys/fs/protected_hardlinks` = 1 here, so another user cannot hard-link `/usr/bin/vr-ide` to bump its ctime. With it 0 that link could make an older trusted install look newest (a forced downgrade, not running another user's code); the binary does not check this sysctl. Recorded, not handled.
README "Which vr-ide runs": trust wording updated (folders up the path, sticky, private group, never older).

Commands:
```
bash -n scripts/install.sh → sh-ok
rustfmt --edition 2024 newest.rs newest_tests.rs main.rs builds.rs → done
run-heavy.sh cargo check --workspace --all-targets (fix-round allowance, 3rd total) → Finished `dev` profile [unoptimized + debuginfo] target(s) in 13.46s, no warnings
```
Tests not run (USER-20 batch). Related set for the gate: `cargo test -p vr-ide newest_tests`, `cargo test -p vr-remote builds::tests::install_names_running_instances_of_another_binary` (+ the other `install_` tests), clippy (new `unsafe` block in newest.rs::exec).

Files changed in this round: crates/vr-ide/src/newest.rs, crates/vr-ide/src/newest_tests.rs, crates/vr-ide/src/main.rs, scripts/install.sh, crates/vr-remote/src/builds.rs, README.md.

Fix-round rule rows (changes against the table above): BASE-3 pass (test 199's wrong expectation replaced by private/shared group cases; still not run, per USER-20) · BASE-9 pass (fd-checked exec, full folder chain) · BASE-23 pass (reload path with an untrusted/missing installed path now covered) · USER-20 pass (one queued cargo check in this round, the allowance) · COST-9 pass (nothing left running).
