# Review S2-2 — remove plain `/ssh` (commit 9f0d1ce1, base 239f4861)

Tools available: Read, Bash (read-only git/grep), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-term/src/marker.rs:1, types.rs:198-215, terminal.rs:176-177/230/397/456/620-624/983-1020, lib.rs:8, tests/marker.rs, tests/attach.rs:319-328 — USER-22: the LocalCommand login-marker machinery is still there
Scenario: the board row removes "LocalCommand marker/Nonce". The vr-ide half (Nonce, local_command, marker()) is gone, but the PTY side that only served it stays: `MarkerScan`, `SpawnExtras.marker` (with its secret-hiding Debug impl), `Terminal::marker_seen`, the scan in both spawn paths and the read loop, and two test files that still hold the retired tag `7717;vr-ide-ssh`. After this diff no caller sets `marker: Some(..)` (only `remote/mod.rs:653` builds SpawnExtras, without a marker), so this is dead code kept for a removed feature, plus mentions in tests. USER-22 does not allow either. The developer's grep list had no `marker` / `vr-ide-ssh` term, so the grep missed it.
Fix: remove `marker.rs` and `mod marker`, the `marker` field and its Debug line in `SpawnExtras` (the derived Debug then fits), the `marker_seen` field/fn and the `scan` plumbing in `terminal.rs`, `tests/marker.rs`, and `attach_scans_for_the_marker` in `tests/attach.rs`. This touches crates/vr-term, which is outside the row's file list, so the leader needs to widen the scope (as D-SSH2-7 did) or move it to its own follow-up row before S2-24. Add `marker`, `vr-ide-ssh`, `7717` to the AC-14 grep.

[minor] crates/vr-ide/src/links.rs:471,476 — stale "remote and ssh tabs returned above". The ssh-tab check was removed; the comments should say "remote tabs returned above".

[minor] crates/vr-ide/src/terminal_full_tests.rs:3 — "The FR-25 path (`ssh_view`) draws it" names the removed feature. Fix: "`ui::ssh_view` draws it".

[minor] crates/vr-ide/src/ui/ssh_view.rs (module name), i18n `terminal.ssh_one_notice` / `terminal.ssh_notices` — after this diff they serve the generic f11 full-screen view only, but the names still say ssh. Fix: rename them to `full_view` / `full_one_notice` / `full_notices`, here or in S2-16 (which already edits ui/ssh_view.rs). The leader decides which.

[minor] crates/vr-ide/src/lib.rs:116-117 — the `mod ssh_tests;` line was removed but its `#[cfg(test)]` was left, so `mod syntax_tests` now has two `#[cfg(test)]` lines. Fix: drop one.

[minor] crates/vr-ide/src/commands/completion.rs:31-32 — the doc comment was cut mid-sentence ("…and where it comes from" followed by an empty `///`). Fix: "One candidate: the whole input it puts in place and its row label."

[minor] crates/vr-ide/src/commands/terminal.rs:1786 / 2010 — `drag_tab_to` still returns `bool`, but its only caller now ignores the result (the diff left it unused, BASE-1). Fix: return `()`.

[minor] docs/remote.md:233 — "`ssh://bob@H`, `-l bob h` and `bob@h` are one target": `-l bob h` was the syntax of `ssh-recent` lines, and `remote-recent` can no longer hold it. Fix: drop `-l bob h`.

[minor] packaging/get/RELEASING.md:56 ("SSH sessions and workspaces") and crates/vr-ide/Cargo.toml:81 ("SSH sessions") still describe the removed feature. Cargo.toml is on S2-23's file list; RELEASING.md is on no row. Fix: add RELEASING.md to S2-23, or fix both here.

[minor] /remote interim state (brief point 4) — `host_rows(app, config_hosts, …)` now always gets `&[]` from `slash.rs:579`. As a result: the `ssh.row_config` row is unreachable outside tests; `rconnect.no_hosts` says "no hosts in ~/.ssh/config" even when the user has hosts; `docs/keymap.md:77` still says the list shows the `~/.ssh/config` hosts; and the doc comments of `remote/mod.rs:405-408` and `commands/remote.rs:75` still talk about config hosts. This is acceptable only because S2-3 deletes all of it and comes before any release (plan: no release tag in the S2-3…S2-19 span). Make sure no tag is cut between the S2-2 merge and S2-3. If S2-3 slips, this becomes a major (a misleading hint and a lost feature).

