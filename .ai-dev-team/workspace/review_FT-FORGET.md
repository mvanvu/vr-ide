# Review FT-FORGET — `/remote forget <host>` (code + security)

Scope: commit be0dcbc (team/remote-forget, base a6d6051). Halfway through the review the session lost access to the worktree folder (a hook said the folder was removed from the workspace). The rest of the diff and the files around it were read from the same commit in the main repository with `git show be0dcbc:<path>`, so the review still covers exactly that commit.

## Findings

[major] crates/vr-ide/src/remote/forget.rs:522-531 (`rows`) + crates/vr-ide/src/commands/slash.rs:516-520 (`submit`): Enter on a typed target that has nothing saved asks to forget a different target
Scenario: only `web10` is saved (or `bob@h`). The user types `/remote forget web1` (or `/remote forget h`) and presses Enter. `Target::parse("web1")` is valid, but no saved target matches it, so `exact` sorts nothing first. `contains("web1")` keeps `web10` as row 0. `submit` now always runs the highlighted row for `RemoteForget`, so the question that opens is "Forget web10" instead of "/remote forget: nothing is saved for web1". In a delete flow, Enter acts on a target the user did not type. The `/remote` list avoids this by putting the typed target first as its own row; this list has no such row. docs/remote.md:244 also says "one with nothing saved says so", which is false for this input. Cancel is selected by default and the title names the other target, so nothing is lost without a second, deliberate choice.
Fix: in `forget::rows`, when `exact` is `Some` and matches no saved target, put a first row whose value is the typed text and whose label says nothing is saved for it. Enter then reaches `slash` and gets `rforget.nothing_saved`, while the partial matches stay below for Down or Tab. Change the `/remote forget dev` case in `remote_forget_a_target_saved_in_one_list_only` to pick the row with Down, and add a test: `web10` saved, Enter on `web1` → `nothing_saved`, no dialog.

[minor] crates/vr-ide/src/commands/slash.rs:524-526 + commands/remote.rs:76-82: a `~/.ssh/config` host named `forget` can no longer be opened from the `/remote` list
Scenario: the config has `Host forget` and it has never been connected. Its row's fill `/remote forget` now parses as the `remote forget` command, so Enter only puts `/remote forget ` in the input. The docs offer `/remote #n` as the way around, but that works only for a host already in the recent list.
Fix: give config and typed host rows whose value collides with `FORGET_WORD` the value `ssh://forget` (the validator accepts `ssh://`), or mention `/remote ssh://forget` in docs/commands.md and docs/remote.md.

[minor] docs/remote.md:241-242: "Forget removes exactly them" is not quite true
Scenario: the question lists this window's in-memory entries. `remove_target` reloads the file and also removes entries of the same target that another window wrote after this window loaded the list. Those were not shown in the question. Only the named target is affected, so BASE-13 holds, but "exactly them" overstates it.
Fix: write "removes every entry of that target from both files (the question names this window's)".

Not filed for this task: `record` and `remove_target` in both recent lists do load, then change, then store with no lock between windows. If window A forgets while window B records a different target at the same moment, B's entry can be lost. This task reuses that storage as BASE-16 asks and adds no new write path to it. It needs its own task to lock the file (for example `flock` on a lock file next to the list around load and store).

Checked with no finding:
- Guard accessor: `commands::ssh::recent_lines` is a read-only view of the window's `app.ssh.recent`, not of a `~/.ssh` path. The guard still finds every way of naming `~/.ssh` (`forget_code_scan_still_finds_a_dot_ssh_path`), so the accessor does not get around what the guard checks.
- `#n`: the row and Enter use the same `parse::<usize>` → `checked_sub(1)` → bounds check (mod.rs:391-403 and commands/remote.rs:110-118).
- A place opened while the question is up: `answer_saved` checks `open_place` again and switches to the full question (tested).
- Partial failure: both files are always tried, and a failure gives the `recent_failed` warning (tested).
- Text shown on screen: the title and rows use the validated target, and lines and folders go through `sanitize`.
- Different spellings of one target (`-l`, `-p`, `ssh://`, case, `[v6]`): matched by `same_place` or `destination`, which agree with `reaches` (tested).
- Each file is rewritten only when it held an entry, through a temp file and `rename`.

