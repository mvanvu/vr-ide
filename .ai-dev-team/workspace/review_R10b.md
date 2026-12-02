# Review R10b: server root-table consolidation + review riders (code + security)

Tools available to me: Read, Bash (read-only use), Write (this report only), Skill, SendMessage, SubagentHandback.
Scope: worktree `.claude/worktrees/r10b`, commit acf5a8c (`git show acf5a8c`). No suites run (brief item 8); I ran one harmless check of how git behaves, in a scratch repo (below).

## Findings

[low] crates/vr-server/src/git.rs:275-283 (`root_paths`): CWE-367 / SEC-R16. GitRun does not check that the root folder is still the one that was opened. Search, FileList and WatchSet do (`search::root_dir`).
Data path: `OpenRoot /p/proj` → the folder is renamed and a new folder is created at `/p/proj` → `GitRun{cwd:/p/proj}` → `check_cwd` compares only path strings → git runs in the new folder. `parent_repo` is also computed from the new folder's ancestors.
Exploit: this needs a local process that can rename the user's folder. The new folder sits at the same path, so no host location outside the open root's path is reached. The only problem is that it breaks the "replaced folder → NotFound" contract that R10b added for search and watch. This was not a regression: the R13 stand-in had the same gap.
Fix: build the list in `root_paths` from roots whose `fs::metadata(server_path)` dev/ino still equals `r.dev_ino()`, using the same check as `search::root_dir`; if possible, factor that check into one helper on `Root`. Then extend `roots_a_root_folder_replaced_by_another_is_not_searched` with a GitRun on the replaced path → `OutsideRoot`.

[minor] crates/vr-git/src/cmd.rs:144-150, 327-330, and the comment at tests/security.rs:853. The stated mechanism is wrong: `--no-ignore-revs-file` goes on every blame, not "only when the key is set".
Scenario: `driver_config` runs `git config --get-regexp` with `GIT_CONFIG_COUNT` holding FIXED_CONFIG. That forced config includes `blame.ignoreRevsFile=""`. Checked with git 2.43 in a scratch repo: the command-scope empty entry is listed (`blame.ignorerevsfile\n\0`, exit 0). So `no_ignore_revs` is always true on any git that reads `GIT_CONFIG_COUNT` (2.31 and later). The flag exists since 2.23, so behaviour is correct and the security fix works on those versions. On git 2.23–2.30, `GIT_CONFIG_COUNT` is ignored, so the flag appears only when the repo sets the key. That also works. On git older than 2.23, blame fails closed only when the repo sets the key. So the developer's version conclusion holds, but for a different reason than the notes give. The test half "A repo without the key still blames (no extra option needed there)" does not prove that no flag was added.
Fix: either add the flag to `blame` unconditionally and drop the detection, or skip empty values when setting `no_ignore_revs`. Then correct the doc comment and the test comment. No user-visible change.

