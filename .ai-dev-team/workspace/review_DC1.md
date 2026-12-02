# Review DC1 — cleanup engine core (team/dc1 @ 03aca09)

Verdict: **CHANGES_REQUESTED** (5 major, 6 minor)

## Findings

1. [major] crates/vr-ide/src/cleanup/procscan.rs:225-241 — D148 exception passes processes that hold files in team targets (USER-14 "when no process uses them").
   Scenario: `crates/vr-server/src/main.rs:33` makes this repo's own vr-server NotDumpable. QC runs `./target-qc/debug/vr-server` from a worktree (or a `setcap cap_net_bind_service` node runs `node server.js` there). cwd, exe, fd and maps are hidden. The fd/maps owner is root, so `refusal_mark` returns "non-dumpable". The cmdline has no absolute path under the target, so `uses()` returns false and the target counts as free. The cmdline gate means nothing: `/proc/<pid>/cmdline` is 0444 even for non-dumpable processes (checked on ssh-agent 15058). The premise of D148 ("build tools are never non-dumpable or capable") is false for this repo.
   Fix: accept a marked process only when argv[0] is absolute, or a bare name that resolves under a system prefix (`/usr`, `/bin`, `/sbin`, `/lib*`) and not under `$HOME` or any candidate, AND no non-option argument is a relative path. ssh-agent, gpg-agent and `systemd --user` still pass. Otherwise keep the scan incomplete. Add a test with a fake non-dumpable process started by relative path from inside a target.

2. [major] crates/vr-ide/src/cleanup/mod.rs:347-352 — the full janitor pass reruns every 30 s for as long as a heavy slot is busy.
   Scenario: a test run holds a slot while load is below cores/2. Each report has `heavy_busy=Some(true)`, which extends `recheck_until` and sets `short`. The whole pass then runs every 30 s with no end: 2 s PSI baseline, run.lock, log lines, `finish_pending`, and DC2's body (git, procscan, 20k-entry walks). That adds load during builds. The plan asks for a trigger on busy→free, not a rerun while busy. Untested: `a_busy_heavy_slot_…` covers only `Hold::Load`.
   Fix: a 30 s recheck that finds the slot still busy returns after the probe (a new `Hold::HeavyBusy`, no lock and no body) unless free space is below the floor. Run the full pass on the first look that finds the slot free. Add a test.

3. [major] crates/vr-ide/src/cleanup/fsx.rs:194-199, 379-381 — walk and drain cross a same-filesystem bind mount.
   Scenario: a host-visible bind mount (from fstab or a systemd unit) sits under an item that gets moved aside. Its `st_dev` equals the root's. `rename` of the parent succeeds, and drain enters the mount and unlinks the bind source's files. Only the final `unlinkat` of the mountpoint fails (EBUSY). Reachability depends on admin setup (uncertain), but the impact is loss of data outside the team's output (USER-8).
   Fix: on every directory fd, `statx` with `STATX_MNT_ID` (or `STATX_ATTR_MOUNT_ROOT`) and compare against the root. On a mismatch, drain stops (`Failed`) and walk marks `partial`.

4. [major] crates/vr-ide/src/cleanup/fsx.rs:289-320 — nothing checks that the renamed folder is the one the scan checked.
   Scenario: between `statat` (289) and `rename_noreplace` (319), a tool swaps the folder (for example an atomic directory replace). The new folder is moved to `.vr-ide-trash-*`. Drain and `finish_pending` see the dev/ino mismatch and drop the list entry without deleting, so the user's fresh folder stays hidden under the trash name and nothing ever restores it.
   Fix: after the rename, `statat(to, NOFOLLOW)`. If it does not match `expect`, rename it back with NOREPLACE, drop the list entry and return an error. If the rename back fails, log it and keep a marked entry. Add a test through a test-only hook between check and rename.

