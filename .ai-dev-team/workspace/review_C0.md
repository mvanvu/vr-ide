# Review C0 — system cleanup design (02_plan-cleanup.md) at master 4b59144

Verdict: **CHANGES_REQUESTED** (2 B, 7 M, 8 m)

## Files read
- `$TEAM_WS/02_plan-cleanup.md` — read; `01_spec-p4.md` Track C, C revision, T item 11 — read; `decisions.md` D127–D129, `user-rules.md` USER-4/8/13/14 — read.
- Code checked: `orch/watchdog.rs`, `orch/shim.rs` (1–140), `orch/heavy.rs:166,250-300`, `ai/team.rs:51,268-285,700-870,956`, `ai/plugin_src.rs:1474-1512`, `monitor.rs:123,211`, `event_loop.rs:18,256-300,400`, `app.rs:243,1674-1857`, `ui/welcome.rs:97`, `Cargo.lock` (libc, rustix 1.1.6), `vr-config/src/settings.rs:133,563`, `/sys/block/*/queue/scheduler`, `cargo clean gc --help`.
- Guard note: a `grep` over `orch/shim.rs` was denied by the ai-dev-team guard (pattern matched its stop/kill words); the file was read with the Read tool instead, no command was retried.

## Blocking
**B1 — §1 "Watchdog gains Tracker::pause()/resume() (SIGSTOP/SIGCONT to a tracked group only; SEC-O8 holds)" + "non-docker child SIGSTOP".** The tracked group is led by the shim (`watchdog.rs:214-219`, `shim.rs:6-13`), so a group SIGSTOP stops the shim too: if vr-ide dies while paused, nobody watches the pidfd and the group stays stopped forever (SEC-O8 broken). A stopped `cargo clean gc` holds the cargo package-cache lock, so every user `cargo build`, rust-analyzer check and team heavy build blocks for as long as the user types (paused precisely because the user is active); a stopped `cargo clean` holds the target build lock. The shim's wall clock and `SpawnOpts.stall_after` keep running while stopped, so resume can meet an immediate TERM. Fix: no SIGSTOP. On input, stop starting items and pause in-process walks only; a running child keeps running at nice 19 (worst case bounded by its wall limit). Delete pause/resume from C1 and AC-C4's "fake child state T" check; spawn cleanup children with `stall_after: None`.

**B2 — §2 `team` row "merged check", §1 janitor trigger "`.claude/worktrees/` mtime changes".** A task worktree just created from master has a branch tip equal to master, so it counts as "merged" and is clean. Creating it changes `.claude/worktrees/` mtime, which triggers the janitor (input is idle while the user is away), and the janitor then removes the target (a) and the worktree itself (d) under a starting agent. The process check misses it because subagents run inside the leader's process, whose cwd is the main repo. Fix (in code): a worktree or its target is removable only when (1) its tip is reachable from main AND not equal to main's tip at creation (store the base oid at creation, or require ≥ 1 commit in `base..tip`), (2) nothing under the worktree (including `.git/worktrees/<n>/{HEAD,index,logs/HEAD}`) changed for ≥ 2 h, and (3) no live process cmdline or cwd names it. Add the zero-commit fresh worktree to the AC-T12 test set.

## Should fix
**M1 — `docker_dangling` "one item each" + "space toggles".** `docker image prune --filter until=168h` removes every matching dangling image when it runs, including ones the user unchecked or ones that became dangling after the scan. Fix: one category-level row (count + total), no per-image checkbox.

**M2 — §1 prio.rs ioprio idle / AC-C4.** On this machine every block queue uses `none` or `mq-deadline` (checked in /sys), and neither honours IOPRIO_CLASS_IDLE, so IO priority does nothing. AC-C4 passes on paper only. Fix: walks and in-process removal throttle themselves on `/proc/pressure/io` (some avg10 above a threshold → sleep) and batch-limit unlinks; wait on PSI between items before starting a child; the latency test records io PSI.