[minor] crates/vr-ide/src/ssh/tests.rs:98-105 — `Target::words` has no case for a v6 address without a port (`[::1]`, `u@[::1]`). This is a behaviour change: the old `Line::parse` refused `[::1]` (NotValid), while `words()` now accepts it and passes `::1`. That is harmless and argv-safe, but it is untested. Fix: add `words("[::1]") == ["::1"]` and `words("u@[::1]") == ["u@::1"]`.

## Rulings on the brief's points
1. remote_guard: the change makes the guard stricter and is correct. The `home_ssh` exemption existed only because the plain `/ssh` tab ran in the local home in `Layout::Home`. After the removal, nothing legitimate starts ssh there: the connect's master and login tab run in the state folder (`SshEndpoint.cwd`, which is under `own_real`). The old negative assertion `!has("started ssh -V")` was turned into a positive one, so both oracles (the spy log and the live-child scan) now report ssh in the home. No assertion was loosened. The guard was compiled but not run. Per the repo rule it runs in the batch gate, and S2-24 re-points it.
2. `Target::words`: the only caller is `remote/connect.rs:435`. It is argv-safe. `parse_plain` requires the user to start with an alphanumeric, `.` or `_` and the host to start with an alphanumeric; a v6 address is hex/`:`/`.` only; the port is 1-65535 digits without a leading 0. So no word can start with `-` except vr-ide's own `-p`, which is not on vr-remote's FORBIDDEN list. Its output matches the old `migrate()` output for `host:port`. The test gap is noted above.
3. i18n: every removed key has no reader left (checked by grep, and `every_english_entry_is_used` per the notes). The kept keys `ssh.row_recent/row_connect/error/err_not_valid`, `rforget.ask_ssh/recent_failed/row_remote/ask_saved_remote` and `terminal.ssh_*` each have a reader. `ssh.row_config` has a reader that can no longer be reached (see the /remote point above). vi and en change the same keys, and both `ask_saved` texts were reworded.
5. USER-22 hits listed in the notes: vr-remote `argv.rs` LocalCommand/PermitLocalCommand stays (it is the SSH-workspace deny-list, not the removed feature). `ui/ssh_view.rs` is a minor, named above. links_tests / cleanup tests that name a program called `ssh` are fine (a user typing ssh in a shell). `remote_connect_tests.rs` `ssh:` is fine (the backend path). The vr-proto/vr-server `Nonce` is the helper protocol's own type, unrelated. New hits: the vr-term marker (major), links.rs, terminal_full_tests.rs, docs/remote.md, RELEASING.md.
6. Callers through a string: `ssh.connect` had no default key; a user keymap that names it gets the normal unknown-command warning (vr-config `UnknownCommand`). A user settings.toml with `ssh_fullscreen` gets an "unknown setting" warning, not a load failure. Session files never saved plain ssh tabs (`kept_terminals` excluded them). Nothing reads `ssh-recent` any more; the leftover file on disk is inert (SEC-S2-26 asks for exactly that). The `place_table` rows and `place_audit` counts were updated.
7. USER-5: no key was freed or bound; keymap.toml is unchanged.

