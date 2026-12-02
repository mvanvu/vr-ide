# Review R33 — Helper download (D34/D39)

Reviewer tools: Read, Bash (read-only git/grep/stat), Write (this report), Skill, SendMessage, SubagentHandback.
Scope: worktree `.claude/worktrees/agent-a6849dc3114282dc1`, commit 22aea52. No suites run (notes carry the output); no dependency manifest changed, so no audit.

## Files read
- `crates/vr-remote/src/fetch.rs` — read
- `crates/vr-remote/src/builds.rs` — read (the one-line downloader swap; `lookup`, `load` and `HelperFile::read_verified` followed as the callee/caller contract)
- `crates/vr-remote/tests/fetch.rs` — read
- `crates/vr-remote/tests/bin/fake-curl` — read

## Deviations judged
- `--disable` first: correct and needed (curl honours `-q/--disable` only as the first argument; otherwise `~/.curlrc` could add `--insecure`). Accepted.
- `--url <url>`: accepted; together with `check_url` no URL word can be read as an option.
- cwd = private triple folder: accepted; output path is absolute, folder is 0700 and ours.
- Oversize (poll sees more bytes, or curl exit 63) → `DownloadMismatch`: accepted; the user text ("does not match ... and was deleted") is true for this case.
- Hard kill at `max_time + max(1 s, max_time/10)` (330 s): accepted; `Running` kills and reaps on every early return, and drop order (child before temp) is right.
- TOCTOU at the final rename: `Temp::verify` reads the held O_EXCL fd and matches the name's (dev, ino), owner, nlink 1, size, sha256; then `check_private` + `same_dir` re-check the held folder and `renameat` is dirfd-relative, so the rename can only land in the folder that was checked. `lookup` re-hashes the cache path after the rename and R14 uploads `read_verified` bytes. The R4 review ask ("write downloads to the re-checked cache path") is met.

## Findings

[low] crates/vr-remote/src/fetch.rs:186 — CWE-367 curl resolves `--output` by path after the folder check
Data path: `dir_path.join(temp.name)` → curl `open(O_CREAT|O_TRUNC)` following symlinks.
Exploit: only when an ancestor of the cache base is writable by another user without the sticky bit (e.g. `XDG_CACHE_HOME` under a shared 0777 folder). Between `same_dir` and curl's open, that user renames the base away and puts a tree with a symlink named after the temp (readable from `/proc/<curl>/cmdline`) → curl truncates and writes a file of the user's choosing with the user's rights. The download itself is never kept (verify reads the held fd), but the overwrite already happened. Not reachable with a normal `~/.cache`.
Fix: open the temp `O_WRONLY` (or reopen it) and hand that fd to curl as stdout with `--output -`; curl then never resolves a path, and cwd/`--output` path checks become moot. Keep `--max-filesize`.

[minor] crates/vr-remote/src/fetch.rs:399 — base refused when group-writable gives no folder or fix
Scenario: Debian/Ubuntu with user private groups run umask 002 (this machine: `umask` = 0002, `USERGROUPS_ENAB yes`); a `~/.cache` first created by a tool using default modes is 0775 → every download fails with "the helper cache folder is not a private folder owned by you" inside "try again, or build it with ...". Refusing is right (the low finding above shows why), but "try again" will not help and the text does not name `~/.cache` or the fix.
Fix: give this case its own sentence naming the folder kind and the fix, e.g. "your cache folder ($XDG_CACHE_HOME or ~/.cache) is writable by others: run chmod go-w on it" (no path in logs, per SEC-R26; the notice may say `~/.cache`).

[minor] crates/vr-remote/tests/fetch.rs — no test for the inode / link checks in `Temp::verify`
Scenario: the `(dev, ino)` match, `st_nlink != 1` and the pre-rename `same_dir` could be deleted and every test still passes (fake-curl always writes the same inode).
Fix: add fake-curl modes `replace` (writes to a new file then `mv` over the temp name) and `hardlink` (`ln` the temp elsewhere) → expect `DownloadMismatch` and nothing kept.