**M3 — §1 "refused while the user's build/git comm set … is active".** `java` (any IDE), `git` (agents, editors) and a busy heavy slot (the team) are present almost all the time, so Disk Cleanup always refuses. The rule also refuses the read-only scan, and it misses docker builds (the CLI comm is `docker`; buildkit runs inside dockerd). Fix: never refuse the scan. Block per item: a matching process whose cwd or open files are under the item path, or the tool's own process for its category (cargo/rustc → `cargo_registry`). Rely on buildkit's in-use protection for `builder prune` and say so.

**M4 — `node_modules` and janitor removal via `team::remove_tree` (team.rs:705).** It cannot be stopped, paused or time-boxed, contradicting "in-process removal pauses" and the 60 s janitor box. It aborts on the first error, leaving a half-deleted `node_modules`, and has `MAX_DEPTH` 32. Fix: run the dev/ino/uid check, then `rename_noreplace` aside to `.vr-ide-trash-<id>`, then delete with a stop-aware walker. The next pass finishes leftovers.

**M5 — §2 child environment.** `pnpm store path` and `yarn cache dir` behind corepack can download a package manager or prompt, and npm/yarn run update checks over the network, so these "read-only probes" write and fetch. Fix: stdin `/dev/null`; `COREPACK_ENABLE_DOWNLOAD_PROMPT=0`, `COREPACK_ENABLE_NETWORK=0`, `NO_UPDATE_NOTIFIER=1`, `npm_config_update_notifier=false`; a failure hides the category.

**M6 — §6 row IDs.** C1, C2 and C3 already exist (`02_tasks.md:16,17,30`, `04_dev_C1..C3.md`, `review_C2/C3.md`), so notes and reviews would overwrite each other. Rename the rows to DC1–DC7.

**M7 — §6 ordering and ownership.** C1 edits `settings.rs` without being ordered against P4-6 (`ai.edit_all_workspaces`). "Merge master first" for S10a (app.rs) and M9 (commands) is not an order. C1, C2 and C5 use `team.rs` internals (`remove_tree`, `scan`, `plugin_dirs_in`, `check_root`), which P4-2b reshapes, but C1 neither depends on P4-2b nor owns `team.rs`. C4 and C5 run in parallel, and both must register in C3's `cat/mod.rs`. Fix: C1 after P4-2b, owning a move of these helpers into `cleanup/fsx.rs`; C1 ordered after P4-6; C6 after S10a and never ∥ M9; C3 declares every category module and the list up front.

## Minor
- m1 `yarn cache clean`, `pip cache purge` and `go clean -cache` wipe the whole cache, while the spec says "unused entries", and Go trims itself. Label the action "whole cache" and add the preselection to confirm-on-return.
- m2 `cargo_registry`: the size comes from walking the whole registry, but flag-less `cargo clean gc` removes only entries past cargo's default ages (uncertain, not run). Size it from `cargo clean gc --dry-run`.
- m3 Get the docker context endpoint from `docker context inspect`, never by parsing `~/.docker/config.json` (it holds `auths`, D125).
- m4 "A child's limit never past pass deadline − 3 s": the confirmed removal run has no pass deadline. Define one or drop the clause.
- m5 The open-workspace block must work both ways: a repo that contains an open root, and an open root that contains the repo. Without `.git` a `node_modules` is blocked. The > 5k-stat age result counts as unknown and blocks.
- m6 ioprio needs `libc::syscall(SYS_ioprio_set, …)` because libc has no wrapper; `slot_status()` takes each free slot's flock briefly (heavy.rs:253), so it can race run-heavy.sh. Add a lock-free read.
- m7 On a load-20 machine, a latency gate of only "within 10 %" is flaky. Add an absolute floor (for example +2 ms p95).
- m8 Without `--force`, `git worktree remove` still deletes ignored files (`.env`, local notes). The janitor requires `git status --porcelain --ignored` to show only `target*`.

