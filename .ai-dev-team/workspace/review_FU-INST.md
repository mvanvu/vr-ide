# Review FU-INST — commit f912340 (team/ws2-fu-inst on master 6995be0)

Tools available: Read, Bash (read-only: git show, grep, stat, bash -n), Write (this file only), Skill.
Skills: ai-dev-team:code-review-checklist, ai-dev-team:security-review-checklist.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/newest.rs | read |
| crates/vr-ide/src/newest_tests.rs | read |
| crates/vr-ide/src/main.rs | read (diff + lines 1-110 for the helper-form order) |
| crates/vr-ide/src/reload.rs | read (diff + request_with, command, Launcher, restart) |
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/i18n/en.toml, vi.toml | read |
| crates/vr-config/src/settings.rs, defaults/settings.toml, tests/config.rs | read |
| crates/vr-remote/src/builds.rs | read (FakeRepo changes + 5 new tests) |
| scripts/install.sh | read; `bash -n` ok |
| README.md | read |

## Findings

[blocker] crates/vr-ide/src/newest.rs:105 (`safe_owner`) — the source install is never trusted with the default Ubuntu umask
Scenario: Ubuntu gives users umask 0002 (user-private groups). On this machine, verified with `stat`: `~/.cargo` 775, `~/.cargo/bin` 775, `~/.cargo/bin/vr-ide` 775, all `vu-dev:vu-dev`, and the group `vu-dev` has no other members. `mode & 0o022 != 0`, so `trusted()` drops `~/.cargo/bin/vr-ide`. Result: a newer source install never takes over at start, the "newer vr-ide was installed" notice never shows for it, and the reload bug in the next finding happens. D-WS2-25 does not work on the user's own machine, the case it was written for. `newest_tests.rs:199` asserts that 0775 is rejected, so the tests lock in the bug.
Fix: treat group write as safe when the group is the user's private group: the file's or folder's gid equals `getgid()`, the group's name equals the user's name, and the group has no listed members (`getgrgid`). Otherwise keep rejecting it. Always reject other-write (0o002). Change test 199 to cover both cases: a private group (accepted) and a shared group (rejected).