Riders verified as closed:
- **CWE-367 read fd**: `reopen` opens `/proc/self/fd/<probe>` with `RDONLY|NONBLOCK|NOCTTY|CLOEXEC`, so the name is not looked up again. The fallback (re-resolve) is kept. Both paths keep the dev/ino check. `probe.outside` is reported. The unit test swaps the entry through the `after_probe` seam (M3 red). Closed as the reviewer asked.
- **OutsideRoot.target**: each `Step` carries the text of the link it came from (`Rc`), and `up(from)` reports it. Nested-link case: `a -> b/../..` reports `b/../..` under both methods and on the wire. Closed.
- **allow_outside under fs_prefix**: `Policy::AllowOutside.top` = the prefix fd. `leave` re-anchors there, `/..` stays at the top, and `base_abs` = `client_path` (below the top). Release builds keep `top: None` (`/`), so client_path == server_path and behaviour is unchanged. The openat2 path only ever returns BENEATH results. Closed (testkit only).
- **git cwd**: `parent_repo` is the nearest strict ancestor holding `.git`. It returns None when the root is its own repository and never looks above the canonical prefix. The outer repo is refused (unit and wire tests). Closed.
- **read_head**: opens with `O_NONBLOCK|O_NOCTTY` and reads only when the fd's fstat says `is_file()`. FIFO test included. Closed as asked.
- **blame.ignoreRevsFile**: the developer's claim holds. git's blame keeps the list as a sorted `string_list`, so the empty reset entry sorts first and is applied before the repo's path. Blanking therefore cannot work. `--no-ignore-revs-file` is parsed after the config is read, so it clears the list. The test proves it, with a control. See the minor finding for the description.
- **driver-list timeout and cancel**: the read uses `min(runner timeout, call timeout)` and the call's cancel flag. One deadline is shared with the main spawn, and a Timeout is renamed to the caller's command. Test covers both.
- **Core**: search, watch, pty and git all read `ctx.fs_read`. PTY opens `.` from the held O_PATH fd. An unknown id now answers `BadRequest("unknown root")`. I accept this contract change: fs_read already answered that way (accepted in R10), the client maps both errors to text only (vr-remote error.rs:278/298), and `NotFound` now has one meaning (replaced folder).
- **New paths outside open roots**: none found. Every new lookup starts from the root table, and the git cwd rule is stricter than before.

Merge note: the branch base is f2e48da and master is now at 068be7a (R15). R15's fs_write uses only `Policy::Beneath`, `resolve::walk` and `root.fd()`. It does not construct `Root`, compare `Policy` values (`PartialEq` is gone) or use `AllowOutside`, so I expect no semantic clash. The merge check must still run the vr-server, vr-git and vr-remote packages in full.

## Files read
| File | Status |
|---|---|
| crates/vr-git/src/cmd.rs | read |
| crates/vr-git/src/exec.rs | read |
| crates/vr-git/tests/exec.rs | read |
| crates/vr-git/tests/security.rs | read |
| crates/vr-remote/tests/git.rs | read (un-ignore only) |
| crates/vr-remote/tests/search.rs | read (un-ignore only) |
| crates/vr-server/src/fs_read.rs | read |
| crates/vr-server/src/git.rs | read |
| crates/vr-server/src/pty.rs | read |
| crates/vr-server/src/resolve.rs | read (diff + walker/leave/rewalk) |
| crates/vr-server/src/search.rs | read |
| crates/vr-server/tests/fs_read.rs | read |
| crates/vr-server/tests/git.rs | read |
| crates/vr-server/tests/pty.rs | read |
| crates/vr-server/tests/roots_e2e.rs | read (tests in full; client harness skimmed) |
| crates/vr-server/tests/search.rs | read |
| crates/vr-server/tests/watch.rs | read |

## Rule check R10b
| Rule | Result | Evidence |
|---|---|---|
| AC-R6 | pass | watch.rs:112 → `search::root_dir` (root table); roots_e2e `roots_watch_set_on_an_open_root_streams_its_changes`; final2.summary roots_e2e 4/5 ok |
| AC-R11 | pass | search.rs:133-141; roots_e2e search/file-list test + testkit test; vr-remote `search::testkit_search_and_file_list_run_on_the_server` un-ignored, vr-remote search 18 ok |
| AC-R12 | pass | git.rs:183-186, 196-210, 275-283; roots_e2e `roots_git_runs_in_an_open_root_and_its_parent_repository_only` (root, parent repo, outer refused, after close refused); vr-remote git 17 ok |
| SEC-R12 | pass | resolve.rs `Step`/`up(from)` + `leave` at `top`; fs_read tests `resolve_outside_target_names_the_link_whose_dotdot_left_the_root`, `fs_read_fs_prefix_keeps_consented_outside_reads_beneath_the_prefix`; PTY `out` link refused |
| SEC-R13 | pass | fs_read.rs `reopen` via /proc/self/fd + dev/ino; vr-git exec.rs `read_head` NONBLOCK + fstat is_file; unit tests with swap/FIFO, mutation_M3.log |
| SEC-R22 | pass | cwd rule narrowed (nearest `.git` ancestor, not above prefix); `--no-ignore-revs-file` neutralises the repo's file (security.rs test with control); driver read bounded by the call's timeout/cancel. Description inaccuracy filed as minor |
| BASE-1 | pass | diff = the 17 files in the notes; brief's file list plus tests (pty.rs/roots_e2e within the area) |
| BASE-2 | pass | no vr-proto change; unknown-root error = existing fs_read answer, client handles both only as text |
| BASE-3 | pass | red logs present in qa-artifacts/R10b (red_vrgit, red_resolve, red_gitcwd, mutation_M1-M3) |
| BASE-4 | pass | final2.summary: guard exit 0, all four packages green |
| BASE-9 | pass | root ids checked per request; cwd on canonical paths; reads re-checked on the fd |
| BASE-16 | pass | reuses fs_read root table; dev/ino check now in two places (search, and missing in git; see low finding) |