## Rule check C0
| Rule | Result | Evidence |
|---|---|---|
| D129 nothing system-wide without confirm | pass | §1 last bullets, §2 header; only `team` is unattended |
| Data loss / non-regenerable without confirm | fail | B2, M1, M4, m8 |
| Docker command semantics | fail | M1; container rm without -v/-f and image rm without --force are safe |
| `cargo clean gc` semantics | n-o | help checked; flag-less behaviour not run (m2) |
| npm verify / pnpm prune / yarn clean semantics | pass | regenerable; m1 labels |
| SEC-C2 privilege | pass | allowlist, setuid/sudo refusal, docker-group only |
| SEC-C3 injection | pass | argv only, cwd in state dir; M5 env gap |
| SEC-C4 TOCTOU/symlinks | pass | openat NOFOLLOW + dev/ino; M4 for partial state |
| SEC-C5 concurrent instances | pass | flock run.lock, registry |
| AC-C4 priority / pause / responsiveness | fail | B1, M2 |
| SIGSTOP safety per tool | fail | B1 |
| USER-13 decisions in code | pass | no model step; B2 fix is code |
| Rows ≤ L, file-disjoint in parallel | fail | M7 (cat/mod.rs), M6 IDs |
| Overlaps S9/S10a/P4-2b/M9 ordered | fail | M7 |
| Code claims true at 4b59144 | fail | true: plugin_dirs_in 772, scan 858, remove_tree 705, check_root 273, disk_usage 211, parse_loadavg 123, slot_status 250 pub, Watchdog::command 217, input_count 243, background_pass 256, WelcomeHit 97, libc in lock, rustix 1.1.6; false: "SEC-O8 holds" under pause (B1), remove_tree "pauses" (M4) |

## Re-check round 1 (rev 2)
Verdict: **CHANGES_REQUESTED** — no blocker left; 3 new M items, 4 new m items. Probes run: `cat /proc/pressure/{io,cpu}`, `/proc/loadavg`, `head /proc/locks`, `stat -f`; code: `heavy.rs:171,232` (`resolve`, `slot_lock` pub), `team.rs:680` (`rename_noreplace`).

Earlier items: B1, B2 (logic), M1, M3, M5, M6, M7, m1–m8 are fixed as described. M2 and M4 are fixed, but the fixes bring in M9 and M10. B2's fix brings in M8.

New items:
**M8 — §2 `team` blocks "nothing under the worktree … changed for ≥ 2 h (walk over 20k budget = changed)".** This walk includes `target*`, and a real worktree target holds well over 20k entries. So every built worktree counts as "changed", and (a) and (d) never fire: AC-T12's merged worktree with a 1 GB target is kept. Fix: the quiet walk skips `target*` and the qa dirs (a running build in them is already caught by the process check). It covers sources and `.git/worktrees/<n>/{HEAD,index,logs/HEAD}` only. The test uses a target with more than 20k files.

**M9 — §1 throttle.rs thresholds.** On this machine io `some avg10` is 19.2 at load 7.7 right now (cpu 8.9). So "io ≥ 10 → sleep 100 ms per 256 entries" is always on: about 2.5k entries/s, and a 200k-entry scan cannot finish inside its 60 s box. At load ~20 (team builds), io ≥ 30 or cpu ≥ 60 pauses indefinitely, so a confirmed run makes no progress for its full 30 min. avg10 lags 10 s, and the drain's own IO raises io PSI, so the run throttles itself and swings between pausing and running. Fix: compare against a baseline taken when the scan or run starts (pause at baseline + 20 points rather than at an absolute value); guarantee at least one batch per second so a confirmed run always finishes; show "throttled: system busy" in the progress line. The test uses a fake PSI that stays above the threshold and asserts progress.