## Files read
- README.md: read
- docs/commands.md: read
- docs/remote.md: read
- crates/vr-ide/src/commands/dialog.rs: read
- crates/vr-ide/src/commands/remote.rs: read
- crates/vr-ide/src/commands/slash.rs: read (diff, plus `lookup`, `parse`, `rows`, `submit`, `candidates`)
- crates/vr-ide/src/commands/ssh.rs: read (diff, plus `forget_target`)
- crates/vr-ide/src/i18n/en.toml: read
- crates/vr-ide/src/i18n/vi.toml: read
- crates/vr-ide/src/place_table.rs: read
- crates/vr-ide/src/remote/forget.rs: read (diff, plus `ask` and `answer`)
- crates/vr-ide/src/remote/mod.rs: read (diff, plus `forget_recent` and `live_place_of`)
- crates/vr-ide/src/ssh/args.rs: read
- crates/vr-ide/src/remote_forget_tests.rs: read (diff, plus the `forget_leaves_dot_ssh_untouched` guard)
- crates/vr-ide/src/remote_connect_tests.rs: read
- crates/vr-ide/src/slash_tests.rs: read
- Callees followed: ssh/recent.rs (`reaches`, `remove_target`, `store`), ssh/remote_recent.rs (`remove_target`), ssh/mod.rs (`Target::parse`, `same_place`), commands/palette.rs (`PALETTE_HIDDEN`, Tab)

## Rule check FT-FORGET
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | 8 new tests plus 1 in remote_connect. Red by mutating 3 lines: 6 tests failed, with the reasons quoted in the notes (believable). The finding above has no test yet. |
| BASE-13 | pass | Cancel is selected (`dialog.selected = buttons.len()-1`, test asserts `selected == 1`). Only entries where `same_place`/`reaches` is true are removed. Test compares the `~/.ssh` tree byte for byte. No path to `~/.ssh` in forget.rs. |
| BASE-16 | pass | Reuses `forget::ask`, `RemoteUi::forget_recent`, `commands::ssh::forget_target`, `Target::parse`/`same_place`, `ConfirmDialog`; the shared `recent_row` was pulled out of existing code. No second implementation. |
| BASE-20 | fail (minor) | README, commands.md (table row and paragraph) and remote.md describe the feature, but remote.md:244 "one with nothing saved says so" does not match the behaviour in the major finding, and "exactly them" overstates it (minor finding) |
| BASE-23 | pass | `/remote forget <host>`, `/remote forget` list plus Enter, the `forget` word for `/remote fo` (Enter fills it), and the section menu (existing test) all work. Nothing added to F1: `remote.*` stays in `PALETTE_HIDDEN`, and the new command is slash-only. |
| USER-4 | pass | Writes go only to `remote-recent` and `ssh-recent` in vr-ide's state folder, through temp file and rename |
| USER-13 | pass | Code decides where each target goes (open place → full question, checked again at answer time), Cancel as the default, and what counts as one target. `FORGET_WORD` and `LISTED` are constants in code. |
| USER-21 | pass | Tests and docs use bob@h, alice@h, carol@h, devbox, host.example, 192.0.2.10 only |

CHANGES_REQUESTED

## Re-check after merge (52f4521)

Scope: round-1 fix (c9cfe25), merge resolution (52f4521), and the whole branch against master (`git diff master 52f4521`; merge base is master 16c4f02, 16 files, 818+ 30-). Read from the worktree.

### Round 1 findings
| # | Status | Evidence |
|---|---|---|
| 1 major (web1 → web10) | closed | `forget::rows` adds an info row with an empty value first when the typed text names no saved target (`named` uses `same_place`, not substring). Its fill `/remote forget ` parses to the same command with an empty argument, so `submit` falls through to `parse(input)` → `forget::slash("web1")` → `nothing_saved`; an invalid one → `ssh.err_not_valid`. A typed form of a saved target (`ssh://bob@H`) is `named`, gets no info row and is sorted first. Test `remote_forget_enter_on_a_typed_target_with_nothing_saved_asks_nothing` (web1/web10, h/bob@h, bob@, files unchanged, Down reaches web10). |
| 2 minor (host `forget`) | closed | `commands/remote.rs::rows`: `HostPick::Host("forget")` → value `ssh://forget` (`lookup` is exact-case, so only lowercase collides). Test asserts `Run(remote, "ssh://forget")`. |
| 3 minor (docs "exactly them") | closed | docs/remote.md and docs/commands.md say the question names this window's entries and Forget removes every entry of that target from both files, also one another window wrote. |
| qc obs 4 (`/remote fo` Enter) | closed | Word row first unless the typed text is a config host (exact) or a recent remote workspace (`same_place`); config hosts are read synchronously in `slash::prepare` before rows are built, so the order cannot flip after Enter. Enter on the word → `listed.name != c.name` → `Fill("/remote forget ")`. Only `remote`/`remote forget` share a first word in the registry, so the new `Fill` branch changes no other command. |

