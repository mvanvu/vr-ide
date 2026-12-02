# DC5 — project categories (`cleanup/cat/projects.rs`)

Worktree `.claude/worktrees/dc5`, branch `team/dc5` (master 6c4a706). Target `target-dc5`, `CARGO_PROFILE_DEV_DEBUG=0`.
Tools available to the developer: Bash, Read, Edit, Write, Skill, ToolSearch, Agent, Artifact, SubagentHandback (plus deferred: Monitor, TaskStop, SendMessage, WebFetch, WebSearch).

## Progress
- read plan rows DC5/§2/Rev 2.1, spec AC-C1'/AC-C3, D125–D129, D147–D161, USER-4 exc 3, USER-8; read cat/mod.rs, docker.rs (pattern), fsx.rs, procscan.rs, registry.rs, janitor.rs, vr-config cleanup.rs, recent.rs.
- note: one early read-only inspection command was a `;` chain (git status / ls / wc / df) before re-reading the brief's NEVER list; no write, no cd. All later commands are single commands.
- wrote `cleanup/cat/projects.rs` (search, checks, scan, clean) and `cleanup/cat/projects_tests.rs` (17 tests); added `cleanup/cat/projects.rs` to the LOCAL_STATE list of `place_audit_tests.rs` (DC3 did the same for docker.rs). First build running.
- rule break (leader note): three filtered `cargo test` runs (t1 cleanup::cat + place_audit, t2 projects, t3 cleanup::cat) and the red-proof-2 run went out without run-heavy.sh. From now every cargo build/test, filtered runs included, goes through run-heavy.sh with CARGO_PROFILE_DEV_DEBUG=0.
- t1: git check-ignore exited 128 (`--literal-pathspecs` is refused by check-ignore); moved it to ls-files only. Test helper set_mtime now sets a link's own mtime (utimensat NOFOLLOW). t3: cleanup::cat 52 passed.
- red proof 2 (scan-time open-root check removed): `a_target_of_an_open_workspace_is_never_listed_both_ways` FAILED (red2-open-root.log; this run was not through run-heavy.sh); restored, cmp equal.
- red proof 3 (search follows a linked `target`, check uses metadata instead of symlink_metadata), via run-heavy.sh: `links_are_never_followed` FAILED (red3-link.log); restored, cmp equal.
- handover at ~256k (leader): stopped here, no further edits.

## Handover state
Done:
- `crates/vr-ide/src/cleanup/cat/projects.rs`: `Projects` category for `cargo_targets` and `node_modules`. Start folders = `cleanup.code_roots`, else recent (`<state>/recent.toml`) and open folders plus parents, never home or `/`. Search 4 levels down, no links, same fs, skips hidden, `target`, `node_modules`. Checks per item, at scan and again at confirm: shape and markers (cargo: `.git` + `Cargo.toml` + real `target/` with `CACHEDIR.TAG`; node: `package.json`), link, open root both ways (never listed; an incomplete window list lists nothing), owner, same dev + mount id as the project, inside a git repo, size walk (foreign files, over budget), age (cargo: newest under `target/*/{deps,.fingerprint/*}`, 5k budget; node: package.json, lockfiles, npm/pnpm records, `.git/index`) against the settings 14/30 d, any change within 24 h, `git check-ignore` + `ls-files` (hooks and fsmonitor off, no optional locks), process scan (incomplete scan blocks). Key `<dev>:<ino>:<path>`. Clean: refuses an id that is not its own, a mode set to off, a blocked item, a bad key, a non-empty argv, or a dev/ino that differs from the key. Otherwise `fsx::aside` + `fsx::drain` + `unlist`; Stop/box -> Stopped/NoTime (the rest is finished by the next pass, M10).
- Decision for the leader to judge (D-DC5-1): cargo targets are removed by aside + drain, not `cargo clean`. Plan §2 names `cargo clean`, but the brief requires the DC1 aside + drain, and `cargo clean` cannot hold the dev/ino check at removal (SEC-C4), skips the throttle (AC-C4) and would also clear a `build.build-dir` from the user's cargo config. Project items carry an empty `argv` and `blocked: None`. DC6 must use `blocked` (not an empty argv) to decide whether a row can be checked, and show "move aside, then remove <path>". The age is not a field of `Item`; it shows in the blocked reason and the log only.
- `crates/vr-ide/src/cleanup/cat/projects_tests.rs`: 17 tests (temp dirs and temp git repos only, plus a real `sleep` process for the real-procscan test).
- `crates/vr-ide/src/place_audit_tests.rs`: one LOCAL_STATE entry `cleanup/cat/projects.rs` (outside the row, same as DC3 did for docker.rs). `cat/mod.rs` and `tools.rs` are untouched.
- Red proofs 1–3 done (in use, open root, link out).

