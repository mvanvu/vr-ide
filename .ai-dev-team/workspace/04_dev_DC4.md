# DC4 — tool cache categories (developer notes)

Worktree: .claude/worktrees/dc4, branch team/dc4 (master 6c4a706). Owner be. Changes unstaged.

Tools available to me: Bash, Read, Edit, Write, Skill, ToolSearch, Agent, Artifact, SubagentHandback (plus deferred ones unused).

## Progress
- Start: free disk 31 GB. Read plan-cleanup (§2 rows cargo_registry..yarn_cache, Rev 2.1 m2/m9/m12, DC3 notes), spec AC-C3, D127–D129, D161, USER-4 exc. 3, 04_dev_DC3.md, review_DC3.md (both rounds), cat/mod.rs, cat/docker.rs, prio.rs, fsx walk, procscan, throttle.
- Wrote cat/tools.rs (6 tool rows + gradle info row, strict parsers, light /proc busy check, m9 watcher) with 16 tests; cat/mod.rs: `exec_with` (stderr capture + halt predicate), `probe_stderr_for`, `act_halting` (existing signatures unchanged). First build + cleanup::cat run next (cat-run1.log).
- Green first run: cleanup::cat 51/51 (16 new tools tests) (cat-run1.log). Red proofs next (copy tools.rs.green).
- Red proofs done, each restored from tools.rs.green, cmp clean: sudo FAILED 15/1, forbidden FAILED 13/3, preselection FAILED 14/2, missing tool FAILED 15/1.
- fmt: rustfmt (2024, repo rustfmt.toml) on scratch copies, mod.rs + tools.rs copied back; `cargo fmt --all --check` clean. Clippy next.
- Clippy `--workspace --all-targets -D warnings`: exit 0 (clippy.log). Full lib run next.
- Full lib run 1: 2786 pass, 2 fail = place_audit (tools.rs not in the local-state list; a `use std::os::unix::fs::{..}` import in its tests). Added `cleanup/cat/tools.rs` with a DC4 comment to the cleanup block of place_audit_tests.rs (the list asks later cleanup rows to add theirs, as DC3 did); the import finding came from the file being unlisted and is gone with it. place_audit 20/20 (place-audit.log).
- Full lib run 2: ok. 2788 passed; 0 failed; 15 ignored (lib-full2.log). Guards: hook_roots 9, no_vr_team 2, remote_guard 15, all ok (guards.log). grep empty on the diff and on the changed files. Disk 30 GB at the end.

