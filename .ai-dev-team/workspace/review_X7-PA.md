# Review X7-PA (security) — worktree .worktrees/x7pa, HEAD 0fd1a5a8 on base aef70637

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[blocker] crates/vr-ide/src/changes.rs:358 (marker) / :433-443 (cause) — CWE-706: the `own-place` marker on `root.on(place)` is false. `read_list` hands one place's folder to another place's git.
Data path: `folders()` pairs the SSH place's root path with that place's own repo (`git_of(app, place).repo_of_root(path)`, :363). `read_list` then groups roots by `r.workdir() == repo.workdir()` only (:434), with no place check, and runs `repo.status_in(&folders)` (:443) with the first repo of the group.
Scenario: a window has LOCAL with `/home/u/proj` open and an SSH place with `/home/u/proj` open on the server. That is common: same user name and same clone path, a container `/workspace`, `/srv/app`. A server can also report any `--show-toplevel`. `git_places` puts `app.git.place` (LOCAL) first, so both roots end up in LOCAL's group. Then:
- LOCAL's `git status` runs on this machine with the SSH place's root path. An SSH path reaches a local process, which is exactly the class the audit exists to stop (SEC-R8).
- The server's section is filled with this machine's changes (`RootState::Ready` with LOCAL's entries). The server's own changes are never listed.
- If the SSH root is a folder that is not inside the local repo, `status_in` returns OutsideRepo. That error marks the whole group `Failed`, LOCAL's own section included.
A revert of such a row is refused, because `steps()` rereads the status through the place's own repo (:1062) and returns ListChanged. So no server file is written. But the list is wrong without saying so, and the marker's claim "goes to this place's own git" does not hold.
Fix: key the grouping on the place as well as the work tree. For example: `by_repo: Vec<(PlaceId, Repo, Vec<usize>)>`, matched with `.find(|(p, r, _)| *p == found[i].0.place && r.workdir() == repo.workdir())`. Add a changes_tests case: LOCAL and an SSH place whose repos have the same workdir path. Each section must be listed from its own place's git, and the local exec must never be given the SSH root. The same fix makes the `own-place` comment true. Keep the marker as written after the fix.

[minor] crates/vr-ide/src/changes.rs:1419 — `use rustix::fs::{.., mkdirat, openat, statat}` hides three disk calls from the scanner (`openat(CWD, c.workdir..)` :1436, `mkdirat` :1447, `statat` :1471). Only the `use` line is marked. Today these calls are safe: `Held::open` has one caller (:1206), and that call is inside `if at.local().is_some()`. But a later local call written through these short names would never be flagged. The audit's `hiding_import` covers `std::fs` / `unix::fs` only.
Fix (choose one): call them as `rustix::fs::openat(..)` etc., so each call is an audited line with its own marker. Or add `rustix::fs::` function imports to the hiding-import check.

## Per-marker verification (independent trace)
| Line | Marker | Verdict | Evidence |
|---|---|---|---|
| 358 `root.on(place)` | own-place | **false** | as reported above: the path reaches another place's git through `read_list` :434/:443 |
| 697 `symlink_metadata(p)` | local | true | `p` comes from `at.local()` (:695). `At::local` returns `Some` only when `place.is_local()` (vr-core place.rs:110), and `LocalPath`'s constructor is private to that module. Callers: read_now :679 and read_diff :647, both through `At::new(c.place, ..)` |
| 702 `meta.is_file()` | local | true | metadata already read from that `LocalPath` |
| 709 `std::fs::read(p)` | local | true | same `p` |
| 1356 `symlink_metadata(l)` | local | true | `l` comes from `at.local()`. A server place goes to `fs.children` |
| 1359 `m.is_dir()` | local | true | metadata already read |
| 1410 `Held.dir: File` | guarded | true | built only in `Held::open` (:1434) |
| 1419 `use rustix::fs` | guarded | true (see minor) | single caller :1206, inside `if at.local().is_some()`, with `at = At::new(c.place, abs)` |
| 1443 closure `openat(.. NOFOLLOW)` | guarded | true | runs on fds held by `Held::open` only |
| 1494 `unlinkat` in `remove_made` | guarded | true | fds from `Held::open`'s `mkdirat`. Called at :1214 and inside `open` |
| 1617 `DiskVersion::of_local` | local | true | `local` comes from `At::new(place, p).local()`, else LeftToGit. Its caller is `finish_revert` :1553 with `change.place` |

MARKED counts (guarded 4, local 6, own-place 1) match the 11 marked lines. The diff only adds comments (no code line changed). I did not run the audit test: the notes report 22/0, and the counts above were checked line by line.

## Files read
- `git show HEAD` (x7pa)
- crates/vr-ide/src/changes.rs: 285-492, 597-736, 1055-1300, 1305-1500, 1536-1625
- crates/vr-ide/src/place_audit_tests.rs: 1-400
- crates/vr-core/src/place.rs: 60-175
- crates/vr-ide/src/git.rs: 600-660, 895-967
- crates/vr-git/src/repo.rs: 1-140
- crates/vr-git/src/status.rs: 170-215
- $TEAM_WS/04_dev_X7-PA.md
- $TEAM_WS/review_X7.md (grep)

## Rule check X7-PA
| Rule | Status | Evidence |
|---|---|---|
| place-audit contract (11 markers true) | fail | 10/11 true. The `own-place` marker at :358 is false (blocker above) |
| BASE-9 | fail | an SSH root path reaches a local `git status` through the place-blind grouping at :434. Same finding |
| USER-21 | pass | the new comments and MARKED reasons name only vr-ide types and functions. No host, account, key file or project is named |

CHANGES_REQUESTED

## Re-check R1 (HEAD 2699607b, diff against 0fd1a5a8 only)

Earlier findings:
- [blocker] `own-place` at :358 / grouping — **closed.** `read_list` now keys `by_repo` on `(root.place, workdir)` (changes.rs:430-439). Each place's folders go only to the `Repo` that `folders()` took from `git_of(app, place)`, so the marker now holds. The kept-path check also gained `_ if r.place != key.0 => false`, so a LOCAL row can no longer mark an SSH key as listed. I traced the new test `changes_tests::ssh_repo_at_a_local_repos_path_is_listed_by_its_own_git`: LOCAL and the SSH place are open at the same path, and the server's git runs on another repo through `Remap`. It asserts that each section lists only its own untracked file and that no section shows `Failed`. With the old grouping the SSH section would have listed `only-local.txt`, which matches the red result in the notes (`["only-local.txt"]` vs `["only-server.txt"]`). The helper `same_path_places` lives in `remote_git_tests`, which is `#[cfg(test)]` (lib.rs:103).
- [minor] hidden rustix calls — **closed.** The `use` line now imports types only. `openat` (twice), `mkdirat` and `statat` are written as `rustix::fs::…`, each one an audited line with its own `guarded` marker. MARKED guarded 8 = field, use, work-tree openat, closure `std::fs::File`, closure openat, mkdirat, statat, unlinkat. That matches the marked lines.

No-follow chain: unchanged. The flags (`RDONLY|DIRECTORY|CLOEXEC`, plus `NOFOLLOW` below the work tree), `mkdirat` 0o777, `statat(.., SYMLINK_NOFOLLOW)`, the order of calls and the error mapping (LOOP → Outside, NOTDIR → link/file split, `remove_made` on every refusal) are all the same. Only the call paths changed, and one match arm became a block.

New local calls: none. The re-qualified calls are all inside `Held::open`, whose one caller (:1206) is behind `at.local()`. `read_list` adds no I/O, only the place key.

Findings: none.

## Files read (R1)
- `git show HEAD` (2699607b): changes.rs, changes_tests.rs, place_audit_tests.rs, remote_git_tests.rs
- crates/vr-ide/src/lib.rs:100-105
- crates/vr-ide/src/remote_git_tests.rs:1581-1584
- $TEAM_WS/04_dev_X7-PA.md `## Fix round 1`

## Rule check X7-PA (R1)
| Rule | Status | Evidence |
|---|---|---|
| place-audit contract (all markers true) | pass | own-place :358 holds after the per-place grouping (:430-439). The 6 `local` markers are unchanged and true. The 8 `guarded` markers are all inside `Held` / `Held::open`, behind `apply`'s `at.local()` (:1206) |
| BASE-9 | pass | no SSH root reaches a local git or the local disk. The new test proves each place is listed by its own git |
| USER-21 | pass | the new comments, test and helper name only vr-ide types and fixtures |

APPROVED