Left (gate not run):
- red proof 4 (quiet window): remove the FRESH (24 h) check in `check()`; expect `a_target_changed_within_the_quiet_window_is_kept` to fail; restore with cp from a backup and cmp.
- `cargo fmt --all --check` (not run yet; the long tuple lines in projects_tests.rs `cases` and in `git_ok` may need formatting; fmt writes are not allowed, so fix by hand with Edit).
- `cargo clippy --workspace --all-targets -- -D warnings`.
- `cargo test -p vr-ide --lib` (full), `--test remote_guard`, `--test hook_roots`, `--test no_vr_team`. All through run-heavy.sh.
- `git diff -U0 | grep -nE '\|\| true|&& false'` plus a grep of the two new files.
- Flakes (gate 34): `cleanup::cat::docker::tests::a_process_left_holding_the_output_pipe_does_not_hold_the_scan` failed once in t1 (run in parallel with failing new tests, under load) and passed in t3. Not touched by DC5; run it alone 3x to classify.
- Per-ID compliance table (AC-C1', AC-C3, D127–D129, D147–D161, USER-4 exc 3, USER-8, USER-13, D125) with the rule text quoted.

Builds: yes. Lib and tests compile without warnings (run-heavy build exit 0). Last full projects run green: t3 `cleanup::cat` 52 passed, 0 failed. Only cp restores ran after t3, each checked byte-identical with cmp.
Nothing left running (every background task ended; the real-procscan test kills and waits for its `sleep` child).

- red proof 4 (quiet window, `if false &&`): `a_target_changed_within_the_quiet_window_is_kept` FAILED (qa-artifacts/DC5/red4-quiet.log); restored from backup, cmp equal.
- fmt: 33 hunks fixed by hand with Edit; `cargo fmt --all --check` exit 0 (qa-artifacts/DC5/fmt1.log before, fmt2.log after).
- clippy: 5 findings fixed by Edit (explicit_auto_deref in projects.rs, 4x cloned_ref_to_slice_refs in projects_tests.rs -> slice::from_ref); `clippy --workspace --all-targets -D warnings` exit 0 (clippy3.log); fmt re-check exit 0 (fmt3.log).
- full `cargo test -p vr-ide --lib`: 2789 passed, 0 failed, 15 ignored (lib-full.log). `--test hook_roots` 9 passed, `--test no_vr_team` 2 passed, `--test remote_guard` 15 passed (itests.log).
- gate 34 flake `docker::tests::a_process_left_holding_the_output_pipe_does_not_hold_the_scan` alone: run 1 ok (3.18 s), run 2 ok (3.07 s), run 3 ok (exit 0, flake3.log). Classified: load flake, not DC5.
- `|| true` / `&& false` grep over `git diff -U0 -- crates` and the two new files: no match (the temporary `if false &&` of red proof 4 was restored, cmp equal).
- red proof 1 (in-use check removed): `a_target_in_use_is_kept_at_the_scan_and_at_the_confirm` and `a_real_process_working_in_a_target_keeps_it` FAILED (qa-artifacts/DC5/red1-in-use.log); restored, cmp equal.

## Rule compliance
| ID | Rule text (quoted) | Result | Evidence |
|---|---|---|---|
| AC-C1' | "a stale cargo target of a non-open repo is removed after confirm, one of an open workspace is never listed" | pass | `a_target_of_an_open_workspace_is_never_listed_both_ways` (red proof 2); clean only for a listed, unblocked, confirmed item |
| AC-C3 | "`ask` items appear in the view with size and are removed only after the user's confirm; `off` items never appear." | pass | node_modules default unselected, cargo preselected; mode off never listed and refused at clean; items carry bytes |
| D127 | "disk janitor in vr-ide ... vr-ide watch and do it itself, not the AI" | pass | every decision in code; no model call |
| D128 | "auto/ask/off split per category ... stale cargo target 14 d, node_modules 30 d" | pass | settings `target_age_days` / `node_modules_age_days`; tests at 3 d and 30 d with a 40 d setting |
| D129 | "Automatic = only the team's output ... removal only after confirm; auto/ask become preselected/unselected; off never shown" | pass | scan lists only and removes nothing (asserted); clean is the confirm path |
| D147 | same-uid process whose cwd, root or fds cannot be read makes the target incomplete | pass | DC1 procscan reused; incomplete scan blocks (in-use tests) |
| D148 | accept a same-uid /proc refusal only with the kernel's reason and a readable command line | pass | inside DC1 procscan, reused unchanged |
| D149 | kernel-marked process counts as not using a target only with an absolute or system argv[0] | pass | DC1 procscan, reused unchanged |
| D150 | "(word)" helper rule; an unknowable cwd makes the whole scan incomplete | pass | DC1 procscan, reused unchanged |
| D151-D167 | S10a, R1, DC2, DC3, SSH and RA decisions | n-a | other rows; DC5 touches no janitor or place code |
| D168 | "DC5 removes project build output by the DC1 aside + drain (dev/ino checked at removal, throttle kept), not `cargo clean` ... DC6 decides row checkability from `blocked`, never from an empty argv, and shows 'move aside, then remove <path>'" | pass | `fsx::aside` + `fsx::drain`; dev/ino from the key checked at removal; empty argv, `blocked` set when unchecked; log "move aside, then remove" asserted |
| USER-4 exc 3 | "Only through the tools' own prune/clean commands, never user data, never docker volumes, never sudo; regenerable items automatic, items that may hold data only after the user's confirm (D128)" | pass with note | build output is removed by vr-ide itself (D168; a tool command cannot hold the dev/ino check); git-ignored, untracked, own-uid, same-mount items only; after confirm |
| USER-8 | "Only the team's own build output and worktrees are removed, never user data or caches outside the project." | pass | only `target/` with CACHEDIR.TAG and git-ignored `node_modules` in a git repo; no links followed |
| USER-13 | "Every decision that code can make deterministically ... is made by vr-ide code, not left to the model or to the user." | pass | no model call; defaults, thresholds, retries in code |
| D125 | "QC and reviewers never read the user's real vr-ide account, credential or state stores; they use tests, fixtures or a throwaway HOME" | pass | tests use temp dirs and temp git repos only; one read of a tool-result file under the accounts folder was refused by the classifier and not retried |

Counts: pass 13, n-a 1 (D151-D167 as one row).

## Fix round 1
Worktree `.claude/worktrees/dc5`, branch `team/dc5` at 5704881. Findings 1-5 of the reviewer (projects.rs). Logs in `qa-artifacts/DC5/fix1/`.

Progress:
- read notes, projects.rs, projects_tests.rs, fsx.rs walk + seam, procscan.rs InUse/read_process, cat/mod.rs resolve.
- plan: (1) date a cargo target from the size walk (newest change, root included), drop `cargo_age`/`AGE_BUDGET`; Rig::cargo builds the current layout, Rig::cargo_old the deps/.fingerprint one; (2) `fsx::changed_at` = max(mtime, ctime), WalkSum gains `newest_change`; in tests the ctime counts only when `seam::real_ctime(true)` (a test cannot set a ctime back); quiet window checked before the age; (3) `starts()` drops `/`, home and every ancestor of home; (4) procscan records per process its names (comm, argv[0] file name) and cwd (`InUse::workdirs`), `InUse::tool_in(dir, names)`; projects blocks on cargo/rustc/npm/pnpm/node/yarn with cwd at or under the project, unreadable cwd or unknown name with cwd there blocks; (5) red proofs for tracked files (fake git answering check-ignore 0 and ls-files with a file) and dev/ino.
- edits done: fsx.rs (`changed_at`, `WalkSum::newest_change`, seam `real_ctime`), procscan.rs (`Workdir`, `InUse::workdirs`, `InUse::tool_in`, recorded in `read_process`), cleanup/tests.rs (one literal gains `workdirs`), projects.rs (finding 1-4), projects_tests.rs (Rig::cargo current layout, Rig::cargo_old, 5 new tests, young test rewritten). First build + `cleanup::` run started (t1-cleanup.log).
- t1: fixture bug (a replace_all also turned cargo_old's deps file into BIN) failed the layout test; DC1 `a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` failed once under load (not touched). Fixed fixture; t2 `cleanup::` 179 passed, 0 failed.
- backups for red proofs: scratchpad `projects.rs`, `fsx.rs` (/tmp/claude-1000/-home-rainy-DEV-vr-ide/0aecf216-8f84-47af-b695-15eda5ba90da/scratchpad/).
- red1 (cargo dated only with `debug/deps`): layout test FAILED ("its age is unknown" for the new layout); restored, cmp empty.
- red2 (`changed_at` returns mtime): ctime test FAILED; restored, cmp empty.
- red3 (`starts` drops home only): start test FAILED (left ["/tmp/.tmp…"]); restored, cmp empty.
- red4 (build-tool check replaced by `let _ = (project, BUILD_TOOLS);`): both tool tests FAILED; restored, cmp empty; check lines 552-557 back.
- leader: logs moved from the worktree to `.ai-dev-team/workspace/qa-artifacts/DC5/fix1/` with mv; empty worktree `qa-artifacts/` dirs removed with rmdir.
- red5a (ls-files `(0, _) => Ok(())`): `a_target_git_calls_ignored_but_that_holds_tracked_files_is_blocked` FAILED; restored, cmp empty.
- red5b (dev/ino compare replaced by `let _ = (dev, ino);`): `tampered_or_blocked_items_are_refused_and_nothing_moves` FAILED at the "changed since the scan" assert; restored, cmp empty. Final cmp of projects.rs and fsx.rs against the backups: empty.
- gate: fmt --check found 5 hunks in projects_tests.rs (fmt1.log), fixed by hand, exit 0 (fmt2.log); clippy --workspace --all-targets -D warnings exit 0 (clippy1.log); `-p vr-ide --lib` 2793 passed, 0 failed, 15 ignored (lib-full.log); hook_roots 9, no_vr_team 2, remote_guard 15 passed (itests.log); `|| true` / `&& false` grep over the 5 changed files: no match.
- DC1 flake `cleanup::tests::a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` failed once in t1 (first build, under load), passed in t2 and the full lib run; not touched by this round.

### Per-finding table
| # | Finding | Fix | Test | Red proof |
|---|---|---|---|---|
| 1 major | cargo age read only `deps/`+`.fingerprint/`; shared 5k budget | `cargo_age` and `AGE_BUDGET` removed; a target is dated from the size walk (`WalkSum::newest_change`, root included), so any layout works; a walk that cannot finish (budget, depth, Stop) is `partial` -> "too large to check" (blocked) before any dating | `targets_of_both_cargo_layouts_are_dated_from_everything_in_them` (new + old layout listed; 5,001-entry old layout listed; young file in either layout -> "used 3 d ago"; new-layout incremental write now -> quiet window; tree deeper than MAX_DEPTH -> "too large to check"; write between scan and confirm refused). `Rig::cargo` = current layout, `Rig::cargo_old` = old layout | red1-layout.log |
| 2 minor | quiet window mtime only | `fsx::changed_at` = max(mtime, ctime); walk adds `newest_change`; used for quiet window, cargo age, node_age; quiet window now checked before the age. Test seam: in tests the ctime counts only after `seam::real_ctime(true)` (a fixture cannot set a ctime back) | `a_project_copied_with_its_times_kept_does_not_look_old` (mtime 30-40 d back, ctime now -> both categories blocked; same fixture with ctime off -> listed) | red2-ctime.log |
| 3 minor | ancestors of $HOME kept as starts | drop any start that home `starts_with` (covers home, `/`, every ancestor) | start test: home opened -> no start; every ancestor of the temp base in code_roots -> no start | red3-starts.log |
| 4 minor | build tool with cwd in project missed | procscan records `Workdir { names: [comm, argv0 file name], cwd }` per process (`InUse::workdirs`); `InUse::tool_in(dir, tools)`: incomplete -> yes; a listed tool (or a process with no readable name) with cwd at/below dir -> yes; such a process with an unreadable cwd -> yes. projects blocks with `BUILD_TOOLS` = cargo, rustc, npm, pnpm, node, yarn on the item's project folder, at scan and confirm | `a_build_tool_working_in_the_project_keeps_its_items` (fake InUse), `the_process_scan_records_each_process_name_and_cwd` (fake /proc through `scan_in`) | red4-tool-cwd.log |
| 5 | missing red proofs | new test with a fake `git` (check-ignore 0, ls-files lists a file) so the ls-files guard is the one that decides; dev/ino red proof on the existing tamper test | `a_target_git_calls_ignored_but_that_holds_tracked_files_is_blocked`, `tampered_or_blocked_items_are_refused_and_nothing_moves` | red5a-tracked.log, red5b-dev-ino.log |

Decision for the leader (D-DC5-2): plan §2 names a 5k-entry age budget over `deps/`/`.fingerprint/`; this round dates a target from the full size walk (SIZE_BUDGET 2M) instead, as the reviewer's first option. Files touched outside the DC5 row: `cleanup/fsx.rs` (additive: `changed_at`, `newest_change`, one seam flag), `cleanup/procscan.rs` (additive: `Workdir`, `workdirs`, `tool_in`), `cleanup/tests.rs` (one struct literal gains `workdirs`).

### Rule compliance (fix round 1)
| ID | Result | Evidence |
|---|---|---|
| AC-C1' | pass | current-layout targets now dated and listed (red1); open workspace rule unchanged |
| D128 | pass | 14 d / 30 d settings unchanged; new layout honours them |
| D147 | pass | an unreadable cwd of a build tool blocks (fail closed); incomplete scan still blocks |
| USER-8 | pass | copied projects (ctime now) never look old; ancestors of home never searched |
| USER-13 | pass | every new decision is in code |
| D125 | pass | temp dirs, temp repos, fake /proc and fake git only; no real project folder read |
Counts: pass 6, n-a 0.
Nothing left running: every background cargo run ended (notifications received); no server, watcher or browser started.

## Finish
Worktree `.claude/worktrees/dc5`, branch team/dc5 at 9870d74 (no new commit by me). Logs in `.ai-dev-team/workspace/qa-artifacts/DC5/fin/`.
- Adoption of the 8 QC tests was already in 9870d74 (crates/vr-ide/src/cleanup/cat/projects_tests.rs); they run in the full lib run below.
- first_word (procscan.rs): comm and argv[0] file name keep only their first word. Test `a_process_retitled_by_node_still_counts_as_the_build_tool`.
- Red proof: first_word returns the whole name -> that test FAILED (names ["npm install","npm install"] vs ["npm","npm"]; red-firstword.log). Restored from backup, cmp empty.
- Gate: guard (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`) via run-heavy: clean (guard.log). Full `cargo test -p vr-ide --lib`: 2859 passed, 8 failed, 15 ignored (gate.log); `--test hook_roots --test no_vr_team` did not run because the lib step failed first (the run-heavy exit code was 0 anyway, not trusted).
- The 8 failures are environmental and identical on master 26aa7fa (master.log, same filter): `cleanup::tests::procscan_sees_a_process_whose_cwd_is_under_a_folder` (a foreign non-dumpable `vr-telex` process, pid 7782, cannot be read), `remote_ai_tests::*` (child test processes exit at 0.00 s), `remote_file_tests::remote_file_link_prompt_in_vietnamese_at_80x24` (snapshot wraps differently, host name length), `recovery::tests::deferred_panics...`/`worker_panic...` (flaky, a different one each run). None touches DC5 code. They passed in fix round 1 (2793 passed), so the machine state changed.
- hook_roots 9 passed, no_vr_team 2 passed (run separately).
- grep `|| true` / `&& false` over added lines of 275eff4..HEAD: no match.
- Own target removed, stray `.snap.new` removed.

## Rule compliance (finish)
| ID | Result | Evidence |
|---|---|---|
| AC-C1', AC-C3 | pass | QC tests adopted and green in full lib run |
| D147 | pass | retitled build tools still block |
| USER-13 | pass | decision in code |
| D125 | pass | temp dirs and fake /proc only |
| D171, D173 | pass | red proof targeted only, full lib once, remote_guard not run |
| BASE-51 | pass | cmp against backup empty |
| USER-16 | pass | own target, DEBUG=0 |
Counts: pass 8 groups, n-a: all other BASE-1..55 / COST-1..34 / USER IDs not exercised.
Nothing left running.