## Files changed
- `crates/vr-ide/src/cleanup/cat/tools.rs` (stub replaced): 7 ids. `Tools` (unit, the view's category) delegates to `Caches::system()`; `Caches { probe_limit, proc_root, watch_every, walk_max }` is the test seam. Per tool: program(s) on PATH via `resolve` (pip falls back to pip3 only when pip is not installed, never when it is refused), read-only probe, strict parse, `fsx::walk` of the named folder (canonicalized; `/`, `$HOME` or above refused), one `WHOLE` row with the exact plan argv. `cargo clean gc --dry-run` sized from its stderr `Summary` line. gradle: size of `GRADLE_USER_HOME|~/.gradle` `/caches`, always blocked with `GRADLE_INFO`, no argv. Busy check: own small `/proc` reader (comm + cmdline of our uid, 64 KiB per file, 65 536 processes, 2 s on its own thread); names from comm, process title, program and interpreter script (`npm-cli.js` → npm). `clean` re-resolves the program, rebuilds argv from the key, compares with the item, `argv_safe` (FORBIDDEN_ARGS), re-checks busy, logs plan + result with the free-space change; cargo gc ends on a new cargo/rustc (m9) and reads `Failed("ended: rustc started …")`. 16 tests.
- `crates/vr-ide/src/cleanup/cat/mod.rs` (minimal, existing signatures unchanged): private `exec_with` (keeps stderr or stdout; `halt` predicate asked with Stop); `exec` now calls it; new `probe_stderr_for` (for cargo's status lines) and `act_halting` (`act` calls it with a never-halt).
- `crates/vr-ide/src/place_audit_tests.rs`: 3 lines (comment + `cleanup/cat/tools.rs`) in the cleanup local-state block. DC5 will likely add `projects.rs` on the next line: a trivial merge.

## Reuse
| Need | Reused |
|---|---|
| program lookup, sudo/set-id refusal | `cat::resolve`, `check_argv` |
| child run, env, cwd, stdin, priority, caps, box | `cat::{probe_for, act, exec}` (extended), `prio`, `ToolEnv` |
| size parse (KiB/MiB/…) | `cat::docker::parse_size` |
| folder size | `fsx::walk` with the throttle as pace |
| display of tool text | `cat::display` |
| log | `log::{Log, quote_argv}`, `cat::log_listings` |
| proc deadline | `procscan::DEADLINE` |
| test fakes | `cleanup::tests::FakeProbes`; Rig pattern of docker.rs |
Not reused: `procscan::scan` (reads fds and maps of every process, no comm↔cmdline pairing, no pids) — too heavy for the once-a-second m9 watch; tools.rs has its own comm+cmdline reader.

## Commands (trimmed real output; logs in qa-artifacts/DC4/)
- `run-heavy.sh cargo test … -p vr-ide --lib cleanup::cat` → `test result: ok. 51 passed; 0 failed` (cat-run1.log)
- Red proofs (cp tools.rs → tools.rs.green, Edit, run `cleanup::cat::tools`, cp back, cmp empty):
  - no sudo: `resolve_tool` treats every resolve error as "try the next name" (a pip linked to sudo falls through to pip3) → `FAILED. 15 passed; 1 failed` (sudo_is_never_run_behind_a_tool_name_or_a_set_id_file) (red-sudo.log)
  - forbidden args: npm action `cache verify` → `cache clean --force` → `FAILED. 13 passed; 3 failed` (argv_safe_refuses_…, confirmed_items_…, lists_every_tool_cache_…) (red-forbidden.log)
  - preselection: `preselected(mode)` → `listed(mode)` (ask checked) → `FAILED. 14 passed; 2 failed` (modes_decide_…, lists_every_tool_cache_…) (red-preselection.log)
  - missing tool: `clean` trusts the item's stored program when the tool is not on PATH → `FAILED. 15 passed; 1 failed` (a_missing_tool_hides_its_category_and_runs_nothing; the fake npm ran) (red-missing.log)
- `cargo fmt --all --check` → no output, exit 0
- `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … in 1m 38s`, exit 0 (clippy.log)
- `run-heavy.sh cargo test -p vr-ide --lib` → `ok. 2788 passed; 0 failed; 15 ignored` (lib-full2.log; run 1 in lib-full.log = the 2 place_audit failures above)
- `run-heavy.sh cargo test -p vr-ide --test remote_guard --test hook_roots --test no_vr_team` → hook_roots `ok. 9 passed`, no_vr_team `ok. 2 passed`, remote_guard `ok. 15 passed` (guards.log)
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty; same grep on tools.rs and mod.rs → empty.

## Flakes (gate 34)
None: every suite that ran on the final code passed on its first run; the only failures (place_audit, run 1) were real and fixed. No repeat runs done.

## Rule compliance
| ID | Rule (quoted) | Status | Evidence |
|---|---|---|---|
| AC-C3 | "`ask` items appear in the view with size and are removed only after the user's confirm; `off` items never appear." | pass | ask rows (cargo, go, pip, yarn) listed with bytes, `selected=false`; off ids neither listed nor probed, clean of an off id refused (modes_decide_…); scan runs only probes (lists_every_tool_cache_…) |
| D127 | "Phần dọn dẹp ổ đĩa nên để vr-ide tự watch và tự làm … chứ không phải nhờ AI" (disk janitor in vr-ide) | n-a | janitor is DC2; tools.rs has no unattended path |
| D128 | "auto/ask/off split per category and thresholds 7 d / 14 d / 30 d as proposed" | pass | preselection = mode: npm/pnpm (auto) checked, whole-cache wipes and gc (ask) unchecked; red proof preselection. No age threshold applies to tool caches (the tools decide what is unused) |
| D129 | "System categories: welcome-screen Disk Cleanup view, detailed list, removal only after confirm; D128 auto/ask become preselected/unselected; off never shown." | pass | items carry exact argv + label + size; actions only in `clean` (one confirmed item) |
| D161 | "preselection follows the category mode (auto = checked) but nothing runs before the user confirm; docker freed size not measured …, exit code logged" | pass | same preselection rule; tool result line logs the outcome and the free-space change |
| USER-4 exc. 3 | "Only through the tools' own prune/clean commands, never user data, never docker volumes, never sudo; regenerable items automatic, items that may hold data only after the user's confirm (D128)." | pass | six exact plan argv (test pins them), FORBIDDEN_ARGS (`--force`, `-g`, `-modcache`, `-i`, `uninstall`, sudo …), no file removed by vr-ide, gradle never removed; sudo refused by name/link/set-id, a refused pip never falls back; red proofs sudo + forbidden + preselection + missing |
| USER-13 | "Every decision that code can make deterministically … is made by vr-ide code, not left to the model or to the user." | pass | availability, folder checks, busy blocks, preselection, argv rebuild, m9 end of gc all in code |
| D125 | "QC and reviewers never read the user's real vr-ide account, credential or state stores" | pass | tests: temp HOME/PATH/proc, PATH = temp fakes + 4 symlinked utilities, no real tool can be found (Rig asserts it); no account, ~/.claude or ~/.ssh read |

Counts: pass 7, n-a 1.

## Deviations / notes for the leader
- `cargo clean gc` is still nightly-only (`-Zgc`) on stable cargo as far as I know: on a stable toolchain the dry-run probe exits non-zero and `cargo_registry` is hidden (logged), as the plan's probe rule says. Not verified against a real cargo (never run). Its `Summary <n> files, <size> total` line is on stderr, hence `probe_stderr_for`.
- pip: `pip` first, `pip3` when `pip` is not installed (Ubuntu ships `pip3` alone on some setups); argv args are the plan's.
- npm sizes `<cache>/_cacache`; npm and pnpm rows are "up to" (verify/prune drop only unreferenced data); go/pip/yarn rows say "(whole cache)" and are exact (or "counted in part" when the walk hit its budget).
- Busy check also skips a process running exactly the confirmed command (`cargo clean gc` itself, another window's identical run); a file argument is read as a program only after an interpreter (node, python, bun, deno), so `vim ~/go` does not block go.
- m9 watch reads /proc at most once a second from the waiter loop (up to 2 s per read); an incomplete read does not end gc, the next look decides.
- Freed space per tool item is logged as the free-space change of `$HOME` (`$CARGO_HOME` for cargo), not measured per cache.
- DC6: a blocked tool row has empty argv; gradle's reason is `GRADLE_INFO`.
- Nothing left running: every background task finished; the m9 test's fake `sleep 20` is ended by the group TERM; no server, watcher or browser started.

## Fix round 1
Findings (review of f83e8ef, all in `crates/vr-ide/src/cleanup/cat/tools.rs`): 1 blocker yarn root, 2 major busy names, 3 minor one /proc reader in flight, 4 minor HOME unset, 5 minor m9 group gone. Logs in qa-artifacts/DC4/fix1/.

### Progress
- Read tools.rs, mod.rs exec_with/act_halting, prio::run, watchdog signal_group, fsx::walk byte count (directories count their blocks). Editing tools.rs next.
- All 5 fixes + tests written; green `cleanup::cat` 55/55 (fix1/cat-run1.log). Green copy saved as qa-artifacts/DC4/fix1/tools.rs.green.
- Red 1 (yarn `versioned: false` = reviewed behaviour): FAILED 18/2 (red-yarn.log), restored, cmp empty. Red 2 (busy names) running.
- Reds 2–5 done, each restored and cmp empty (watchdog.rs too; git diff of it empty). fmt: rustfmt on a scratch copy; the copy-back was denied, so the 6 hunks were applied with Edit; `cmp` with the rustfmt output empty, `cargo fmt --all --check` clean. Clippy running.
- Clippy exit 0; full lib 2791/1 (the failure is outside this diff, see Flakes); guards all ok; the `|| true` / `&& false` grep on the diff returned nothing. Done.

### Changes (crates/vr-ide/src/cleanup/cat/tools.rs only)
1. yarn root: `Tool.versioned` (yarn only). `target()` takes the printed folder's parent and requires its last part to be `v<digits>`. `place()` holds every folder check (canonical path, not `/`, not `$HOME` or above, a folder, and for a versioned cache an `only_versions()` root with `v<n>` folders + `.tmp` only, at most 1024 entries). `size()` = `place()` + walk. The label shows the root (shared `label()` helper). `clean()` reruns the probe for every tool except cargo, which names no folder: parse → target → place, and it refuses on a probe failure, a gone folder, a failed check, or a label that differs from a fresh `label(folder, partial ∈ {false,true})` ("the cache folder changed since the scan"). A cut probe reads Stopped/NoTime.
2. `names_of`: `python -m X` → X; corepack (as the program or as an interpreter's script) adds the next argument; any `npx` name adds `npm`.
3. `BuildWatch`: a non-blocking m9 look with at most one `/proc` reader in flight (`spawn_reader`, `try_recv`; a look while one is pending is skipped; an incomplete answer does not end gc). `procs_within` now reuses `spawn_reader`. The `Cell` import is gone.
4. `place()` refuses every folder when HOME is unset or relative ("HOME is not an absolute folder …"), at scan and at confirm.
5. The FAKE writes `/proc/$$/stat` before its sleep. The m9 test reads the pgrp, asserts it is not the test's own group, and polls up to 3 s until no live (non-Z) process of that group remains.
Tests: new `yarn_is_sized_and_checked_at_the_root_its_clean_removes`, `a_cache_folder_that_changed_since_the_scan_is_refused`, `no_absolute_home_refuses_every_cache_folder`, `the_build_watch_keeps_one_proc_reader_in_flight` (FIFO comm = a stuck read); `a_running_tool_blocks_…` extended with 6 cases, each in a fresh Rig, checked at scan for every tool row and at confirm (python3 -m pip, npx, npx-cli.js, corepack yarn, corepack.js pnpm, and `python3 -m http.server`, which must block nothing); the yarn fixtures print `<root>/v6`; the empty-yarn case prints `empty/v6`.

### Commands (logs in qa-artifacts/DC4/fix1/)
- green `cleanup::cat` → `ok. 55 passed; 0 failed` (cat-run1.log)
- red 1, yarn `versioned: false` (the reviewed behaviour) → `FAILED. 18 passed; 2 failed` (label `…/yarn/v6` vs `…/yarn`; folder-change test) (red-yarn.log)
- red 2, `-m` → script index 1, corepack/npx matches disabled → `FAILED. 19 passed; 1 failed` (`left: None right: Some("pip is running")`) (red-names.log)
- red 3, pending `Empty` falls through to a new reader → `FAILED. 19 passed; 1 failed` (`left: 20 right: 1`) (red-watch.log)
- red 4, a missing HOME falls back to a dummy path → `FAILED. 19 passed; 1 failed` (no_absolute_home…) (red-home.log)
- red 5, orch/watchdog.rs `kill_process_group` → `kill_process` (leader only) → `FAILED. 0 passed; 1 failed` (`group … still runs ["… (sleep) S …"]`) (red-group.log); watchdog.rs restored, cmp and git diff empty; the orphan sleep pid was checked and gone
- after each red: cp from tools.rs.green, cmp empty
- `cargo fmt --all --check` → clean
- clippy `--workspace --all-targets -D warnings` → `Finished`, exit 0 (clippy.log)
- `-p vr-ide --lib` → `FAILED. 2791 passed; 1 failed; 15 ignored` (lib-full.log): `cleanup::tests::a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` ("the child is gone", tests.rs:844)
- that test alone: run 1 FAILED (flake-reap.log), run 2 `ok. 1 passed` (flake-reap2.log)
- guards → hook_roots `ok. 9`, no_vr_team `ok. 2`, remote_guard `ok. 15` (guards.log)

### Flakes
- `cleanup::tests::a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` (DC3/master code: prio, watchdog, shim; nothing in this diff reaches it, `git status` shows only tools.rs changed): it failed in the full lib run and in one solo rerun, then passed on the second solo rerun while the host was heavily loaded (run-heavy queued about 3 min). It checks that the sh that ignores TERM is gone or a zombie right after `prio::run` returns. Not fixed here (out of scope). The leader should log it for the owner of prio/shim.

## QC adoption, minors and merge check
- Adopted QC tests as `crates/vr-ide/src/cleanup/cat/qc_tools_tests.rs` (declared in tools.rs with `#[cfg(test)] #[path = "qc_tools_tests.rs"] mod qc_tools;`). Renamed from `qc_tools.rs`: `place_audit_tests` treats only `*_tests.rs` files as test code and failed on the original name.
- Fixture adaptations (no assertion weakened): yarn fixture prints `<caches>/yarn/v6` with data under it (versioned folder rule); the home-above probe prints `<parent>/v6`; the single-element `for u in ["cat"]` loop became a direct call (clippy); hand-laid for rustfmt.
- Minor (a): tool item key is `all` plus `\t` plus the real canonical folder (`item_key`/`key_parts`); `clean()` compares paths, not the 200-char label. Test `two_folders_that_share_their_first_200_chars_are_told_apart_at_confirm`; the key assert in the listing test now reads `key_parts`. Red proof: label compare mutation -> FAILED (red_a.log), restored, cmp empty.
- Minor (b): `names_of` uses `after_options` (skips `-I`, `-u`, `-X dev`, other options until `-m` or the script). Cases added to the busy test. Red proof: loop disabled -> FAILED (red_b.log), restored, cmp empty.
- Merge check: fmt --check ok; clippy --workspace --all-targets -D warnings ok; lib 2840 passed, 1 failed (`cleanup::tests::a_real_200k_tree_with_a_2_s_box_returns_within_2_3_s`, timing test outside tools.rs; solo reruns 1/1/1 ok: rerun1-3.log); hook_roots 9, no_vr_team 2, remote_guard 15 ok; no `|| true`/`&& false` in the diff or the new file. Logs: qa-artifacts/DC4/merge/.
