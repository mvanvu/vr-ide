# Review S15 — Forget SSH target (code + security)

Verdict: **CHANGES_REQUESTED** — runtime: pending gate (batch mode, nothing run; judged by reading).
Diff: `git -C .claude/worktrees/s15 diff d7ff9cd..8f422bd` (commit 8f422bd).

## Findings

[major / security medium] crates/vr-remote/src/ssh/scripts.rs:96 — the uninstall deletes `install-id` that every other client of that server account still uses (CWE-672)
Scenario: window B (or vr-ide on a second machine) has a live place on the same server account, under the same target or another alias. Window A runs Forget on it. The script removes `vr-server`, `install-id` and any `.vr-server.tmp.*` file. When B's link drops, B's supervisor reconnects, re-uploads the helper, and the helper writes a new random `install-id`. B's reconnect then stops with "Not the Same Server" against the real server. The identity guard gives a false alarm and teaches the user to click past it. An upload by B in progress at that moment also fails, because its temp file is deleted. Docs (remote.md "other workspaces and windows are untouched") and AC-S7 ("a running vr-ide window of another place is untouched") break. This is the developer's known limit 2, and it needs fixing now.
Fix (cost of each): (a) recommended, S: keep `install-id`, because it is the server's identity marker, not a credential. Drop `rm -f -- "$D/install-id"` and `"$D"/.install-id.*` from the script. The install folder then stays with that one 16-byte file. Update the docs, the `ask_helper` text and the script test. (b) M: before any removal, the script also skips the uninstall while a `vr-server` from `$D` runs (`ps -o args= -u "$U"`). This covers only live clients, not a second machine that is offline. (c) Ask the user (D126 reading).

