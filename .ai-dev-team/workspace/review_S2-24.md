# Review S2-24 — guard sweep re-point + ssh source audit

Diff: `git -C .worktrees/s2-24 diff 002706bf 0f1b9d58` (tests/remote_guard.rs, tests/ssh_sources.rs). No suites run.

## Findings

[major] crates/vr-ide/tests/ssh_sources.rs:186-218 (`code_lines`) — a test attribute on a field skips shipped code after that field
Scenario: `#[cfg(test)]` on a struct field or struct-literal field (`ran: Vec::new(),`) has no braces and no `;`, so the skip runs on past the item. It runs through the sibling fields and the closing `}`, and stops only at the next line that opens a brace or ends in `;`. A port of `code_lines` run over the tree shows the audits never read app.rs 183-314 (the App struct and the `RootInfo` header) or app.rs 377-441 (the whole `App::new` literal and the `load_languages` signature). The same happens in git.rs 403-454, vr-remote fs.rs 283-288 and 609-615, vr-server conn.rs 50-60 and 69-77, session.rs 1576-1583 and commands/cleanup.rs 68-75. A `Command::new("ssh-keygen")` or a `known_hosts` write in `App::new`'s initializers passes all three audits. The scanner self-test has no field case.
Fix: when no brace has opened, also end the skip at a line ending in `,`. End it as soon as `depth < 0` (the enclosing block closed). Add self-test cases for a `#[cfg(test)]` struct field and a struct-literal field, each followed by a line that must be kept.

[major] crates/vr-ide/tests/ssh_sources.rs:359-384 — the spawn audit misses the repo's own argv runners (SEC-S2-26)
Scenario: the audit only picks lines with `.command(` and lines where `Command::new(`/`CommandBuilder::new(` and the text "ssh" share one line. `Watchdog::command(&os(&["ssh","-T",h]), …)` (watchdog.rs:218), `prio::command` and `cleanup::cat::command` run any argv, and `::command(` does not contain `.command(`. Programs passed as variables (`Command::new(program)` in links.rs:742, desktop.rs:356 and shim.rs:202) are not seen either. The runtime guard also lets such a spawn through: `ALLOWED_PROGRAMS = ["ssh"]` allows ssh by name with any argv, so "exact counts" holds only for the text the scanner reads.
Fix: (1) add a table of every string literal in shipped code that is `"ssh"` or starts with `"ssh "`. Today there are 2: argv.rs:76 `find_ssh` and links.rs:157 `REMOTE_PROGRAMS`. A new one then fails until it is listed. (2) Also pick `::command(` lines, with table rows for the Watchdog/prio/cat call sites. (3) In `Sweep::alarms`, hold each spied `ssh` argv to the allowed kinds (master `ControlMaster=yes`, channel, `-O check|exit`, `-G`, `-V`), not only the program name.

[major] crates/vr-ide/tests/remote_guard.rs `NoQuestions::master_env` (returns `Vec::new()`) — the SEC-S2-12 env alarm cannot fail in the saved-connection window
Scenario: the fake hands back no askpass variables, so vr-ide never holds any in this window. The env-log and `/proc` environ alarms can only go off if product code makes the names up itself. They cannot see the real leak path: `MasterSpec.env` reaching the process env, a helper PTY or a local terminal. Red proof R1 hard-coded `SSH_ASKPASS=/x` in vr-term, so it does not cover this path.
Fix: in `GuardBackend::questions`, return the real `AskpassQuestions::start(cm_dir)`, or have `master_env` return the four `vr_remote::ssh::argv::ASKPASS_ENV` names with canary values. Then prove it red with a product mutant that copies `spec.env` into `std::env` or into the terminal spawn.

[minor] remote_guard.rs `Sweep::alarms`, `local_doc` branches (spy lines and `/proc` children) — `ssh-keygen` goes unreported in steps with a local document active
Scenario: in the LocalDoc command sweep (every command × 2 args), any local program passes unless it names the server folder. A `ssh-keygen -R …` run there is not reported, although the header says ssh-keygen is always spied. Only the static audit would catch it, and that audit has the gaps above.
Fix: before the `local_doc` `continue`, report a never-allowed list (`ssh-keygen`) in every mode.

[minor] remote_guard.rs `ACTION_ARMS = 9` — the arm count is kept by hand
Scenario: someone adds a 10th `SshAction` with arm `(9, …)` but leaves it out of `ALL_ACTIONS` and does not bump `ACTION_ARMS`. `remote_guard_every_ssh_action_has_a_sweep_case` still passes, so the notes' claim ("a variant left out of ALL_ACTIONS fails the test") depends on that bump.
Fix: add a comment at the `match` saying a new arm needs both the bump and the `ALL_ACTIONS` entry. Or assert that the largest arm index + 1 equals `ALL_ACTIONS.len()` and keep `ALL_ACTIONS` as the only count.