### Merge resolution
- dialog.rs: both arms kept (`RemoteForgetSaved` and master's `RemoveAiLeftovers`); the enum has both variants; no other exhaustive `DialogAction` match.
- remote/mod.rs: master's hoisted `remote_of` / `host` kept verbatim, FT-FORGET's `host_rows` doc rewrapped only.
- Branch vs master touches only the 16 feature files; no added line names `ai`, `Ai*`, `::ai`, `OptionalText`, accounts or Claude, so no master removal is undone.
- Signatures checked against the merged tree: `App::t/tf/info/warn/open_dialog/lang`, `Places::all() -> &[SshWorkspace]`, `SshWorkspace::id/target`, `RemoteUi::recent/forget_recent`, `commands::ssh::recent_lines/forget_target/record`, `Line::destination/effective/reaches`. The 8 gate-only spots in the notes match what the code calls; compile and tests remain for the batch gate.
- i18n: en/vi key sets identical (986 each); every key the feature uses exists (`rforget.*`, `ssh.row_config/row_recent/err_not_valid`, `rconnect.no_recent`, `dialog.cancel`).
- Slash registry: `remote forget` in `SLASH_COMMANDS`, `place_table::SLASH`, `slash_tests` registry list, docs/commands.md table and en/vi `slash."remote forget"`.

### Data deletion
Forget still removes only entries where `same_place` (remote-recent) or `reaches` (ssh-recent) is true for the exact chosen target, after a Forget/Cancel question with Cancel selected; an open place (checked again at answer time) gets the existing full question; no `~/.ssh` path in forget.rs. The round-1 "not filed" note on the unlocked load/store of the recent files still stands as its own task.

No new findings.

## Files read (re-check)
- crates/vr-ide/src/remote/forget.rs: diff
- crates/vr-ide/src/commands/remote.rs: diff
- crates/vr-ide/src/commands/slash.rs: diff, plus `lookup`, `parse`, `in_argument`, `rows`, `submit`, `candidates`, `prepare`, registry names
- crates/vr-ide/src/commands/dialog.rs: diff + merge `--cc`
- crates/vr-ide/src/remote/mod.rs: diff + merge `--cc`, `forget_recent`
- crates/vr-ide/src/commands/ssh.rs: diff
- crates/vr-ide/src/ssh/args.rs: diff, `effective`
- crates/vr-ide/src/ssh/mod.rs: `same_place`
- crates/vr-ide/src/places.rs, app.rs: signatures only
- crates/vr-ide/src/i18n/en.toml, vi.toml: diff + key-set compare
- crates/vr-ide/src/place_table.rs, slash_tests.rs: diff
- crates/vr-ide/src/remote_forget_tests.rs: diff (changed and new tests)
- crates/vr-ide/src/empty_workspace_tests.rs: `every_slash_command_runs_without_a_folder`
- README.md, docs/commands.md, docs/remote.md: diff

## Rule check FT-FORGET (re-check)
| Rule | Status | Evidence |
|---|---|---|
| Round 1 findings closed | pass | Table above: 1, 2, 3 and qc obs 4 fixed, each with a test (tests run at the batch gate) |
| BASE-13 data deletion | pass | Exact target only (`same_place`/`reaches`), Cancel selected, open place → full question re-checked at answer time, no `~/.ssh` path |
| Merge resolution | pass | Both dialog arms kept; master's `remote_of`/`host` kept; branch diff limited to 16 feature files, no AI symbol re-added; en/vi keys identical |
| BASE-20 | pass | docs/remote.md and docs/commands.md now match the info row, word order and `ssh://forget` |
| USER-13 | pass | Code decides the info row, the word row position, the `ssh://forget` value, Cancel default and where an open place goes |
| USER-21 | pass | Tests and docs use web1, web10, bob@h, alice@h, carol@h, devbox, host.example, fo, forg, forget only |

APPROVED