[major] crates/vr-ide/src/remote/forget.rs:243-252 (`recovery_files` / `known_server`) — a restored place that never connected skips its recovery copies without saying so
Scenario: vr-ide crashed with unsaved server buffers. On the next start the session restores `bob@h` as disconnected, and the user runs Forget. `known_server` is false, so no copies are listed and none are deleted. The question and the notices say nothing about them, and the `ssh-<host>-<hash>@…` copies stay. AC-S7 says "its recovery files are gone (after confirm)". This is the most common Forget case (an old section). It is the developer's known limit 1, and the user must be told now.
Fix (cost of each): (a) S: when `!known_server`, add a question line and a notice: "recovery copies of {target} cannot be identified while it is not connected; connect and Forget again to delete them". Add the same to the docs, plus a test with such a copy present. The leader records the AC deviation. (b) M: store the server host and the install id in the `[[ssh]]` entry (session.rs `SshSection`, S11's format; SEC-R9 already describes this for the old window). The prefix is then known at restore and the copies can be listed.

[minor] crates/vr-remote/src/ssh/scripts.rs:96 — prints `vride1: ok` while helper files remain
Scenario: with `VR_SERVER_LOG=1` the log rotates to `log.1` (vr-server/src/log.rs:105). The script never removes `log.1`, so the version folder and the install folder stay, and the notice says "helper removed". A failed `rm` of `vr-server` is not checked either.
Fix: add `"$v/log.1"` to the `rm`. After the `rm`, run `[ -e "$v/vr-server" ] && exit 46` (or print a `partial` tag) so that `helper_failed` is shown. Extend the script test.

[minor] crates/vr-remote/src/ssh/scripts.rs:96 — the version-folder pattern `*-????????????` is any 12 characters, not `<ver>-<12 hex>` as documented
Scenario: `remote.install_dir = /home/bob` passes `InstallDir::parse` and `c`. A user folder `~/backup-202612011200/` that holds files named `vr-server` and `log` loses both.
Fix: use `*-[0-9a-f][0-9a-f]…` (12 classes; this keeps the script character rules). Add a test case with a non-hex folder.

[minor, uncertain: depends on the OpenSSH version] crates/vr-ide/src/ssh/args.rs:412-427 `Line::reaches` — does not follow OpenSSH's precedence rules
Scenario: OpenSSH keeps the first value it gets: a `-l` before the destination beats `user@`, and the first `-p` wins. The code prefers the destination's user and the last `-p`. So forgetting `bob@h` removes the line `-l alice bob@h` (which goes to alice@h) and keeps `-l bob alice@h` (which goes to bob@h).
Fix: resolve user and port in option order, first value wins, the same way as ssh. Add both lines to `forget_recent_entries_match_the_target_however_written`.

[minor] crates/vr-ide/src/remote/lifecycle.rs:859-863 via forget.rs:132 — Forget closes modified buffers with no Save option and no recovery copy
Scenario: unsaved edits on a live place are lost on Forget. Disconnect, by contrast, offers Save all, and its Discard keeps a recovery copy. The question does say "unsaved changes are not kept", so the user confirmed it. This is a design note.
Fix (option): when `counts.unsaved` is not empty, offer Save all / Forget / Cancel, or refuse Forget until the files are saved or closed.

[minor] crates/vr-ide/src/remote_forget_tests.rs:238 — the `<state>/cm` assertion proves nothing
Scenario: the fake never creates a control folder, so the AC-S7 clause "`<state>/cm/` has no folder for it" is never tested for a master that vr-ide owns.
Fix: name the S10b close test that covers the removal of the control folder, or add one case with a vr-ide-owned socket folder.

Checked with no finding: script quoting (every value is quoted, `$D` uses the InstallDir charset, globs only under `set +f` on quoted prefixes), link refusal (`c`/`w`), no argument from server or user text, channel `ControlMaster=no`/`BatchMode=yes` (the existing `argv::channel`), `-O exit` unchanged, order uninstall → `close_now` → login hang-up (the login tab is in `ws.login_tab` and is hung up last), `UNINSTALL_TIMEOUT` bounds the wait, local deletion limited to listed regular files of this uid in the recovery folder (`remove_file` unlinks a swapped link, does not follow it), Shared kept, session `save_now` off the UI thread, `~/.ssh` not named, Cancel is the default button.
Base fixes: `ai_away_auto_tests.rs` keeps the test's intent (keys in a window with an SSH place active). `team_native_tests.rs` only adds an import path. Fold `end_place_later` → `end_place_then(app, ws, None)`: the only caller is `end_place`, and no other caller is left. All fine.

## Rule check S15
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | files are those of row S15 plus the listed menu, dialog and test fixes |
| BASE-3 | n-o | red/green waits for the gate (USER-20); new tests reference new symbols |
| BASE-10 | n-o | gate pending |
| BASE-16 | pass | reuses `end_place`/`end_later`, `command_place`, `counts_text`, `Runner`, list `store`; `same_place` is new (existing code only compares exact strings) |
| BASE-21 | pass | no secret; BatchMode; vr-ide keeps no passwords |
| COST-38 / USER-20 | pass | one queued `cargo check` in its own target dir; no tests run |
| COST-39 | pass | `Tied` drop ends fake servers and terminals; no real ssh; temp homes |
| USER-4 | pass | forget.rs names no `.ssh`/`known_hosts`/ControlPath; `close` unchanged |
| USER-13 / CLAUDE.md | pass | code decides the place, the helper plan, recent matching and the list of copies; the user answers one Forget/Cancel |
| SEC-R1 | pass | the script runs `w`/`c` before removing anything; a link as install folder is refused (exit 42, tested) |
| SEC-R3 | pass | constant script; the only argument is `dir.arg()`; the builder is tested |
| SEC-R27 | fail | copies of a never-connected place are not deleted and nothing says so (major 2) |
| AC-S7 | fail | majors 1 and 2 |
| SEC-S1..S9 | n-o | not yet defined in 02_threat-model-remote.md (row S14) |

## Files read
crates/vr-ide/src/ai/team_native_tests.rs, ai_away_auto_tests.rs, commands/{dialog,explorer,explorer_menu,remote,ssh}.rs, i18n/{en,vi}.toml, lib.rs, place_table.rs, remote/{connect,forget,lifecycle,mod}.rs, remote_connect_tests.rs, remote_forget_tests.rs, session.rs, ssh/{args,mod,recent,remote_recent}.rs; crates/vr-remote/src/ssh/{install,mod,scripts}.rs; docs/{commands,remote}.md — all read. Followed: argv.rs `channel`, vr-server log.rs/hello.rs (`log.1`, `install-id`), recovery.rs naming, session `SshSection`, `ask_leave`.

## Re-check (fix round 1, 66e31dd on 8f422bd; D209)

Verdict: **APPROVED** — runtime: pending gate (judged by reading; nothing run).

| Earlier finding | Status | Evidence |
|---|---|---|
| major 1: `install-id` deleted | fixed | scripts.rs `UNINSTALL`: `install-id`, `.install-id.*` and `.vr-server.tmp.*` are no longer removed. A `vr-server` of `$D/<version>/` that still runs (`ps -o args= -u $U`, first word compared to the exact path, 3 checks 1 s apart) gives `in-use`/47 and nothing is removed. An unusable `ps` gives 48, nothing removed (fails closed). `Uninstalled::{Removed, InUse}` goes through Backend → `forget::tick` (`helper_in_use` notice). The ask text and docs are updated. Tests: `..._keeps_a_helper_in_use` (stand-in killed and waited by a Drop guard, COST-39) and the rewritten main script test |
| major 2: copies of a never-connected place | fixed | session.rs `SshSection.host`/`install_id` (serde default, skipped when empty); `with_server` keeps only a well-formed pair (32 lowercase hex not all zero, host ≤255 bytes, no control characters); `restore_places` restores them, so `known_server` is true. Only `recovery_prefix` and `git.rs` no-git notice read `host`/`install_id`, and refill overwrites both, so reconnect is unchanged. Old entries: `ask_unmatched` + `recovery_unmatched`, nothing deleted. Tests: `forget_finds_the_recovery_copies_of_a_saved_place_not_connected_yet`, `..._old_entry_...`, `..._keeps_only_a_well_formed_server` |
| minor: `log.1` / rm failures / false `ok` | fixed | `log.*` removed; each `rm` checked (`|| L=1`), then a check that the files are gone; exit 48 → `helper_failed`. Test `..._reports_what_it_could_not_remove` |
| minor: non-hex version pattern | fixed | `version_dir!` = `[0-9]*.[0-9]*.[0-9]*-` plus 12 `[0-9a-f]`, used for both removal and the in-use match. Test `..._leaves_a_home_backup_folder_alone` |
| minor: `reaches` precedence | fixed | args.rs: `Parsed.before`; first value wins (`-l`/`-p` before the destination, then the destination's own, then after); an unparsable first `-p` reaches nothing. Four new lines in the test |
| minor: unsaved buffers | accepted | D209 keeps it; the question names it |
| minor: vacuous `<state>/cm` | fixed | Fake `owned_cm` makes a real vr-ide control folder; the fake `close` removes it as `ControlMaster::close` does (control.rs:203). The test asserts 1 folder before and 0 after |

Script re-read: every value quoted; `${a#"$D"/}` strips only the literal prefix; `*/*/*` excluded; the character rules hold (no `'`, `!`, backslash or newline; covered by `ssh_scripts_obey_the_character_rules`). The new session fields come from a trusted local file: they are validated and used only through `clean()` in the recovery prefix, inside the recovery folder.

New, non-blocking:
[minor] crates/vr-ide/src/i18n/en.toml `helper_in_use` — the notice says "another vr-ide is still using the helper". The in-use check also fires when this place's own helper is still in its shutdown ladder after the ~2 s of checks (procs.rs HUP 1 s + TERM 4 s for a terminal that ignores SIGHUP, while `CLOSE_WAIT` bounds the client side). Outcome is safe (nothing removed); only the text is wrong in that case. Fix (S): word it "a vr-server is still running there (another vr-ide, or this one still ending)", en and vi.

Rule check S15 (re-check): SEC-R27 and AC-S7 move from fail to pass. The other rows are unchanged; SEC-S1..S9 stay n-o.

Files read (this round's diff): scripts.rs, install.rs, ssh/mod.rs (vr-remote); remote/{connect,forget,lifecycle,mod}.rs, session.rs, ssh/args.rs, i18n/en.toml, remote_connect_tests.rs, remote_forget_tests.rs (new tests), docs/remote.md: read. Rustfmt-only hunks (commands/ssh.rs, ssh/recent.rs, ai/team_native_tests.rs, lifecycle.rs) and the four `..Default::default()` lines in session_tests.rs: read, skimmed as formatting only. vi.toml: skipped (same keys as en per notes).
