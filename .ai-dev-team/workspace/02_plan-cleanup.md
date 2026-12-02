# System cleanup design (C0) — revision 2. Rev 1 reviewed in review_C0.md (CHANGES_REQUESTED: B1, B2, M1–M7, m1–m8). Status: rev 2.1 — APPROVED (review_C0.md re-check round 2; m13 added for DC2).

Scope (D129): only the team janitor (USER-14) runs unattended; system categories only from the Disk Cleanup view after the user's confirm. Code decides everything (USER-13). Decisions D127–D132.
Machine facts: `docker system df` > 60 s (never used); `docker image ls`, `ps -a`, `builder du` < 1 s; `cargo clean gc` with `--dry-run`; PSI present (cpu some avg10 ≈ 13 near idle); `/proc/locks` present; block queues `none`/`mq-deadline` ignore the idle IO class.

## Rev 2 changes
| Item | Change |
|---|---|
| B1 | No SIGSTOP anywhere (no Tracker pause/resume). On input: no new item starts, in-process walks pause; a running child finishes at nice 19 within its wall limit (`stall_after: None`). |
| B2 | Janitor removal needs ≥ 1 commit past base (branch reflog) AND merged, nothing changed ≥ 2 h, no live process naming the worktree; zero-commit worktree in AC-T12 tests. |
| m8 | `git worktree remove` only when `git status --porcelain --ignored` lists nothing but `target*`; else only the target goes. |
| M1 | `docker_dangling` = one category row, size "up to". |
| M2 | Throttle on /proc/pressure/{io,cpu} + unlink cap per batch; nice 19 kept; ionice best-effort, not claimed in AC-C4. |
| M3 | Scan never refused; blocks per item (tool's own process for tool categories, in-use path for path items); docker builds protected by buildkit. |
| M4 | Path removal = check → rename aside (same fs) → stop-aware non-recursive walker; leftovers finished next run. |
| M5 | Fixed child env, stdin /dev/null; a probe that fails, prompts or would install hides its category. |
| M6 | Rows DC1..DC7. |
| M7 | DC1 after P4-2b and P4-6; DC1 calls no team.rs code (own fsx.rs); DC3 declares every category id + stubs so DC4 ∥ DC5; S10a/M9/S9 orders explicit. |
| m1 | yarn/pip/go whole-cache wipes labelled "whole cache", unchecked (ask). |
| m2 | cargo_registry "up to" from `cargo clean gc --dry-run`; real freed size (statvfs delta) after. |
| m3 | Docker endpoint only from `docker context inspect`; ~/.docker/config.json never read (D125). |
| m4 | Confirmed run: overall deadline = sum of item limits, ≤ 30 min, plus Stop. |
| m5 | Open-workspace check both ways; node_modules outside git blocked; age walk over budget = unknown → blocked. |
| m6 | ioprio via `libc::syscall(SYS_ioprio_set)`; heavy-slot status lock-free from /proc/locks (owner DC1). |
| m7 | Latency gate: p95 within 10 % of idle OR p95 ≤ 16 ms, whichever is looser. |

## 1. Engine — `crates/vr-ide/src/cleanup/` (new top-level)
- `mod.rs`: `Cleanup` in App (`worker`, `rx`, `input: Arc<AtomicU64>`, `stop: Arc<AtomicBool>`, `janitor_next`, `registry_roots`, `view`). `cleanup::tick(app, now)` = one call in `event_loop::background_pass`: copies `app.input_count` changes into `input`, drains `rx`, starts the janitor when due, rewrites the registry entry when open roots change. No file I/O on the UI thread (counting fake probes test).
- `probe.rs`: injected `Clock`, `Probes`: free (`monitor::disk_usage`), load (`monitor::parse_loadavg`), PSI `some avg10` from /proc/pressure/{io,cpu} (fallback load), battery (/sys/class/power_supply), heavy slots busy lock-free (`HeavyConfig::resolve` paths → dev:ino → FLOCK line in /proc/locks; no flock taken, heavy.rs unchanged).
- `procscan.rs`: new code on the `team::plugin_dirs_in` pattern (no call into team.rs): per pid of our uid read cwd, root, exe, cmdline, comm, ≤ 20k fd links, maps paths; own thread, 2 s deadline; `InUse{paths, cmdlines, comms, complete}`; incomplete blocks every path item.
- `prio.rs`: every child via `Watchdog::command` with `SpawnOpts{stall_after: None}`; pre_exec `setpriority_process(None, 19)` + best-effort `libc::syscall(SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, 3<<13)`; worker thread lowers itself by tid; fresh thread per pass.
- `throttle.rs` (before every 256-entry batch and every item): input within 2 s → pause (checked every 50 ms); io some avg10 ≥ 30 or cpu some avg10 ≥ 60 → pause; io ≥ 10 → sleep 100 ms per batch; unlinks ≤ 512 per 100 ms. A pause never starts a new child and never stops a running one; only Stop or the deadline sends TERM (`Tracker::terminate`).
- `fsx.rs`: `walk` (st_blocks, openat+getdents, NOFOLLOW, same st_dev, iterative, budgeted, `Partial`); `state_dir_ok` (0700, owner euid); `aside(parent_fd, name, expect: (dev, ino, uid))` re-stat NOFOLLOW + compare + `renameat2(RENAME_NOREPLACE)` to `<parent>/.vr-ide-trash-<pid>-<rand>`; `drain(dir)` stop-aware explicit-stack remover through throttle, `fchmod u+w` on own dirs only; errors leave the aside dir; each run first finishes `.vr-ide-trash-*` of dead pids.
- `lock.rs`: `<state>/cleanup/run.lock` exclusive non-blocking flock O_NOFOLLOW + owner file; one pass per user across windows.
- `log.rs`: `<state>/cleanup/log-YYYYMMDD.txt` 0600, keep 14.
- `registry.rs`: `<state>/cleanup/open/<pid>` with that window's local roots; dead pids ignored.
- Time limits: scan 60 s wall incl. pauses (unreached: "not measured — Rescan"); janitor pass 60 s (child ≤ deadline − 3 s); confirmed run = sum of item limits ≤ 30 min; item limits probe 10 s, cargo clean/docker 10 min, caches 15 min, in-process drain 10 min; at deadline/Stop walks end at the next batch, child TERM then KILL after 3 s. dockerd may finish what it started (residual).
- Janitor gate (only unattended work): triggers at start, every 10 min, and heavy slot busy→free (via /proc/locks); needs input idle ≥ 30 s and (loadavg < cores/2 or free below floor); not on discharging battery < 30 % unless below floor. Scan and confirmed run ignore load/battery gates but throttle.

## 2. Categories
Every child: cwd `<state>/cleanup/`; stdin /dev/null; env without GIT_*, CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR, RUSTUP_TOOLCHAIN; env with COREPACK_ENABLE_DOWNLOAD_PROMPT=0, COREPACK_ENABLE_NETWORK=0, NO_UPDATE_NOTIFIER=1, npm_config_update_notifier=false, npm_config_fund=false, npm_config_audit=false, npm_config_offline=true (probes), YARN_ENABLE_TELEMETRY=0, PIP_DISABLE_PIP_VERSION_CHECK=1, PIP_NO_INPUT=1, GOTOOLCHAIN=local, GOPROXY=off, CARGO_NET_OFFLINE=true, RUSTUP_AUTO_INSTALL=0, DOCKER_CLI_HINTS=false, NO_COLOR=1, TERM=dumb. Program allowlist via absolute PATH entries; sudo/doas/pkexec/setuid refused; no shell. A probe that exits non-zero, times out, prompts, or hits an undownloaded corepack shim hides its category (logged). Pre = preselected (D128 auto); Ask = unchecked; off never shown.

| id | probe (read-only) | action argv | default | per-item blocks |
|---|---|---|---|---|
| `team` (janitor) | `git worktree list --porcelain`; branch reflog (`git reflog show --format=%H refs/heads/<b>`, oldest = base); `git merge-base --is-ancestor <tip> <main>` | (a) worktree target: aside+drain; (b) qa-artifacts `target*` > 2 h (any age below floor); (c) `.tmp-*` via plugin_src cleanup; (d) `git -c core.hooksPath=/dev/null -c core.fsmonitor=false worktree remove <wt>` (never --force) | auto (`cleanup.team = auto\|off`) | all must hold: tip ≠ base; tip merged into main; path under `<repo>/.claude/worktrees/` after symlink-free resolve; detached worktree only if its logs/HEAD shows ≥ 1 commit made in it; no reflog → keep; nothing under the worktree (sources, `.git/worktrees/<n>/{HEAD,index,logs/HEAD}`) changed for ≥ 2 h (walk over 20k budget = changed); no process cwd/fd/cmdline under or naming it; (d) only when `git status --porcelain --ignored` lists nothing but `target*`, else (a) only |
| `docker_dangling` | `docker image ls --filter dangling=true --format '{{json .}}'`, > 7 d: count, size "up to" | `docker image prune --force --filter until=168h`, one category row | pre | endpoint from `docker context inspect --format '{{.Endpoints.docker.Host}}'` (and DOCKER_HOST) must be unix://, else hidden; socket not accessible → hidden |
| `docker_build_cache` | `docker builder du --filter until=168h` | `docker builder prune --force --filter until=168h` | pre | endpoint check; buildkit keeps running builds |
| `docker_stopped` | `docker ps -a --filter status=exited --filter status=created --format '{{json .}}'` | `docker container rm <id>` (no -f, no -v), per item | ask | id `^[0-9a-f]{12,64}$` |
| `docker_tagged` | `docker image ls --filter dangling=false` minus images used by `docker ps -a` | `docker image rm <id>` (no --force), per item | ask | docker refuses in-use images |
| `cargo_targets` | walk `cleanup.code_roots` (default recent-workspace folders and parents, never $HOME or /) depth 4: `.git` + Cargo.toml + real target/ with CACHEDIR.TAG; age = newest mtime under target/*/{deps,.fingerprint/*} (5k stats; over budget = unknown) | `cargo clean --manifest-path <repo>/Cargo.toml --target-dir <repo>/target`; failure → skip + log | pre | open root of any window both ways (never listed); age < 14 d or unknown; any file < 24 h; in use; not git check-ignored or tracked files inside; uid ≠ euid; dev/ino changed since scan |
| `node_modules` | same walk, package.json + node_modules/ in a git repo; age = newest of package.json, lockfiles, node_modules/.package-lock.json / .modules.yaml, .git/index | aside + drain | ask | as cargo_targets with 30 d; no .git → blocked |
| `cargo_registry` | `cargo clean gc --dry-run`, "up to" | `cargo clean gc`; freed = statvfs delta | ask | cargo or rustc running |
| `gradle` | walk ~/.gradle/caches | none; size + reason, not selectable | info | — |
| `go_cache` | `go env GOCACHE` + walk | `go clean -cache` ("whole cache") | ask | go running |
| `pip_cache` | `pip cache dir` + walk | `pip cache purge` ("whole cache") | ask | pip running |
| `npm_cache` | `npm config get cache`, walk _cacache | `npm cache verify` | pre | npm running |
| `pnpm_store` | `pnpm store path` + walk | `pnpm store prune` | pre | pnpm running |
| `yarn_cache` | `yarn cache dir` + walk | `yarn cache clean` ("whole cache") | ask | yarn running |

No code path at all: docker volumes, sudo, other users' files, non-ignored files in a git repo, Downloads. Probe output parsed strictly (JSON lines or one path), 1 MiB cap, display-sanitized. Tests: fake tool binaries on PATH recording argv/cwd/env/stdin; temp git repos/trees; symlink swap between scan and removal; hostile .cargo/config.toml; DOCKER_HOST=tcp://; corepack shim; zero-commit worktree, merged worktree changed < 2 h ago, ignored .env.

## 3. Settings, view, command, notices, log
- Settings (user file only): `[team] disk_floor_gb = 20`; `[cleanup]` one key per category id = "auto"|"ask"|"off" (team: auto|off), `code_roots = []`, `docker_age_days = 7`, `target_age_days = 14`, `node_modules_age_days = 30`; parsed in new `vr-config/src/cleanup.rs`; settings.rs gains one field + one delegate.
- View `ui/cleanup_view.rs` over the editor area: rows by category (checkbox, label, size — "up to" for estimates, age, exact argv as second line); blocked rows show reason, not checkable; space toggles, `a` toggles a category, `r` rescans; "Clean selected…" → ConfirmDialog (count, total, every default-unchecked item now selected); run progress (`3/7 docker image prune…`, freed so far), Stop, deadline; LocalOnly.
- Entry: palette `cleanup.open` "Disk Cleanup…"; welcome button "Disk Cleanup" (`WelcomeHit::DiskCleanup`), never in a remote window; no default key (USER-5); one info notice per session when free space < floor.
- Notices: one summary per confirmed run; one per janitor pass when it freed something. Log: plan line (category, escaped item, size, quoted argv) before; result line (exit, statvfs delta or block reason) after.

## 4. Threat model delta
- SEC-C1 data loss: confirm for every system item; tool commands with fixed age filters; category-wide docker_dangling row; B2 janitor rules; ignored-only worktree removal; CACHEDIR.TAG/ignored/untracked checks; 24 h, in-use and open-root (both ways) blocks; rename aside; grep test: no `rm` argv, no `volume`, `system prune`, `-a`.
- SEC-C2 privilege: allowlist; sudo/doas/pkexec/setuid refused; root-only docker hidden; tests: sudo-named fake, grep "sudo".
- SEC-C3 injection: argv only; leading `-` paths rejected; docker id regex; strict capped parsing; cwd = state dir; M5 env.
- SEC-C4 symlinks/TOCTOU: NOFOLLOW, same device; dev/ino/uid compare then rename aside NOREPLACE; drainer never follows links.
- SEC-C5 concurrent instances: run.lock flock, registry, dead-pid trash recovery.
- SEC-C6 hostile repo: no repo file configures cleanup; worktrees confined to .claude/worktrees/; git without hooks/fsmonitor, GIT_* cleared; test: .git/worktrees/x/gitdir → $HOME.
- SEC-C7 remote docker: endpoint unix:// via `docker context inspect` only.
- SEC-C8 children: no SIGSTOP (shim keeps watching; no stopped process holds a cargo lock); wall limits, PDEATHSIG via shim, procscan deadline.

## 5. AC-C4 proof plan
- Priority: fake tool via prio; field 19 of /proc/<pid>/stat = 19 for child and grandchild; worker thread via /proc/self/task/<tid>/stat; ionice set, not asserted.
- Time box: fake clock for scan/janitor 60 s and run ≤ 30 min; real 200k-entry tree with 2 s box returns ≤ 2.3 s; a child TERMed at the deadline reaped within 3 s.
- Pause: synthetic input stops walk progress within 1 s; a running fake child keeps running (not state T); no new item until 2 s idle; fake PSI io 35 pauses the walk.
- Latency: `tests/cleanup_latency.rs` (release, heavy wrapper, #[ignore]): 500 keys into a 5k-line buffer via `event_loop::step` + TestBackend, key → frame; idle vs during a 200k-tree scan + CPU-busy fake cargo clean; gate p95 within 10 % of idle or p95 ≤ 16 ms; QC also records /proc/pressure/{io,cpu}, /proc/loadavg, worker /proc/<pid>/io on a real-machine copy.

## 6. Rows
| ID | Size | Files (owner) | Depends / order | AC |
|---|---|---|---|---|
| DC1 | M | `cleanup/{mod,probe,procscan,prio,throttle,fsx,lock,log,registry}.rs`, `cleanup/tests.rs`, `lib.rs` (mod line), `event_loop.rs` (one call), `app.rs` (one field), `vr-ide/Cargo.toml` (libc), `vr-config/src/cleanup.rs` (new), `vr-config/src/settings.rs` (field + delegate), `vr-config/defaults/settings.toml` | after P4-2b and P4-6; merges before S10a starts | AC-C4 (priority, box, pause) |
| DC2 (= P4-5) | M | `cleanup/janitor.rs` + tests, `i18n/{en,vi}.toml` (janitor notice) | after DC1 and P4-2b | AC-T12 incl. zero-commit worktree |
| DC3 | M | `cleanup/cat/mod.rs` (Category trait, registry of every id, stub tools.rs/projects.rs), `cleanup/cat/docker.rs` + tests | after DC1 | AC-C1' (docker), AC-C3 |
| DC4 | M | `cleanup/cat/tools.rs` + tests | after DC3; ∥ DC5 | AC-C3 |
| DC5 | M | `cleanup/cat/projects.rs` + tests | after DC3; ∥ DC4 | AC-C1' (cargo), AC-C3 |
| DC6 | L | `ui/cleanup_view.rs`, `commands/cleanup.rs`, `commands/{registry,mod}.rs`, `place_table.rs`, `ui/welcome.rs`, `ui/mod.rs`, `app.rs` (welcome hit arm, key routing), i18n, snapshots, `docs/commands.md`, `docs/cleanup.md` | after DC2, DC4, DC5, S9, S10a and M9 | AC-C1', AC-C3 |
| DC7 | S | `tests/cleanup_latency.rs`, QA report (real-machine copy; design QA window and --tui 80x24, light/dark) | after DC6 | AC-C4 |

DC2 ∥ DC3–DC5 (disjoint). i18n: DC2 then DC6. P4-5 = DC2; until DC2 merges the leader keeps cleaning by USER-8.
Confirm-on-return (D128/D129 detail): preselection (dangling images, build cache, cargo targets, npm, pnpm; ask for whole-cache wipes); ages 7/14/30 d (D128 confirmed); janitor 2 h quiet rule and 30 s idle gate; gradle info-only; Downloads dropped; dockerd priority outside AC-C4.

## Rev 2.1 (leader, re-check round 1 items; these lines override the rev 2 text above where they differ)
- M8: the janitor's "nothing changed for ≥ 2 h" walk skips `target*` and `.ai-dev-team/workspace/qa-artifacts/`; a build running there is caught by the process check. Over-budget walk of the remaining tree still counts as changed. Test: a merged ≥ 1-commit worktree with a target of > 20k files is cleaned.
- M9: PSI throttle is relative: at the start of a scan/run/janitor pass take a baseline (median of 3 reads over 2 s); pause only when io or cpu `some avg10` > baseline + 20 points; slow mode (sleep 100 ms per batch) only when > baseline + 10; at least one batch per second is always guaranteed; the progress line shows "throttled: system busy" while slowed or paused. Tests: fake PSI that stays high still progresses ≥ 1 batch/s; a 200k-entry scan at a high-but-steady PSI finishes within its box on fake time.
- M10: before every rename-aside, append `{path, dev, ino, time}` to `<state>/cleanup/trash.list` (0600, flock); the drain and every later run (janitor or view) only drain listed entries whose dev/ino still match, then drop them from the list; this continues a deletion the user confirmed (D129 holds). `.git/info/exclude` is never edited. The view shows leftovers as "pending removal". Test: crash after rename → next run finishes it; an entry whose dev/ino no longer match is dropped without deleting.
- m9: while `cargo clean gc` runs, procscan watches for a new cargo/rustc process of the user; on one, gc gets TERM (regenerable) and the log says why.
- m10: /proc/locks device is hex `MAJ:MIN`; parse as hex, match inode + major/minor of the lock file's st_dev; a missing lock file = free; ignore `->` waiter lines; fixture test with a hex line.
- m11: the main branch = the repo's `init.defaultBranch`-independent rule: the branch the main worktree has checked out (`git -C <repo> symbolic-ref --short HEAD`); an expired reflog or `core.logAllRefUpdates=false` → keep, logged once per pass.
- m12: drop YARN_ENABLE_TELEMETRY (Berry-only) or keep it harmlessly; also clear GOFLAGS, RUSTC_WRAPPER, CARGO_BUILD_RUSTC_WRAPPER; `git status` runs with `--no-optional-locks` and the same hooks/fsmonitor `-c` flags; fsx documents that the rename fallback (team::rename_noreplace falls back to plain rename on EINVAL/NOSYS) is safe only because the aside name is random and fresh, and checks the target does not exist right before.
- m13 (re-check round 2): a detached HEAD in the main worktree → keep every worktree, logged once per pass, janitor test (DC2).

## Notes carried from DC1 QC (leader)
- DC2: filter items whose owner is not our uid before calling aside (DC1 adoption also makes aside refuse them); decide whether drain may unlink foreign-uid entries inside our own folders (e.g. files a container wrote) — default: leave them and report the folder as Left.
- DC2: with cleanup.team off the registry open/<pid> entry is still written so other windows see the root (by plan); say so in docs/settings text.
- From DC3 (leader): DC6 shows "size unknown" for docker rows listed without a measured size (bytes 0 + label note today). Confirm-on-return: one real-docker check that BUILDX_BUILDER=<context> with a pinned DOCKER_HOST reaches that context own builder (team never runs the real docker).
- From DC5 (leader, D168): DC6 uses `blocked` (not argv) for project rows and shows "move aside, then remove <path>".