APPROVED

---

# Re-review R10b quick pass 1 (worktree r10bq, uncommitted `git diff` on 4608386)

Scope: this round's diff only (6 files: vr-git cmd.rs, tests/security.rs; vr-server fs_read.rs, git.rs, search.rs, tests/roots_e2e.rs; all read). No suites run. In the scratch repo I checked with git 2.43 what `git config --null --get-regexp` prints: forced empty entry → `key\n\0`; valueless key → `key\0`; a key from `include.path = ../inc.cfg` (a work-tree file) → `key\n/x\0`.

## Earlier findings
- **[low] GitRun on a replaced root: fixed.** `Root::server_path_if_unchanged` (fs_read.rs:81-90) does the dev/ino check once, with the same error mapping as before (`dispatch::rpc_io`, `NotFound`). `search::root_dir` uses it, so its behaviour is unchanged. `git::root_paths` leaves such roots out, so a cwd in the new folder fails `check_cwd` → `OutsideRoot`, and that root's `parent_repo` is no longer offered. The other roots are unaffected. New wire test: `roots_a_root_folder_replaced_by_another_is_not_a_git_cwd`. Security re-check: no new path outside the open roots. The filter only ever drops roots.
- **[minor] blame flag description: fixed as written.** The parser now skips the forced empty entry and treats a non-empty or valueless key as set. My scratch-repo check confirms the byte layout the code relies on. A valueless key makes git fail with a config error and read nothing, so flagging it is harmless. The comments now match the code.

## New finding (introduced by this fix)
[low] crates/vr-git/src/cmd.rs:298-303, 330-336 — CWE-367 / SEC-R22. The blame protection now depends on the cached driver-list result, which can be stale. Before this round the flag was effectively unconditional on git ≥ 2.31.
Data path: the repo config has `include.path = ../inc.cfg` (a tracked work-tree file, harmless at first) → `watch_config` stamps only `config`, `config.worktree` and the global/XDG files → the first probe caches `no_ignore_revs = false` → a checkout or pull changes `inc.cfg` to `[blame] ignoreRevsFile = ~/.ssh/id_ed25519`. The stamp does not change, so the cache is reused and `blame` runs without `--no-ignore-revs-file`. git then reads the file and echoes one line of it in its error.
Answer to the coordinator's question: with a fresh probe, no repo file is read on any git version I considered (≥ 2.31: probe sees the key → flag; 2.23–2.30: same; < 2.23: git never reads the key). With a stale cache (only where `watch_config` is used, i.e. the local window; the helper re-probes on every GitRun), git ≥ 2.23 can read it. The same staleness already affects filter/diff driver blanking, where the impact is worse (program execution). That is pre-existing and out of this task. The blame part is a regression from the round-1 state. It needs a hostile repo config with an include of a file that later changes, hence low.
Fix (cheapest robust option): do not use the probe for blame. Add `--no-ignore-revs-file` to every `blame` when git ≥ 2.23 (read the version once in `LocalRunner::new` or lazily, e.g. `git version`), and never on older git, which does not read the key. Alternatively, run blame with the flag and, only on exit 129 "unknown option", run it again without the flag. Add one test: cache primed without the key, then the key added through an include, then blame → no secret in stderr.