Checked with no finding: (a) sweep shape — every command × {None, Path} × {SshTab, LocalDoc}, the 5 row menus' enabled items, 9 actions × {as is, Enter} × 2 focuses, `src` expanded, the match has no wildcard arm. Decoy and mismatch trap use the existing `step_in`/`finish`. (d) The store-settle and `Focus::Editor` seams only reproduce the event-loop state. (e) The GUARD-FLAKE test and its oracle are not in the diff, and the re-exec exemption needs `VR_IDE_ASKPASS_SOCK`, which the Machine strips. (f) The qp2 step adds one tab, local, with its shell in `panel_folder()`, from both the tab and the `src` row.

## Files read
- crates/vr-ide/tests/ssh_sources.rs (whole), crates/vr-ide/tests/remote_guard.rs (diff hunks; select_at / open_on / expand_at)
- crates/vr-ide/src/ssh_conn/attempt.rs 95-125, 405-470; ssh_conn/model.rs 308-318; supervise/watchdog.rs 211-220; supervise/shim.rs 148-163; links.rs 145-165, 730-750; app.rs 180-184, 374-442; vr-remote/src/lib.rs, ssh/argv.rs (grep); lifecycle_tests.rs 120-140, 325-350
- spec AC-1/13/14; threat model SEC-S2-12/18/25/26; decisions D-SSH2-61; notes 04_dev_S2-24.md; briefs S2-24, S2-24-verify, common

## Rule check S2-24
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | ssh_sources_no_command_slash_word_or_key_names_ssh: all_commands name/title en+vi, SLASH_COMMANDS, Keymap::load(None) bindings, DEFAULT_KEYMAP |
| AC-13 | pass | saved-connection sweeps over every command (both focuses), menu items, SshActions; 30/0 in notes |
| AC-14 | pass | diff adds no removed name (only `src/ssh/` paths match); whole-repo grep is qc's |
| SEC-S2-12 | fail | env alarm in the conn window can't fail: master_env empty (finding 3) |
| SEC-S2-18 | fail | keygen/known_hosts audits skip App::new and other blocks (finding 1); LocalDoc steps don't report keygen (minor 1) |
| SEC-S2-25 | pass | conn window via explorer request → registry → SSH tab; allow-list ssh + re-exec; decoy, mismatch trap; place_audit 22/22 |
| SEC-S2-26 | fail | argv runners and variable programs not seen; runtime allows any ssh argv (finding 2) |
| USER-21 | pass | placeholders only (devbox, bob, devbox-shop); local.md private-terms grep found no terms to match |
| USER-22 | pass | no retired names or strip lists written |
| BASE-3 | pass | red proofs R1/R2 per alarm and audit; the gaps above are not covered by any (findings 1-3) |
| BASE-16 | pass | rig extended; NoSecrets justified (MemoryStore is cfg(test)) |
| BASE-25 | pass | related tests + clippy + fmt recorded in notes |

CHANGES_REQUESTED

## Re-check 1

Fix diff: `git -C .worktrees/s2-24 diff 0f1b9d58 abdc0cc2` (tests only). Line numbers below are at abdc0cc2. No suites run.

Closed:
- F1 is closed. `code_lines` now counts `{([`. A field, literal field, variant or arm ends at its `,` (`starts_item` keeps fn/impl/where commas out), and `depth < 0` ends the skip on the enclosing close and keeps that line. I traced these shapes: a last field with no comma; an arm or initializer with a block; method chains; multi-line arguments; `where` clauses; stacked and multi-line attributes; `#[cfg(test)]` on one line with its item; `pub(...)` qualifiers; field names like `fn_x`/`type_`. Every miss that is left over-reads test code into the audits, so it can only fail the audit and never hides shipped code. A multi-line `#[cfg(all(\n test…` is not detected, which also over-reads. Braces inside strings, raw strings, char literals and comments stay out of `bare`. The self-test covers the field, literal, variant and `where` cases.
- F3 is closed. `master_env` returns the 4 `ASKPASS_ENV` names, and red proof C (a `spec.env` → `std::env` mutant) turns the sweep red.
- Minor 1 is closed. `never_allowed` runs first in every mode, for spy lines and `/proc` children. Red proofs B and B2 cover it.
- Minor 2 is closed. The variants are read from `enum SshAction`, and the test fails closed if a variant gains data.
- F2 parts (2) and (3) are closed: `::command(` rows, whole-name builders, PROGRAMS, and `ssh_kind`.