**M10 — §1 fsx `aside` → `<parent>/.vr-ide-trash-<pid>-<rand>`, "each run first finishes `.vr-ide-trash-*` of dead pids".** The aside dir sits inside the user's repo (next to `node_modules`, or in the worktree). It is not git-ignored, so `git status` shows it as untracked, and an agent's `git add -A` would commit it. A run cannot find leftovers across the machine without a record, and the next run may be never. Fix: before the rename, append `{path, dev, ino}` to `<state>/cleanup/trash.list` (0600). The janitor drains only listed entries whose dev/ino still match; this continues a deletion the user confirmed, so D129 holds. Never edit `.git/info/exclude` (it is the repo's file). Drain right away and show any leftover in the view as "pending removal".

Minor:
- m9 There is no SIGSTOP now, but a running `cargo clean gc` (up to 15 min at nice 19) still holds the package-cache lock, so a user `cargo build` or rust-analyzer check started meanwhile waits. Fix: while `cargo_registry` runs, procscan watches for a new cargo/rustc process and TERMs gc (a safe interruption, regenerable), with "stopped: cargo started" in the log.
- m10 `/proc/locks` prints the device as hex `MAJ:MIN` (here `103:02` = 259:2), and on btrfs or overlay it can differ from `st_dev`. Parse it as hex, match on inode plus major/minor, count a missing lock file as free, and ignore `->` waiter lines. Add a fixture test with a hex line.
- m11 Main branch and reflog details. Say how the main ref is chosen (`refs/heads/master`, or `main`, the first that exists, or the team's configured branch). With `core.logAllRefUpdates=false` or an expired reflog (90 d) the branch counts as "no reflog → keep", and a stale worktree is then kept forever. Log it once per pass so the leader's USER-8 cleanup sees it. `git worktree add -b` does write the creation entry, so the normal path works.
- m12 Env. `YARN_ENABLE_TELEMETRY` is Berry-only; Yarn classic needs nothing for `cache dir/clean`. Also clear `GOFLAGS`, `RUSTC_WRAPPER` and `CARGO_BUILD_RUSTC_WRAPPER` (cargo may run `rustc -vV` and start an sccache server). Run `git status` with `--no-optional-locks` and the same `-c core.hooksPath=/dev/null -c core.fsmonitor=false`. `renameat2` NOREPLACE: `team::rename_noreplace` falls back to a plain rename on EINVAL/NOSYS. That is safe here only because the aside name is random and fresh; state this in fsx.

### Changed rows
| Rule | Result | Evidence |
|---|---|---|
| Data loss / non-regenerable without confirm | pass | B2, M1, M4, m8 fixed; M10 leftover is regenerable data, still to fix |
| Docker command semantics | pass | category row; context inspect |
| `cargo clean gc` semantics | pass | `--dry-run` sizing, statvfs delta; m9 residual |
| AC-C4 priority / pause / responsiveness | fail | M9 (throttle starves or never finishes at this machine's PSI) |
| SIGSTOP safety per tool | pass | none sent; m9 lock residual |
| Rows ≤ L, file-disjoint in parallel | pass | DC IDs; DC3 stubs; DC2 ∥ DC3–5 disjoint |
| Overlaps ordered | pass | DC1 after P4-2b/P4-6 before S10a; DC6 after S9/S10a/M9 |
| Code claims at 4b59144 | pass | `HeavyConfig::resolve`/`slot_lock` pub (heavy.rs:171,232); `rename_noreplace` team.rs:680 (DC1 re-implements, no call) |
| AC-T12 reachable | fail | M8 |

## Re-check round 2 (Rev 2.1)
Verdict: **APPROVED** (one minor note, not blocking).

| Item | Result | Evidence |
|---|---|---|
| M8 | fixed | The quiet walk skips `target*` and qa-artifacts; the > 20k-file target test is added |
| M9 | fixed | Pause and slow mode are relative to the baseline (+20 / +10); ≥ 1 batch/s is guaranteed; a "throttled" line is shown; there are tests for steady-high PSI and for the 200k scan on fake time |
| M10 | fixed | `trash.list` is written before the rename (0600, flock); only matching dev/ino entries are drained; there is a test for a crash after the rename; `.git/info/exclude` is never edited |
| m9 | fixed | gc gets TERM when a new cargo/rustc of the user starts, and the log says why |
| m10 | fixed | Hex MAJ:MIN parsing, inode + major/minor match, missing lock file = free, `->` lines ignored, fixture test |
| m11 | fixed, note m13 | Main = the branch the main worktree has checked out; an expired reflog or no reflog → keep + log |
| m12 | fixed | GOFLAGS and the rustc wrapper variables are cleared; `--no-optional-locks` + `-c` flags; the rename fallback is documented |

- m13 (new, minor): with the main-branch rule, "merged" means merged into whatever the main worktree has checked out. That is data-safe, because the commits stay reachable. But when the main worktree's HEAD is detached, `symbolic-ref` fails, and the plan does not say what follows. State: detached main HEAD → keep every worktree, logged once per pass, and add it to the janitor tests. DC2 can apply this without another design round.