Nothing else changed in this round.

## Rule check R10b (re-review)
| Rule | Result | Evidence |
|---|---|---|
| SEC-R22 | pass (low residue) | flag logic per the scratch-repo byte check; residual stale-cache path filed as low above |
| SEC-R12 / SEC-R16 (roots) | pass | fs_read.rs:81-90 shared check; git.rs:276-283 filter; roots_e2e new test |
| AC-R11 / AC-R12 | pass | search.rs:133-136 unchanged behaviour; GitRun on an unchanged root unaffected (filter keeps it) |
| BASE-16 | pass | the dev/ino check now lives in one place (`Root::server_path_if_unchanged`) |

The new low finding does not block (no blocker/major). The leader decides whether it is fixed now or tracked.

APPROVED

---

# Re-review R10b quick pass 2 (worktree r10bq, uncommitted, on top of pass 1)

Scope: this round's change, `git diff -- crates/vr-git` (cmd.rs and tests/security.rs, both read). The vr-server part is the same as pass 1 (same diffstat). No suites run.

## Earlier finding
- **[low] blame protection depended on the stale driver cache: fixed.**
  - `Forced.no_ignore_revs` is gone. Every `blame` now gets `--no-ignore-revs-file` when `supports_no_ignore_revs` says the git is 2.23 or newer.
  - The version is read once (`OnceLock`) from `git --version`. If the spawn fails, the function returns `true` without caching it. If the version cannot be parsed, `true` is cached. Both fail closed: blame may fail, but it never reads the file.
  - The version parse handles `2.39.3 (Apple Git-145)` and `2.43.0.windows.1`.
  - Git older than 2.23 does not read the key, so no file is read on any version.
  - New test `blame_ignore_revs_file_added_through_an_include_after_the_cache_loaded_is_never_read`: `watch_config`, a first blame loads the cache, the key is then added through an included file that the stamp does not track, and stderr has no secret. This is exactly the scenario I filed. The coordinator reports it red on pass 1.

## New findings (minor)
[minor] crates/vr-git/src/cmd.rs:34. A bulk edit leaked a code comment into the public doc of `Options::env`: "`None`                 // Cleared on every blame by [`NO_IGNORE_REVS`], not by the probe." The intended text ("`None` = this process's.") is lost, and rustdoc shows the leaked line.
Fix: restore `/// Environment git starts from (filtered, see [`child_env`]); `None` = this process's.` (BASE-51: check the remaining edits of this file against the copy).

[minor] crates/vr-git/tests/security.rs:828-829. The first blame test's comment still says the flag is added "when the probe finds a non-empty value". That is no longer true.
Fix: say "on every blame (git ≥ 2.23)".

Note, not a finding: the version probe runs once per runner, and its time is not taken out of the blame's remaining timeout. The first blame can therefore overrun the caller's timeout by one `git --version`, bounded by the same limit. `blame\.ignorerevsfile` in `DRIVER_KEYS` and its skip in the parser are now dead weight but harmless.

## Rule check R10b (re-review 2)
| Rule | Result | Evidence |
|---|---|---|
| SEC-R22 | pass | cmd.rs `supports_no_ignore_revs` + `run` (flag on every blame, git ≥ 2.23, fail closed); include-after-cache test |
| BASE-6 | fail (minor) | cmd.rs:34 garbled doc comment; security.rs:828 stale comment |

The two minors are one-line comment fixes; the leader can take them before commit without another review round.

APPROVED