[major] crates/vr-ide/tests/ssh_sources.rs:507-555 (SSH_WORDS / PROGRAMS) — an ssh path from `find_ssh()` or `SshEndpoint.ssh` reaches an already-listed builder unseen (F2 not fully closed, SEC-S2-26)
Scenario: a new command sets `TermOpts.shell = find_ssh(&path)?` with a target argument, or passes `ep.ssh` (a `pub` field, argv.rs:19). That reuses `find_ssh`, as BASE-16 asks. It adds no `"ssh"` literal, no builder line and no `.command(` line. `CommandBuilder::new(&opts.shell)` (terminal.rs), the shim argv and the opener are already rows, so all 6 audits stay green. The SSH_WORDS doc ("a program passed as a variable … can only be ssh through one of these") is false: the `find_ssh` row lists the literal inside `find_ssh`, not its callers. Only the runtime sweep could catch it, and only on the paths it drives.
Fix: add a table for every shipped line holding `find_ssh(`: the definition at argv.rs:73, connect.rs:93 and attempt.rs:236 (3 lines). Also check `SshEndpoint {` literals (the 2 builders). Make `SshEndpoint::ssh` non-`pub` (a product follow-up with a constructor; the leader decides), or record in decisions that field reads are not audited.

[minor] crates/vr-ide/tests/ssh_sources.rs:551 — SSH_WORDS misses path forms
Scenario: changing `OPENER`, a cleanup category argv or `prog` to `"/usr/bin/ssh"` (or `format!("{dir}/ssh")`) does not match `"ssh"` or `"ssh `. Those values flow into listed variable builders or `Watchdog::command`, so no audit fails.
Fix: also pick literals that end in `/ssh"` or hold `/ssh `. Today this adds no hit beyond the same 2 lines (I checked with grep).

[minor] uncertain — crates/vr-ide/tests/remote_guard.rs:564 / 2072 (`askpass_reexec` exemption) — F3 made this exemption live
Scenario: the canary `VR_IDE_ASKPASS_SOCK` now exists in the window. A leak of `spec.env` into a vr-ide self-spawn (reload.rs `Command::new(&plan.exe)`, which in tests is this test binary, so it has the same inode) is taken for the askpass re-exec, and its askpass variables are not reported. Before the fix nothing in the window could carry SOCK. Whether the sweep reaches a self-spawn depends on how the rig stubs reload, which I have not traced.
Fix: also require the child's parent (`/proc/<pid>/stat` ppid) to be the ssh master (`ssh_master` on its cmdline). Or, in a window where `NoQuestions` never asks, allow no re-exec at all.

Note (not filed): `ssh_kind` keys on one marker word, so `ControlMaster=yes -L …` counts as "master". SEC-S2-13 pins the master argv elsewhere.

## Files read (re-check 1)
- fix diff of tests/ssh_sources.rs and tests/remote_guard.rs; ssh_sources.rs 1-180, 300-430, 640-760 at abdc0cc2; remote_guard.rs 545-580, 785-815, 1985-2110
- vr-remote/src/ssh/argv.rs 12-110; grep for `find_ssh` callers, `.ssh` field reads, ssh path literals, Command aliases; main.rs 237-245
- notes 04_dev_S2-24.md "Fix round 1" and "continue"; threat model SEC-S2-12/18/25/26

## Rule check S2-24 (re-check 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | unchanged; ssh_sources 8/8 (fix1c-ssh_sources.log) |
| AC-13 | pass | remote_guard 30/0 in 775 s (fix1c-guard.log) |
| AC-14 | pass | fix adds no removed name |
| SEC-S2-12 | pass | canary ASKPASS_ENV names in master_env; red C (498 alarms); re-exec exemption minor |
| SEC-S2-18 | pass | code_lines field/literal/variant fix + self-test; never_allowed in every mode, red B/B2 |
| SEC-S2-25 | pass | sweep logic unchanged besides never_allowed first; 30/0 |
| SEC-S2-26 | fail | find_ssh()/ep.ssh route into listed builders unaudited (major above) |
| USER-21 | pass | placeholders only (devbox, s2-24-askpass-canary) |
| USER-22 | pass | ACTION_ARMS removed outright; no retired-name lists |
| BASE-3 | pass | red A, B, B2, C, F1 recorded with restored mutants |
| BASE-16 | pass | reuses ASKPASS_ENV, program_name, alarm rig |
| BASE-25 | pass | ssh_sources 8/8, remote_guard 30/0, clippy -D warnings, rustfmt --check in notes |

CHANGES_REQUESTED

## Re-check 2

Fix diff: `git -C .worktrees/s2-24 diff abdc0cc2 28be2e84` (tests only; ruling D-SSH2-68). Line numbers below are at 28be2e84. No suites run.