5. [major] crates/vr-ide/src/cleanup/registry.rs:380-411, mod.rs:429-442 — the open-roots registry fails open (SEC-C5, m5, and AC-C1' "open workspace never listed").
   Scenario: with the disk nearly full, `write_entry` fails (ENOSPC). Only a warning is logged, and `registry_roots` is still set, so the write is never retried. Separately, `open_roots` returns an empty list on any `read_dir` error and empty roots for an entry it cannot read. A pass in another window then sees no open roots, and DC5 lists that window's open repo target.
   Fix: set `registry_roots` only after the writer reports success, and retry on the next tick. `open_roots` returns a completeness flag (any error other than NotFound means incomplete), and callers block every project-path item when it is incomplete, the same way procscan does.

6. [minor] fsx.rs:390-402 — the drain root is checked by `statat` and then reopened by name, and `open_own` checks only `st_dev`. Also compare the `st_ino` of the opened fd.

7. [minor] procscan.rs:125, 197-207 — `rd.flatten()` and the ignored fd `read_link` errors drop /proc errors silently, against D147 ("any other /proc error blocks"). Route the errors that are not "gone" to `note()` or `failed()`.

8. [minor] procscan.rs:44-56 — `uses(dir)` compares against the canonical paths /proc reports. A non-canonical `dir` (a symlinked home, or a worktree path recorded through a link) is reported as not in use. Canonicalize inside `uses`, or take a canonical-path type.

9. [minor] fsx.rs:375-386 — `open_own` opens with O_RDONLY before `fchmod`. An own folder with mode 0o000 or 0o300 fails with EACCES, the entry stays `Left` and is retried with a log line on each pass. Fix: on EACCES, re-check dev/ino with `statat`, then `fchmodat(parent, name, 0o700)` and reopen.

10. [minor] place_audit_tests.rs:166 — the `"cleanup/"` prefix also exempts DC3–DC6 files (tool children, `code_roots` walks) from the place audit. List DC1's files one by one; later rows add their own entries.

11. [minor] throttle.rs:165-176 — only this window's input pauses its pass, so typing in a second vr-ide window does not pause it. Share a last-input stamp across windows, written off the UI thread at most once per second, or record this as a known limit for DC7.

## Brief answers
- Q1: see finding 1. Apart from that, other errors fail closed: spawn failure or the deadline, a refusal without a mark, an unreadable cmdline, an odd errno and the fd cap all keep the scan incomplete. Findings 1 and 7 are the exceptions.
- Q2: rename stays in the same directory, so the same mount, and a mountpoint gives EBUSY. No symlink is followed (NOFOLLOW at every level). The walker stays in its root apart from same-fs bind mounts (finding 3). trash.list resume, dev/ino checks and the 0700 owner check are fine. TOCTOU: finding 4. Nothing beyond the caller's item is touched in DC1; the removal rules are DC2's.
- Q3: nice 19 / idle IO are per thread and inherited correctly; the PSI-relative throttle and 1 batch/s match M9; the 30 s recheck does not (finding 2).
- Q4: run.lock is correct across windows; registry: finding 5; a remote window returns at once.
- Q5: settings come only from the user file, parse key by key, and the defaults match D128. The lib.rs and Cargo.lock deviations (libc was already locked; no new package, so no audit needed) are accepted; place_audit: finding 10.
- Q6: `git diff master...HEAD | grep -E '^\+' | grep -E '\|\| true|&& false'` is empty. The 38 mutations are concrete and two survivors were closed with new tests.
- Q7: USER-13 holds: every decision is made by code. D125 holds.

## Rule check DC1
| Rule | Status | Evidence |
|---|---|---|
| USER-4 | pass | writes only `<state>/cleanup`; priority on own thread and children |
| USER-8 | fail | finding 3 (data outside team output) |
| USER-13 | pass | gate, throttle and procscan decide in code |
| USER-14 | fail | finding 1 |
| D125 | pass | no account stores read; cmdlines not logged |
| D147/D148 | fail | findings 1, 7 |
| D127–D129 | pass | only the janitor hook runs unattended |
| SEC-C1 | fail | findings 3, 4 |
| SEC-C4 | fail | findings 3, 4, 6 |
| SEC-C5 | fail | finding 5 |
| SEC-C8 | pass | no SIGSTOP; TERM then KILL; procscan deadline |
| M9 / M10 / m10 | pass | throttle.rs, trash.list, hex /proc/locks |
| AC-C4 (DC1 part) | pass | /proc nice tests; time boxes on fake time |
| Red-proof grep | pass | empty |

## Files read
crates/vr-ide/src/cleanup/{fsx,procscan,mod,throttle,prio,probe,lock,log,registry}.rs — read; crates/vr-ide/src/cleanup/tests.rs — read in part (swap, crash-resume and heavy-recheck tests); crates/vr-config/src/cleanup.rs, crates/vr-config/src/settings.rs (diff and `apply_table`), crates/vr-config/src/lib.rs, crates/vr-config/defaults/settings.toml, crates/vr-ide/{Cargo.toml,src/app.rs,src/event_loop.rs,src/lib.rs,src/place_audit_tests.rs} — read; Cargo.lock — read (one line).

---

# Round 2 — fix round 1 (6b36e04, diff 03aca09..6b36e04)

Verdict: **APPROVED** (all 11 earlier findings closed; 5 new minor findings, none blocking)

## Earlier findings
| # | Status | Evidence |
|---|---|---|
| 1 | closed | `plain_start` (procscan.rs) applies D149 and adds the program to `paths`. The real non-dumpable relative-start test is red under R1. |
| 2 | closed | `Ctx.recheck` + `full_due`: a busy recheck returns `Hold::HeavyBusy` after the probe, and a full pass still runs every 10 min. Tested. |
| 3 | closed | `mount_id` via statx `MNT_ID` (fail-closed when absent), checked on every folder in walk and drain. The test uses a seam, but folders without a fake id still go through the real statx. |
| 4 | closed | Post-rename check, rename back with NOREPLACE, `r1` restore entries. Never drained. |
| 5 | closed | Entry recorded only after a successful write, retried every 5 s. `OpenRoots{complete}` fails closed through `holds`. |
| 6 | closed | `open_own(.., want)` compares the inode of the opened fd. |
| 7 | closed | Listing and fd-link errors go to `note`/`failed`. |
| 8 | closed | `uses` checks the canonical `dir` and `arg_paths` resolved through links. |
| 9 | closed | `open_unreadable`: O_PATH + NOFOLLOW, inode check, chmod through `/proc/self/fd`. |
| 10 | closed | DC1 files listed one by one. |
| 11 | closed | Shared `input.stamp` mtime, written at most once per second off the UI thread. |

## D150
- (a) Accepted. A same-uid attacker gains nothing from a `(word)` argv: it can already delete or keep the targets itself, and the janitor only removes the team's own output. So this is not a trust boundary. A stray process needs a kernel mark AND an argv of exactly one `(word)`. Outside systemd helpers that combination is rare and has to be deliberate. The parent condition adds little, because a terminal's `bash` or `systemd --user` both pass `plain_start` (see m2).
- (b) Accepted. It is stricter and fail-closed. Cost: one marked process that fails `plain_start` anywhere stops the janitor until it exits. The reason is logged.
- (c) Accepted.
- (d) Accepted. Consequence: typing in a window with no folder open does not pause other windows' passes. This matches D-DC1-2.

## Test robustness
- The whole-machine scan retries up to 5 times, but only on `complete == false`, which is the fail-closed direction. The `uses`/`runs` assertions are checked on the final complete scan while the `sleep` child is still alive, so a fail-open defect cannot hide behind the retry.
- The two flock tests wait 2 s via `eventually`. A fork in another thread holds a copy of the fd until exec, and in production that only yields `locked_elsewhere`, which is harmless. No defect hidden.
- The `|| true` / `&& false` grep on the fix diff is empty.

## New findings (minor)
- m1 procscan.rs `plain_start` — a relative path inside an option value passes, e.g. `/usr/bin/node --import=./target/x.js` from a hidden cwd. Fix: treat an option whose `=` value contains `/` but does not start with `/` as a relative argument.
- m2 procscan.rs `plain_helper` — the parent check accepts any plain parent. Tighten it to what D150 means: the parent's resolved program is the systemd binary (`/usr/lib/systemd/systemd` or `/lib/systemd/systemd`), and optionally the title is on an allowlist (`(sd-pam)`).
- m3 fsx.rs `open_unreadable` — it chmods before `open_own` checks the mount id, so an own folder that is the root of a same-fs bind mount gets its mode changed to 0700 before the drain refuses it. Fix: check `mount_id(p)` on the O_PATH fd before the chmod.
- m4 registry.rs `OpenRoots::holds` — the comparison is lexical only. Canonicalize both sides as `uses` now does, so a root registered through a link still holds.
- m5 mod.rs / throttle.rs `touch_input_stamp` — every second of typing truncates and rewrites a file, even when `cleanup.team = off` and no pass runs. Use `utimensat`/`futimens` on the existing file (metadata only), and skip it when no pass can run.

## Rule check DC1 (round 2)
| Rule | Status |
|---|---|
| USER-4, USER-8, USER-13, USER-14, D125, D147–D150 | pass |
| SEC-C1, SEC-C4, SEC-C5, SEC-C8 | pass |
| M9 / M10 / m10, AC-C4 (DC1 part) | pass |
| Red-proof grep | pass (empty) |

## Files read (round 2)
crates/vr-ide/src/cleanup/{procscan,fsx,mod,registry,throttle}.rs (diff) — read; crates/vr-ide/src/place_audit_tests.rs (diff) — read; crates/vr-ide/src/cleanup/tests.rs — read in part (`eventually`, whole-machine scan, uses test).