## Rule check R33
| Rule | Result | Evidence |
|---|---|---|
| AC-R21 (download half) | pass | pinned `release_url` of `CARGO_PKG_VERSION` over HTTPS; size + sha256 from the held fd before `renameat`; mismatch → `DownloadMismatch`, temp unlinked (`fetch_bad_bytes_are_never_kept`); kept 0500; wired via `&crate::fetch::fetch_helper` in `helper_for`; off → `DownloadOff` in `lookup` |
| SEC-R2 (download) | pass | `fetch_helper` refuses non-Release manifests and builds not in `compiled_builds()`; verify before keep; folder re-check before rename; `lookup` + `read_verified` re-hash before use/upload |
| SEC-R25 (argv discipline) | pass | `Command::new(abs curl).args(argv)`, no shell; curl only from absolute PATH entries; `--disable` first, `--proto/--proto-redir =https`, `--url`; golden argv test plus received-argv assertion |
| SEC-R26 | pass | one `tracing` event with triple, size, fixed `error_kind`; curl stdout/stderr null; `DownloadFailed.why` only fixed sentences (`curl_reason`, `unsafe_cache`, `bad_dest`) |
| BASE-1 | pass | diff = the 4 files; builds.rs line authorised by D49 |
| BASE-2 | pass | R4 `Downloader` signature unchanged; only existing `ConnectError` variants |
| BASE-3 | pass | red.log and sha256 mutation cited in notes; tests assert behaviour (leftovers, modes, pid gone) |
| BASE-4 / BASE-25 | pass | guard run as written (fmt=0, workspace clippy=0) in notes |
| BASE-9 | pass | URL and dest validated; O_NOFOLLOW walk, owner/mode checks, O_EXCL temp |
| BASE-16 | pass | reuses `cache_path`, `version_id`, `compiled_builds`, `manifest_kind`; own verify justified (fd-based) |

No blocker, major, high or critical findings; the three above are optional follow-ups for the leader to schedule.

APPROVED

---

# Re-check R33 — quick pass 1 (uncommitted diff on top of 22aea52)

## Files read
- `crates/vr-remote/src/fetch.rs` — read (diff)
- `crates/vr-remote/tests/fetch.rs` — read (diff)
- `crates/vr-remote/tests/bin/fake-curl` — read (diff)
`git status`: only these three files changed; nothing else changed.

## Earlier findings
- [low] CWE-367 `--output` path: fixed. curl gets `--output -`, and its stdout is a `try_clone` of the held O_EXCL temp fd, so curl never resolves a path.
- [minor] group-writable base: fixed. Its own message names the folder and gives `chmod go-w <dir>`. A base that is not ours still gets `unsafe_cache()`. Test: `fetch_group_writable_cache_base_names_the_folder_and_the_fix`.
- [minor] missing tests for the inode, link and folder checks: fixed. New fake-curl modes are `replace` (→ `DownloadMismatch`), `hardlink` (→ `DownloadMismatch`) and `swapdir` (→ refused, nothing kept). The red proof is in the notes.

## fd hand-off checks
- Who gets the fd: `try_clone` uses F_DUPFD_CLOEXEC, and std dup2s it onto fd 1 only in the curl child. Other children that vr-ide threads start do not inherit it. The parent's copy closes when the temporary `Command` drops at the end of the statement. curl has exited, and been reaped, before verify runs.
- Shared offset: the file is new and vr-ide does nothing but `fstat` it while curl runs. curl writes in order from offset 0, and `verify` seeks to 0 before it hashes. The size check uses `fstat`, so the offset does not affect it.
- Writing past the cap: the 50 ms `fstat` poll on the same inode still kills curl and returns `DownloadMismatch` above `size`, and `--max-filesize` is unchanged. curl can no longer write to any other file.
- O_RDWR temp: the writable fd is closed when `keep_as` consumes `Temp`. `fchmod 0500` still runs before the rename, and `lookup`/`read_verified` hash the file again before it is used.

## New findings
None blocking.

Note for the leader (R28): `DownloadFailed.why` can now contain the local cache path (from `XDG_CACHE_HOME`). Showing it in the notice is fine. `fetch_with` logs only `error_kind`, and nothing else in vr-remote logs the error. R28 must still not copy the `ConnectError` text into logs (SEC-R26 bans env values in logs).

## Rule check R33 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| AC-R21 (download half) | pass | unchanged flow; verify now seeks to 0 and reads the held fd |
| SEC-R2 (download) | pass | inode, nlink and same_dir checks now tested (`replace`, `hardlink`, `swapdir`) |
| SEC-R25 (argv discipline) | pass | argv golden updated to `--output -`; still no shell, absolute curl |
| SEC-R26 | pass | log event unchanged (kind only); the path appears only in the notice text, see note |

APPROVED
