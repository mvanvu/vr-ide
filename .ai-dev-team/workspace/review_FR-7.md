# Review FR-7 (install.rs flake)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-remote/tests/install.rs (diff read in full; callers at 276-316, 143, 799 followed): read
- crates/vr-remote/tests/bin/fake-ssh (contract for `$0`, upload.pid): read
- $TEAM_WS/04_dev_FR-7.md: read

## Root cause check
Confirmed. `fs::copy` opens a write handle on the new executable; a sibling thread's fork/exec in that window inherits the fd, so `exec` of that file returns ETXTBSY; the product maps a spawn failure to `NoSsh`, which is correct. The second race (cancel before fake-ssh wrote `upload.pid`) is real: `upload.pid` is written only in the `stall:*vr-server.tmp*` branch, after the first bytes are already pipeable.

## Fix check
- Symlink: the target `tests/bin/fake-ssh` is never opened for write by any test (grep: no write to `bin.join("ssh")`; line 143 only passes the path; line 799 `"ssh"` is a PATH-lookup test, unrelated). Shebang exec keeps `$0` as the link path, so `dirname "$0"` is the per-test temp `bin/`; argv.log, mode, master, upload.pid all stay inside the temp dir. The link cannot make a test touch anything outside its temp dir: the only external thing reachable is the read-only repo script. `set_mode` on it was dropped, correctly (git mode 100755).
- Every test still proves what it did: the same script, same behaviour, same env.
- Cancel wait: deadline-bounded (10 s), no sleep, falls through to cancel on timeout so the later `expect("upload pid")` still reports clearly.

## Findings
[minor] crates/vr-remote/tests/install.rs:696-705 — pid wait checks `exists()`, not content
Scenario: `echo $$ > upload.pid` creates the file before writing; the callback can see it empty. The final read at 712 happens after the cancel round trip, so it is almost always full, but the window is not zero (parse failure of empty string -> "upload pid" parse expect).
Fix: wait for `fs::read_to_string(&pid_file).map(|s| !s.trim().is_empty()).unwrap_or(false)`. Also `yield_now` spins a core for up to 10 s on a loaded box; a 1 ms `park_timeout` would be gentler (the brief said no sleep, so optional).

[minor] crates/vr-remote/tests/install.rs:309-313 — residual ETXTBSY window (remote_path extras)
Scenario: `fs::write` + `set_mode` of the `mkdir` stub (used at 1064 and 1083, FULL_DISK_MKDIR) while sibling threads fork -> `mkdir: Text file busy` instead of the disk-full path; same mechanism, 2 tests, not seen in 70 loaded runs. Developer disclosed this.
Fix: make the stub a non-executed-on-write file: write the body once to a shared never-reopened file or generate it as a `#!/bin/sh` that `exec`s a symlinked/pre-existing helper, or keep the note and file a follow-up. Not blocking.

## Rule check FR-7
| Rule | Status | Note |
|---|---|---|
| BASE-1 | pass | one test file |
| BASE-2 | pass | no contract touched |
| BASE-3 | pass | loaded.sh repro 3/30 before, 0/40 after (evidence in qa-artifacts/FR-7) |
| BASE-4 | pass | notes carry whole-package, fmt, clippy output |
| BASE-5 | pass | heavy runs through run-heavy.sh per notes |
| BASE-6 | pass | English |
| BASE-7 | pass | commit is leader's |
| BASE-10 | pass | related set run |
| BASE-16 | pass | reuses `symlink` import and helpers |
| BASE-25 | pass | guard as written per notes |
| BASE-38 | pass | single file formatted |
| BASE-42 | pass | no parallelism setting changed |
| COST-3 | pass | no sleep; bounded wait |
| COST-13 | pass | scripts in qa-artifacts/FR-7 |
| other BASE/COST | n-o | per developer's n-a list; nothing in the diff contradicts it |

Two minors, no blocker or major.

APPROVED

## FR-7 quick-pass re-check
Files read: crates/vr-remote/tests/install.rs (HEAD 4ee5db7 diff), tests/bin/fake-mkdir-full, tests/bin/fake-uname-freebsd: read.

- Minor 1 fixed (install.rs ~697-705): the wait now needs a non-empty `upload.pid` and uses `park_timeout(1 ms)` under the same 10 s deadline. A timeout still falls through to cancel, so the later expect reports clearly.
- Minor 2 fixed (install.rs 309-313, 618, 1023): the extras are now committed scripts, symlinked into the remote PATH and never opened for write at test time. Script bodies are byte-equivalent to the removed strings (FreeBSD uname answers `-s` and `-m`; mkdir prints the ENOSPC message and exits 1). Git mode is 100755 for both. The remove_file-then-symlink order unlinks only the link or an earlier tool link, never the shared source. Both full-disk tests (1061, 1080) and the unsupported-system test still drive the same product paths. The symlink targets are read-only repo files, so nothing outside the temp dir is touched.
- No new findings.

## Rule check FR-7
| Rule | Status | Note |
|---|---|---|
| BASE-1 | pass | install.rs plus two stub scripts under tests/bin |
| BASE-2 | pass | no contract touched |
| BASE-3 | pass | loaded repro 0/40 in notes |
| BASE-4 | pass | whole-package, fmt, clippy output in notes |
| BASE-5 | pass | heavy runs via run-heavy.sh |
| BASE-6 | pass | English |
| BASE-7 | pass | commit is leader's |
| BASE-10 | pass | related set run |
| BASE-16 | pass | reuses symlink and Host helpers |
| BASE-25 | pass | guard as written |
| BASE-38 | pass | single Rust file formatted |
| BASE-42 | pass | no parallelism change |
| COST-3 | pass | bounded park_timeout wait, no sleep loop |
| COST-13 | pass | scripts in qa-artifacts/FR-7 |
| other BASE/COST | n-o | nothing in the diff contradicts the developer's n-a list |

APPROVED