## Files read
- full diff 239f4861..9f0d1ce1 (all 51 files: stat, plus the hunks of ssh/mod.rs, ssh/remote_recent.rs, ssh/tests.rs, remote/{connect,forget,mod}.rs, remote_forget_tests.rs, commands/{slash,completion,palette,terminal,registry,mod}.rs, ui/{palette,ssh_view}.rs, links.rs, reload.rs, session.rs, places.rs, app.rs, lib.rs, place_table.rs, place_audit_tests.rs, dialog_tests.rs, desktop_tests.rs, remote_lifecycle_tests.rs, remote_terminal_tests.rs, slash_tests.rs, i18n/{en,vi}.toml, vr-config/*, docs/*, tests/remote_guard.rs)
- callers/contracts: remote/mod.rs:395-500 (host_rows), commands/remote.rs:70-140, vr-remote/src/ssh/argv.rs:1-100, vr-config/src/settings.rs:55-240, links.rs:440-480, remote_guard.rs Home-layout tests (2560-2680, 3740-3800) and sweep_slash, vr-term marker sites (grep)
- base: old ssh/args.rs (destination, Line::parse, migrate, quote), old ssh/recent.rs lock helpers (diffed against the moved copies: identical)
- notes 04_dev_S2-2.md, board rows S2-2…S2-24, D-SSH2-7, SEC-S2-26, AC-14, user-rules USER-5/21/22

## Rule check S2-2
| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | `git grep` for ssh.connect, ssh_fullscreen, `/ssh`, ssh-recent, the removed [ssh]/completion/rforget keys, SshSlot, ssh_hosts, ssh_listed, PLAIN_SSH: zero hits outside vr-remote's deny-list |
| SEC-S2-26 | pass | ssh is started only by vr-remote `SshEndpoint::command` / `find_ssh` (via remote/connect.rs); no command, slash word, palette row, completion, key, reload or session path starts ssh; nothing reads ssh-recent; a removed command id in a user keymap gets the UnknownCommand warning |
| USER-5 | pass | ssh.connect had no default key; keymap.toml untouched; nothing rebound |
| USER-22 | fail | vr-term LocalCommand marker plumbing and its `vr-ide-ssh` tests left (major finding); stale mentions in links.rs, terminal_full_tests.rs, docs/remote.md, RELEASING.md (minor findings) |
| USER-21 | pass | added lines reuse neutral placeholders already in the tree (`bob@h`, `devbox`, `web1`, `/srv/*`, `theirs.example.com`); `.ai-dev-team/local.md` has no `## Private terms` section, so the measurable grep has no list to run; the removed README text took a real-looking domain with it |
| BASE-32 | pass | D-SSH2-7 reading A followed (only plain-ssh lines in remote/{connect,forget,mod}.rs and the listed tests); the files the decision keeps off limits (commands/explorer.rs, vr-git, vr-remote, git.rs, commands/remote.rs, ui/remote_view.rs) are untouched; the deviations (README, docs/remote.md, comment-only edits) are removals that USER-22 requires |

CHANGES_REQUESTED

## Re-check fix round 1 (diff 9f0d1ce1..cb89f28f, commit cb89f28f)

Earlier findings:
- [major] vr-term login marker: closed. `marker.rs`, `mod marker`, `SpawnExtras.marker` with its hand-written Debug (now derived), `marker_seen`, the `scan` argument of `start_io`/`read_loop`, the read-loop scan and flush, `tests/marker.rs` and `attach_scans_for_the_marker` are all removed. The read loop is now `parse(&buf[..n]); mark_dirty()`, which is the old no-marker branch unchanged. `git grep 7717|vr-ide-ssh|marker_seen|MarkerScan` finds nothing outside vr-proto.
- `crates/vr-term/tests/withheld.rs`: it only keeps an existing test. It is the old `withheld_variables_do_not_reach_the_child` from tests/marker.rs, byte for byte, minus `marker: None` and the unused `wake`, plus the two helpers it needs (`all_text`, `wait_until`). Its oracle is unchanged.
- `..Default::default()` dropped in remote/mod.rs:653: safe. `SpawnExtras` now has exactly two fields (`env_remove`, `hosts_programs`), both set explicitly, with the same values as before. A field added later would fail to compile, not silently default.
- vr-proto / vr-server `marker` / `Nonce` / `MarkerScanner`: still only the helper protocol's own start-line marker (vr-proto/src/marker.rs, its codec/golden tests, vr-remote session.rs, vr-server conn and tests). None of it is the removed feature.
- Minors closed: the links.rs comments, the terminal_full_tests.rs header, the doubled `#[cfg(test)]`, the `Cand` doc comment, `drag_tab_to` returning `()`, docs/remote.md `-l bob h`, RELEASING.md and Cargo.toml wording, the `words("[::1]")` / `words("u@[::1]")` cases, `rconnect.no_hosts` in en and vi (both now say no recent remote workspaces), the docs/keymap.md:77 row, and the `host_rows` doc ("the given config hosts", which is true for a parameter).
- `ui/ssh_view.rs` and the `terminal.ssh_*notice*` renames moved to S2-16 under D-SSH2-9: accepted.

New findings:

[major] crates/vr-ide/src/slash_tests.rs:210-219 — USER-22 / plan P10: `the_plain_ssh_word_is_not_a_command_name` is a retired-name check in a test
Scenario: the test names the removed command in its own name and checks `"ssh"` / `"ssh "` against the registry. It also builds the slash form as `format!("{}ssh", '/')`, which the notes describe as "built without the literal slash-ssh text": the string is put together so that the AC-14 grep (`/ssh`) cannot find it. USER-22 forbids retired-name lists and any mention of the removed feature in tests, and plan P10 says "no removed names in tests". Hiding a mention from the grep that enforces the rule is worse than a plain mention. The test also proves nothing new: `registry_has_the_phase_1_commands_once` (slash_tests.rs:61-88) already requires the exact command set (`names.len() == want.len()` plus each name once), so a returning `ssh` row already fails there.
Fix: delete the test. AC-14 stays qc's grep (P10).

[minor] docs/remote.md:77 — the doc still quotes the old hint: "With no hosts configured the list says "no hosts in ~/.ssh/config; type user@host"". The text changed in this round, so this quote is now false.
Fix: "With no recent remote workspace the list says "no recent remote workspaces; type user@host"." (One line. S2-23 rewrites the page later, but this round made it wrong.)

[minor, note] crates/vr-ide/src/commands/remote.rs:72-75 — the doc comment still says "a known host (a config host or a recent remote workspace)". The file is off limits for S2-2 and S2-3 deletes it, so nothing to do here. Listed so S2-3 does not miss it.

## Files read (re-check)
- `git diff 9f0d1ce1..cb89f28f` (all 21 files); `04_dev_S2-2.md` `## Fix round 1`; old `crates/vr-term/tests/marker.rs` at 9f0d1ce1 (helpers and the withheld test); `crates/vr-term/tests/common/mod.rs` (`opts`, `screen`); `slash_tests.rs:60-88`; `slash.rs:376` (`lookup`); `docs/remote.md:70-80`; `git grep` for 7717 / vr-ide-ssh / marker_seen / MarkerScan / `SpawnExtras {` at cb89f28f.

## Rule check S2-2
| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | no removed command, key, setting or i18n key name in source, i18n or docs; `rconnect.no_hosts` reworded in en and vi (the docs/remote.md:77 quote is a minor) |
| SEC-S2-26 | pass | unchanged from round 0: ssh is started only through vr-remote `SshEndpoint`; the marker path is gone from vr-term |
| USER-5 | pass | no key touched |
| USER-22 | fail | slash_tests.rs:210-219 adds a retired-name test whose slash form is built to dodge the AC-14 grep (major); the vr-term marker leftovers are closed |
| USER-21 | pass | added lines use only `bob@h`, `u@[::1]` and `::1`; no private names |
| BASE-32 | pass | D-SSH2-9 followed: vr-term, RELEASING.md and Cargo.toml edited; the ssh_view rename left to S2-16; commands/remote.rs and the other off-limits files untouched |

CHANGES_REQUESTED

## Re-check 2 (b510f533)

Earlier findings:
- [major] slash_tests.rs retired-name test: closed. `the_plain_ssh_word_is_not_a_command_name` is deleted (11 lines removed, nothing else changed in the file). `registry_has_the_phase_1_commands_once` (slash_tests.rs:61-88) still pins the exact command set.
- [minor] docs/remote.md:77: closed. The line now reads "With no recent remote workspace the list says "no recent remote workspaces; type user@host"", which matches `rconnect.no_hosts` in i18n/en.toml:783.
- The commit changes only those two files. Nothing else changed.

New finding (from the requested `git grep` of tests at HEAD b510f533):

[major] crates/vr-ide/src/empty_workspace_tests.rs:208-209 — USER-22: the test still names the removed `/ssh` command.
```rust
// Commands that would end the test process or wait on a real network.
if matches!(c.name, "q" | "q!" | "ssh") {
```
Scenario: `/ssh` is gone from `SLASH_COMMANDS` (slash.rs registry, now `remote`/`q!` and the rest), so the `"ssh"` arm can never match. It is a leftover from 7e0f00ab that names the removed feature in a test, and "or wait on a real network" in the comment only explained that arm. The test builds `/{name}` with `format!`, so the AC-14 `/ssh` grep does not find it. USER-22 forbids any mention of the removed feature, and plan P10 says "no removed names in tests".
Fix: `if matches!(c.name, "q" | "q!") {` and change the comment to `// Commands that would end the test process.` Nothing else changes, because the loop already runs `remote` with no argument and with sample arguments.

Other hits checked and left alone, because none of them names the removed command: dialog_tests.rs:1342 (the live `remote.*` commands), session_tests.rs:690 (the session file never holds "ssh", a live privacy check), remote_guard.rs, and the vr-remote fake-ssh tests (the ssh binary). The "retired" hits in place tests are about the S12 fence and place ids, which have nothing to do with this feature.

## Files read (re-check 2)
- `git show b510f533`; `04_dev_S2-2.md` `## Fix round 2`; i18n/en.toml:783 (via grep); `git grep` of tests at HEAD for `"ssh"`, `/ssh`, `{}ssh`, retired; empty_workspace_tests.rs:195-225; dialog_tests.rs:1335-1375; session_tests.rs:655-692; slash.rs registry names; slash_tests.rs:60-90.

## Rule check S2-2
| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | the `/ssh` grep finds nothing; the docs/remote.md:77 quote matches en.toml:783 |
| USER-22 | fail | the slash_tests retired-name test is deleted, but empty_workspace_tests.rs:209 still skips `"ssh"` (a dead entry naming the removed command; major) |
| BASE-32 | pass | b510f533 changes only slash_tests.rs and docs/remote.md, both in scope; no off-limits file touched |

CHANGES_REQUESTED

## Re-check 3 (0c1d515d)

Earlier finding:
- [major] empty_workspace_tests.rs:208-209: closed. The skip is now `matches!(c.name, "q" | "q!")` and the comment reads "Commands that would end the test process." Nothing else in the file changed.

The 8 extra edits. Each one is correct and changes no behaviour:
- remote_connect_tests.rs:906: the assertion now matches `rconnect.no_hosts` (en.toml:783). The test was stale after round 1, so this is a test fix, not a behaviour change.
- ssh/mod.rs `Target::is_alias` and its 2 assertions: no caller is left (git grep finds nothing). Removing them is dead-code removal under D-SSH2-11.
- place_audit_tests.rs:1173 `ssh/remote_recent.rs`: `ssh/` is a LOCAL_STATE prefix, so the assertion keeps its meaning and no longer names a deleted file. The comments at :94 and :217 are true: reload.rs:271 returns `Idle` for `connect_login` and remote tabs, and links.rs:456 returns for `is_remote()`.
- The comments in app.rs:1424, commands/terminal.rs:1800, reload.rs:257, session.rs:16, ui/mod.rs:54 and ui/terminal_view.rs:387/499 are wording only and each one is accurate: `full_screen` is f11-only, and reload's `Idle` covers exited, login and server tabs.
- docs/remote.md:76: accurate.

Kept-hits list: I checked every item and agree with the developer on each. `MAX_SESSIONS` has no reader now, but plan-ssh2 and spec :65 keep it for the new connection limit, as the brief says. vr-term `hosts_programs` is still set by remote/mod.rs:655. The `[ssh]` i18n keys and `ui/ssh_view.rs` fall under D-SSH2-9 / S2-16. The config-host rows fall under D-SSH2-11 / S2-3.

New finding, from one case-insensitive `git grep ssh` of the whole tree at 0c1d515d (164 files, `.ai-dev-team/` excluded, every hit outside the SSH-workspace / ssh-binary / D-SSH2-9 / D-SSH2-11 groups read):

[major] docs/keymap.md:235 — USER-22: the Terminal row of the key table still describes the removed plain ssh tab in two places
Scenario: the row says "After the program exits, `enter` starts a new shell in the tab (an SSH tab connects to the same target again)" and "a terminal running ssh (an SSH tab, or `ssh`, `mosh`, `docker`, `kubectl` typed in it) or on an SSH workspace opens URLs only".
- At 239f4861 the Enter-reconnect was `super::ssh::reconnect` for `tab.ssh` (base terminal.rs:1660-1662: "A plain ssh tab ... reconnects"). That code is gone. Today Enter on an exited server tab runs `restart()` → `spawn_remote`, which starts a new shell on the server (terminal.rs:1076-1088). It does not connect to a target again.
- The second sentence lists "an SSH tab" apart from "on an SSH workspace". That separate "SSH tab" is the removed tab kind.
- So the user docs name the removed feature and promise a behaviour that no longer exists.
- The developer's sweep missed it because the row is a single 2,000-character table line. docs/keymap.md is already in this task's scope (its :77 and :176 lines were edited).
Fix:
- Change "(an SSH tab connects to the same target again)" to "(a terminal of an SSH place starts a new shell on its server, in its start folder)", or drop the parenthesis.
- Change the link clause to "a terminal running `ssh`, `mosh`, `docker` or `kubectl`, or one on an SSH workspace, opens URLs only". This matches README.md:702.

No other leftover. Hits I checked and left alone:
- `SSH tab` in remote/lifecycle.rs, remote_*_tests.rs, session_tests.rs and search_tests.rs. These are the SSH place's main tab (`TermRole::SshMain`) or an editor tab of an SSH place.
- README.md:702 and links.rs:15/152-156/462: the ssh binary typed in a local terminal.
- vr-term types.rs:200, terminal.rs:388 and tests/alt_exit.rs:90: `hosts_programs`, which is still live.
- vr-proto/vr-remote `Nonce`/marker: the helper protocol.
- vr-remote argv.rs `LocalCommand`: the deny-list.
- docs/remote.md:225 `Host` of `~/.ssh/config`: a typed alias still resolves through ssh.
- `places.rs:30` `"(ssh)"`: the NO_TARGET label.
- cleanup/docker/vr-git/vr-server ssh strings: not this feature.

## Files read (re-check 3)
- `git show 0c1d515d` (12 files); `04_dev_S2-2.md` `## Fix round 3`; decisions.md D-SSH2-9 and D-SSH2-11
- callers and contracts: reload.rs:262-285, links.rs:445-485, commands/terminal.rs:1060-1100 and 1385-1395, ui/ssh_view.rs (grep), place_audit_tests.rs:80-100, dialog_tests.rs:1336-1362, commands/palette.rs:76-90, vr-term types.rs:195-205, remote/mod.rs:645-662
- base 239f4861: commands/terminal.rs restart and :1660 reconnect, links.rs ssh lines, ssh/mod.rs and commands/ssh.rs `MAX_SESSIONS`
- the whole-tree `git grep -Ii ssh` (excluding `.ai-dev-team`), plus targeted greps for the removed-feature terms; i18n/en.toml ssh lines; README/docs/packaging/scripts/CI ssh lines; plan-ssh2 and spec :65 for MAX_SESSIONS

## Rule check S2-2
| Rule | Result | Evidence |
|---|---|---|
| USER-22 | fail | empty_workspace_tests and the 8 sweep edits are clean, but docs/keymap.md:235 still describes the removed plain ssh tab and its Enter-reconnect (major) |
| AC-14 | pass | git grep for ssh.connect, ssh_fullscreen, `/ssh`, ssh-recent, ssh_recent, ssh::args, ssh::config, ssh/config.rs, SshSlot, is_alias, marker_seen, vr-ide-ssh, PLAIN_SSH, full_ssh, FR-25 finds nothing outside vr-proto/vr-remote's own protocol and deny-list |
| BASE-32 | pass | 0c1d515d touches only files on the row or under D-SSH2-7 reading A (comments and docs that USER-22 requires); commands/remote.rs, commands/explorer.rs, vr-remote and vr-git are untouched; the config-host rows are left for S2-3 under D-SSH2-11 |
| BASE-16 | pass | no code added; the commit only removes code and rewords text |

CHANGES_REQUESTED