[major] crates/vr-ide/src/newest.rs:226 (`reload_choice`) — Reload can switch to an older binary whenever the running path is not a trusted candidate
Scenario: vr-ide runs from `~/.cargo/bin/vr-ide`, and that file is filtered out of the candidates (the umask case above, or the file is missing for a moment during cargo's rename). `cands` is then `[/usr/bin/vr-ide]`, and `pick` returns it whatever its ctime. IDE: Reload then starts the older package (0.1.0 here), which loses the new build. If that package does not answer the probe, Reload fails every time with "cannot start /usr/bin/vr-ide". The start path is safe because it uses `newer_than(running)`. The reload path has no such age check.
Fix: compare against the installed file. Switch only when a trusted candidate's ctime is strictly greater than the stamp of `installed` (the file at the running path, or the running stamp when that file is gone): `newer_than(&stamp_of_installed, &cands).unwrap_or(installed)`. Add a test where the installed path is missing from `cands` and the other candidate is older, expecting the result `installed`.

[minor] scripts/install.sh:574 — "(IDE: Reload there restarts $exe)" is wrong for a vr-ide that has this feature
Scenario: the user later runs a package built with D-WS2-25 (`/usr/bin/vr-ide`) and does a source install. install.sh says that Reload restarts `/usr/bin/vr-ide`, but `reload_target` starts the newer `~/.cargo/bin/vr-ide`. The message is true only for builds that predate the feature, such as 0.1.0.
Fix: word it as "an older vr-ide's Reload restarts $exe", or only state that it must be started again.

[low] crates/vr-ide/src/newest.rs:107-119, 199-206 — CWE-367: the check and the exec are separate path lookups, and only the immediate parent folder is checked
Data path: `canonicalize` → `metadata` → `Command::new(real).exec()` re-resolves the path.
Exploit: requires a folder above `bin` (for example under a custom `CARGO_HOME`) that another user can write and that has no sticky bit. That user can then swap `bin` between the check and the exec. A second route, on systems with `fs.protected_hardlinks=0` (it is 1 here): another user hard-links `/usr/bin/vr-ide` and so bumps its ctime, which makes an older trusted binary look newest (a forced downgrade, not code execution).
Impact: a binary chosen by another user is run as the current user, only in unusual setups. Status: uncertain, because it depends on configuration not seen here.
Fix: open the candidate with `O_PATH`, check it with `fstat` (owner, mode, ctime) on that fd, and `execveat(fd, "", AT_EMPTY_PATH)` it (rustix), or check every folder up to `/`.

Not findings:
- argv and env: only `VR_IDE_NEWEST_EXEC` is added. It reaches the integrated terminals, which is harmless.
- Loop guard: correct for an exec in the same pid, for a TUI reload exec (already newest), for a window reload spawn (new pid, nothing newer), and for the detach child.
- Helper forms (probe, hooks, shim, MCP bridge, desktop flags) run before the exec. Remote windows use vr-server, not vr-ide.
- Dev builds and tests are never at an install location. `Watch` is on only in `load_workspace`.
- install.sh `.desktop` parsing: no eval, and a crafted `XDG_DATA_DIRS` entry can only cause `$new --install-desktop` to run. /proc reads only the user's own processes and is read-only.
- The ctime-over-mtime choice is sound. Leader: decisions.md D-WS2-25 still says "mtime".

## Rule check FU-INST
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the brief and D-WS2-25 |
| BASE-3 | fail | tests were written but not run (USER-20 batch); test 199 asserts the defect behind the blocker |
| BASE-9 | pass | owner, mode and symlink checks before exec; the TOCTOU is low/uncertain, filed above |
| BASE-16 | pass | reuses `reload::installed_exe`, `request_with`, `desktop::run_install` |
| BASE-22 | pass | setting documented in defaults and README; env vars documented in code |
| BASE-23 | fail | the reload entry path from an untrusted running path is not covered (major finding) |
| BASE-32 | pass | the reload probe still runs on the chosen target |
| BASE-52 | pass | ctime vs mtime recorded for the leader |
| USER-4 | pass | install.sh writes only the user entry, through vr-ide's own flag |
| USER-20 | pass | 2 queued cargo checks, no tests |

CHANGES_REQUESTED
FINDINGS 4

## Re-check fix round 1 (commit c7d2767)
Files read: newest.rs, newest_tests.rs, main.rs, install.sh (`bash -n` ok), builds.rs, README.md (all from the round's diff).

| Finding | Result | Evidence |
|---|---|---|
| 1 blocker: private-group trust | fixed | `Trust::allows`: the owner must be root or the user, and other-write is refused except on a sticky folder. Group write is accepted only when the gid is `private_gid`. `private_group` returns true only when the group is named like the user, has no listed members, its gid appears once, and no other passwd user has it as primary group. A user or group missing from the files (LDAP) is treated as not private. Parsing reads text only (`split(':')`, with a field-count guard) and nothing can panic. On this machine `vu-dev:x:1000:` with mode 775 is accepted. The tests cover the private, shared, other, 0777 and LDAP cases. |
| 2 major: reload strictly newer | fixed | `reload_choice` now returns `newer_than(base, cands).unwrap_or(installed)`. `base` is the file at the installed path, or the running file when that path is gone. The tests cover an absent installed path with an older package, a tie, and no base. |
| 3 minor: install.sh wording | fixed | The message now reads "(in an older vr-ide, IDE: Reload restarts $exe itself)", and the builds.rs assertion was updated to match. |
| 4 low: TOCTOU | fixed | Every folder from the file's folder up to `/` passes `allows` (checked with symlink_metadata). The file is opened `O_PATH\|O_CLOEXEC\|O_NOFOLLOW` (the canonical path has no final symlink) and checked with `fstat` on that descriptor. `execveat(fd, "", argv, envp, AT_EMPTY_PATH)` goes through `libc::syscall` and has a correct SAFETY comment: the CStrings outlive the call and both lists end in a null pointer. The environment keeps every variable except an old guard and adds `VR_IDE_NEWEST_EXEC=<pid>`. A NUL byte in an argument becomes an error. On failure, main prints the error and runs itself, and the descriptor is dropped. Reload still passes a path to `request_with`, which is acceptable because the whole folder chain is checked. The hard-link route depends on `protected_hardlinks` (1 here), is recorded, and is acceptable. |

No regressions found:
- The loop guard is unchanged (an old guard is filtered out and set again to this pid).
- `is_install_location` is unchanged, so dev builds and tests are still never redirected.
- `Watch` and the notice use the same candidates.

Things to know, not filed:
- `execveat` on a `CLOEXEC` descriptor works for an ELF binary. A `#!` script at an install location would fail with ENOENT, and that start would then run on as itself, with the error on stderr.
- The trust test assumes the folders above the temp folder (TMPDIR) are trusted. That holds for the default `/tmp`.

APPROVED
FINDINGS 0
