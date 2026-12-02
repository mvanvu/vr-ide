# Review R13 — Server git (code + security)

Scope: commit 28c74b7 in .claude/worktrees/r13 (parent 19839ab = master tip at start, D60 ok). Tools used: Read, Bash (read-only git/grep/sed), Skill, Write (this file only). No suites run.

## Files read
- crates/vr-server/src/git.rs — read (whole file)
- crates/vr-server/tests/git.rs — read (test list and assertions; hostile-repo, cwd, probe, forced-config tests line by line)
- Followed contracts: crates/vr-git/src/read_commands.rs (check_args, path_ok, ALWAYS_REFUSED), crates/vr-git/src/cmd.rs (FIXED_CONFIG, env_clear, GIT_ALLOW_PROTOCOL), crates/vr-git/src/exec.rs (probe_local), crates/vr-server/src/dispatch.rs (rpc_io, Stream::data)

## Findings

[low] crates/vr-server/src/git.rs:208-210 — CWE-23-adjacent: the "ancestor" half of the cwd rule accepts any ancestor, not just the parent repository
Data path: client `GitRun.cwd` -> `check_cwd` -> `root.starts_with(&real)` -> git chdir.
Exploit: root `/home/u/proj` is its own repository; `/home/u` is a different repository (dotfiles). cwd `/home/u` passes (ancestor), so `ls-files -z --stage` then `cat-file blob <oid>` read every tracked blob of the outer repository, and `path_ok` checks paths only lexically against that cwd. cwd `/` always passes too.
Impact: limited. In this threat model the client runs with the user's own server account (it can open a terminal), so this crosses no privilege line; RA1-owned ancestor repos are still refused by git's ownership check (no `safe.directory` override in FIXED_CONFIG), and drivers are blanked in every repo. It is still wider than the plan's wording ("the parent-repository ancestor", singular). Also note that the cwd rule is not a hard repository fence anyway, because git discovery climbs upward from any root.
Fix (R10b, when the real root table lands): accept an ancestor only when it is the nearest ancestor of an open root that holds a `.git` entry (walk up from the root with `symlink_metadata`, stop at the first `.git`). The root and paths beneath it stay as they are. Add a test case: a nested repository inside an outer one, cwd = the outer one -> `OutsideRoot`.

[low, out of scope: vr-git R9 code, uncertain] crates/vr-git/src/exec.rs:59-63 — CWE-367 FIFO swap between `metadata` and `File::open` in `probe_local`
Exploit: someone with write access to a probed directory (RA1 on a group/world-writable tree, RA4) swaps `HEAD` to a FIFO after the `is_file` check. `open` then blocks with no timeout and the server's probe handler hangs.
Fix: open with `O_NONBLOCK` (custom_flags), then `fstat` the fd and read only when it is a regular file. Leader can route this to a vr-git rider.

[minor] process — BASE-51: a hand revert of stacked mutations (disclosed in the notes). Checked: the commit touches only the two task files; the notes record a `cmp` against a from-scratch rewrite. The code shows no residue (no mutation markers, all M1–M6 sites read as intended). Process only, no code action.

Checked with no finding: check_args runs first (line 115, before cwd/runner; probe needs no args); absolute + NUL + prefix + canonicalize + is_dir; outer GIT_DIR / GIT_CONFIG_PARAMETERS dropped, GIT_ALLOW_PROTOCOL=none, forced list taken from vr-git rather than copied (test 325-357); hostile fsmonitor/filter/textconv/hooks with a positive control (361-427); timeout/output clamps; TooLarge -> `truncated: true`, no partial stdout, `code -1` (R19 maps it); stderr cut to GIT_STDERR_MAX; non-path `Io` msg words; logs carry only event name, stream id, size and kind (SEC-R26); HEAD text ≤ 256 bytes on the server side (D57); probe order stays aligned when some paths are invalid (142-154).

Stand-in root list: acceptable. It is private, nothing over the wire fills it (so every wire `GitRun` is `OutsideRoot`, which fails closed), and R10b is on the board to replace it with R10's table and to add the OpenRoot -> GitRun end-to-end test. R10b must pass canonical server paths (after the prefix).

## Rule check R13
| Rule | Result | Evidence |
|---|---|---|
| AC-R12 | pass (server part) | `git_answers_the_servers_repository_state` (toplevel, symbolic-ref, ls-files, cat-file, blame stdin, non-zero exit); `git_missing_on_the_server_answers_no_git`. Wire success path deferred to R10b (fails closed until then) |
| SEC-R22 | pass | allow-list = `vr_git::check_args` (no copy), first at git.rs:115 and again in LocalRunner; forced env/config asserted against `vr_git::FIXED_CONFIG`; hostile repo with control; cwd rule tested. Ancestor width filed low above |
| BASE-1 | pass | worktree clean after commit; commit has 2 files |
| BASE-2 | pass | GitDone/Probes/error variants as plan l.140,174,251-258 |
| BASE-3 | pass | M1–M6 table; M1 shows the in-runner check is defence in depth |
| BASE-4 | pass | test/clippy/guard output in notes |
| BASE-9 | pass | boundary checks; no argv/path in logs or Io msg |
| BASE-16 | pass | reuses LocalRunner, check_args, rpc_io, Stream; wire test client copy justified |
| BASE-23 | pass | module and wire paths tested |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-32 | pass | D57 both halves; D60 parent 19839ab |
| BASE-38 | pass | only the 2 files formatted |
| BASE-51 | fail (minor, disclosed) | hand revert; no residue in the code |

APPROVED