Closed:
- **Major, SEC-S2-26 (find_ssh / SshEndpoint.ssh): closed.**
  - FIND_SSH (ssh_sources.rs:689) pins each whole-identifier `find_ssh` line. Each call must read `let ssh = find_ssh(` and be followed at once by `= SshEndpoint {` and `ssh,`. The path moves into the endpoint, so any later use of `ssh` does not compile. A rename with `find_ssh as`, a function-pointer use or a glob import followed by a call all change a count or fail the shape check.
  - ENDPOINTS catches a new literal, a struct update or a destructuring pattern.
  - PATH_READS (ssh_sources.rs:827) counts per file, and writes such as `e.ssh = x` and `mem::take(&mut e.ssh)` count as reads too. Red M1 shows `ep.ssh.clone()`, a new `find_ssh` and a new literal each failing.
- **The PATH_READS exclusions are sound.** `.ssh` followed by a field (no call, no `::`) or by `is_none`/`is_some`/`is_some_and` cannot be a `PathBuf`. `PathBuf` and `Path` have no public fields and none of these methods, even through Deref. A path read always ends in a method call, `)`, `,`, `;`, `=` or a line break, and each of these is counted (a broken chain is counted through `next`).
- **Minor, path forms: closed.** `names_ssh_word` (ssh_sources.rs:552) also matches `/ssh"` and `/ssh `. The self-test keeps `".ssh"`, `~/.ssh/config` and `ssh-keygen` out. The word table is unchanged.
- **Minor, re-exec exemption: closed.** `askpass_reexec` (remote_guard.rs:566) now needs the parent to be the ssh master, and the `/proc/<pid>/stat` parse (field after `) `, nth(1)) is correct. The self-spawn self-test was red on the old code (M2) and is green now.
  - No false red is possible for a real re-exec. `children()` reads only this process's direct children, while ssh starts the askpass re-exec, and in ProxyJump both the jump `ssh -W` and its askpass. Those are grandchildren, so they are never judged here.
  - In this rig the master is the GuardMaster stub, so no real re-exec runs at all. Per the S2-1 notes, the product refuses jump-hop prompts anyway (SEC-S2-15 ppid check).
  - In `children()` the exemption is now unreachable, which fails closed: a direct child with the askpass variables is always reported.

No new hole is open. The helper `remote_guard_helper_lingers_as_a_self_spawn` is `#[ignore]`d and sleeps only when its variable is set. The run counts 30/0/1 ignored.

Notes (not filed, no reachable shape today):
- `endpoint_path_reads` (ssh_sources.rs:795) skips a `.ssh` that comes right after `}` (for example `match … { … }.ssh` on one line). rustfmt usually breaks such a chain before `.ssh`, and that form is counted. Adding `'}'` to the receiver set would close it, if a new hit is not a problem.
- PATH_READS counts lines per file in files that change often (explorer.rs 11, places.rs 8). A count bump there needs a look at the new line, because an endpoint read could ride in with an unrelated Row::ssh change. The S2-26 follow-up in D-SSH2-68 (make the field non-`pub`) removes this.

## Files read (re-check 2)
- fix diff of tests/ssh_sources.rs and tests/remote_guard.rs; remote_guard.rs 369-410 (`children`), the `askpass_reexec` users at 2097 and 2136
- grep for `.ssh` reads in vr-remote/src and `SshEndpoint` uses in shipped code
- notes 04_dev_S2-24.md "Fix round 2"; decisions D-SSH2-68; 04_dev_S2-1.md ProxyJump row

## Rule check S2-24 (re-check 2)
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | unchanged; ssh_sources 12/0 (fix2-green-ssh_sources.log) |
| AC-13 | pass | remote_guard 30/0/1 ignored in 733 s (fix2-guard.log) |
| AC-14 | pass | fix adds no removed name |
| SEC-S2-12 | pass | re-exec exemption needs the ssh master as parent; self-spawn case red M2 → green |
| SEC-S2-18 | pass | unchanged from re-check 1 |
| SEC-S2-25 | pass | allow-list ssh + re-exec (parent-checked); 30/0 |
| SEC-S2-26 | pass | FIND_SSH + ENDPOINTS + PATH_READS + names_ssh_word; red red1, M1 |
| USER-21 | pass | placeholders only (`/x`, S2_24_GUARD_LINGER, devbox) |
| USER-22 | pass | no retired names or strip lists |
| BASE-3 | pass | red1 (word forms, empty PATH_READS), M1 (product mutant, restored, cmp ok), M2 |
| BASE-16 | pass | reuses `against`, `ssh_master`, the alarm rig |
| BASE-25 | pass | ssh_sources 12/0, remote_guard 30/0/1, clippy -D warnings, rustfmt --check in notes |

APPROVED
