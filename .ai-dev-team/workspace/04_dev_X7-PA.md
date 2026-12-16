# X7-PA place_audit_tests red on team/ux4 (changes.rs)
- Files changed: crates/vr-ide/src/changes.rs (13 comment lines: 11 place markers, 1 doc line on `Held::open`, 1 continuation line), crates/vr-ide/src/place_audit_tests.rs (3 MARKED rows for changes.rs + their reason comments).
- Tests added: none. No call was routed differently, so there is no routing fix and no new behaviour to prove. The two audit tests are the proof.
- Red proof: on aef70637 `place_audit_tests::place_audit_at_on_lines_and_own_place_marks_match` and `place_audit_every_audited_line_is_marked` FAILED (leader's output $TEAM_WS/qa-artifacts/ux4-red/place.txt: changes.rs:356, 695, 700, 706, 1350, 1352, 1402, 1409, 1432, 1482, 1604). After the edits: both ok.
- Snapshots changed: none.
- Deviations: none. Out-of-scope: none.

## Decision per flagged line (aef70637 line numbers)
| Line | Call | Can an SSH place reach it? | Evidence | Action |
|---|---|---|---|---|
| 356 | `root.on(place)` in `folders` | yes, but only to the same place | the path goes only to `git_of(app, place).repo_of_root(path)` (that place's own git) and into `RootList { place, root }`. Every later disk use pairs it with its place again: `At::new(c.place, ..)` (read_now, kind_of, apply) or that place's git (`repo_of_root(&change.root)` :596/:966, `status_in`) | `// place: own-place` |
| 695 | `std::fs::symlink_metadata(p)` in `read_current` | no | `p` comes from `if let Some(p) = at.local()`. `At::local` returns `Some` only when `place.is_local()` (vr-core place.rs:110). A server place goes to `fs.read_bytes` below | `// place: local` |
| 700 | `meta.is_file()` | no | metadata read on the line above from that `LocalPath`; no new I/O | `// place: local` |
| 706 | `std::fs::read(p)` | no | same `LocalPath` `p` | `// place: local` |
| 1350 | `std::fs::symlink_metadata(l.as_path())` in `kind_of` | no | `l` comes from `if let Some(l) = at.local()`. A server place lists the parent through `fs.children` below | `// place: local` |
| 1352 | `m.is_dir()` | no | metadata already read from that `LocalPath` | `// place: local` |
| 1402 | `dir: std::fs::File` (`Held` field) | no | only `Held::open` builds a `Held`. Its single caller, `apply` (:1201), runs it inside `if at.local().is_some()`. The SSH branch uses `make_dirs` + `fs.save_doc` | `// place: guarded` |
| 1409 | `use rustix::fs::{.., openat, mkdirat, statat}` in `Held::open` | no | same caller check as above. This is not a hiding import: the audit's `hiding_import` looks at `std::fs` / `unix::fs` only, and each call keeps its full name in the function | `// place: guarded` |
| 1432 | closure `\|dir: &std::fs::File\| openat(.. NOFOLLOW ..)` | no | runs only on folders held by `Held::open`. This is the no-follow write chain, and it is unchanged | `// place: guarded` |
| 1482 | `rustix::fs::unlinkat(parent, name, REMOVEDIR)` in `remove_made` | no | `parent` fds come from `Held::open`'s `mkdirat` on this machine | `// place: guarded` |
| 1604 | `DiskVersion::of_local(&local)` in `trash_if_seen` | no | `local` comes from `At::new(place, p).local()`, else `Err(LeftToGit)` | `// place: local` |

MARKED: `("changes.rs", "guarded", 4)`, `("changes.rs", "local", 6)`, `("changes.rs", "own-place", 1)`.
The X7 write chain (openat / O_NOFOLLOW / mkdirat / statat / unlinkat, `write_bytes_if_seen_in`) did not change. `git diff -U0 changes.rs` shows only added `//` lines (command below).

## Commands (CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/X5/target, via run-heavy.sh, --manifest-path .worktrees/x7pa/Cargo.toml)
- `cargo check --workspace --all-targets`: Finished `dev` profile in 56.75s
- `cargo test -p vr-ide place_audit`: test result: ok. 22 passed; 0 failed
- `cargo test -p vr-ide changes`: test result: ok. 56 passed; 0 failed
- `cargo test -p vr-ide recovery`: test result: ok. 29 passed; 0 failed
- `rustfmt --edition 2024 --check crates/vr-ide/src/changes.rs`: clean
- `git diff -U0 crates/vr-ide/src/changes.rs | grep '^[+-][^+-]' | grep -v '^+ *//'`: no lines (comments only)
- Full output: $TEAM_WS/qa-artifacts/X7-PA/run.txt

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| marker words and wording | place_audit_tests.rs MARKERS doc, existing markers (places.rs, folder_picker.rs, app.rs) | reused `local` / `guarded` / `own-place` as defined there |

## Failure cases
- marker on an SSH-reachable call: n-a. Each marked line sits behind `At::local()` (LOCAL only), or behind `Held::open`, whose only caller checks `at.local()`. The one `own-place` line hands its path only to the same place (table above). Existing tests already show SSH reverts never touch this machine's disk: changes_tests `ssh_revert_writes_through_the_helper`, `ssh_symlinked_folder_is_refused` and `ssh_diff_and_revert_reads_leave_the_open_tab_state_alone` (all in the 56 passing).
- changing the X7 write chain's no-follow guarantees: n-a. Only comments were added (diff check above). `folder_swapped_for_a_link_after_the_check_is_never_written_through` and `symlinked_folder_*` still pass.

## Self-review
- Every marker names the check that keeps a server path away, with the line it points to. None of them only silences the audit.
- MARKED counts match the audit (`place_audit_marked_rows_match_the_marked_lines` ok).
- The comment block right above covers only the next line. The 356 marker is a two-line block placed right above `let Some(path) = root.on(place)`, and the audit accepted it.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 0: marker comments + MARKED rows; round 1: the `read_list` grouping, the rustix call paths, one test and its helper (4 files, the review's two findings only) |
| BASE-3 | pass | round 0: the 2 audit tests FAILED on aef70637, then 22 passed. Round 1: `changes_tests::ssh_repo_at_a_local_repos_path_is_listed_by_its_own_git` FAILED on 0fd1a5a8 (left ["only-local.txt"], right ["only-server.txt"]; qa-artifacts/X7-PA/red1.txt), then ok after the fix (run-r1.txt) |
| BASE-6 | pass | each marker comment says why the call is local; none narrates history |
| BASE-9 | pass | round 1: `read_list` groups by (place, workdir), so an SSH root never reaches LOCAL's git (changes.rs `read_list`; test above). Every other marked line is tied to `At::local` or to `apply`'s check (decision table) |
| BASE-14 | pass | check + tests ran as one background task |
| BASE-19 | pass | these notes were started before the first edit |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt --check on changes.rs only |
| BASE-51 | pass | no mutation was needed: round 1's red is the new test on the unfixed code. Pre-edit copies: qa-artifacts/X7-PA/changes.rs.orig and changes.rs.r1-before |
| BASE-54 | pass | outputs only in qa-artifacts/X7-PA (build reused X5's target as the brief said) |
| COST-5 | pass | nothing left running (the background task exited 0) |
| COST-8 | pass | edits through the Edit tool, one pass per spot |
| COST-26 | pass | only the related filters were run: place_audit, changes, recovery and (round 1) remote_git |
| COST-31 | pass | `## Failure cases` and `## Self-review` above |
| GOLDEN-1 | pass | new test `ssh_repo_at_a_local_repos_path_is_listed_by_its_own_git` plus the existing ssh_* tests (changes 57 passed, remote_git 30 passed) |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | the code picks the git per place; no new choice is left to the user or the model |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | comments name only vr-ide types |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | nothing removed; zero removed names to grep |

n-a: BASE-2, BASE-4, BASE-5, BASE-7, BASE-8 (no contract, data or dependency change) · BASE-34, BASE-35 (no network or UA use) · COST-15 (no snapshots) · USER-5 (no keys) · USER-25 (no user docs) · design_taste (no UI) · all other BASE, COST and GOLDEN IDs not exercised by a comment-and-count change.


## Fix round 1
Review: $TEAM_WS/review_X7-PA.md (CHANGES_REQUESTED).
1. [blocker] `own-place` marker false: `read_list` grouped roots by workdir only, so the SSH root went to LOCAL's `git status`. **fixed.** `by_repo` is now `Vec<(PlaceId, Repo, Vec<usize>)>`, matched on `root.place` and `workdir`, so each place's folders get status from that place's own repo. In the same function, the kept-path check now accepts only a root of the key's own place (`_ if r.place != key.0 => false`). Otherwise a kept SSH path could count as "listed" because a LOCAL row has the same path. With the grouping fixed, the 356 `own-place` marker is true: the path reaches only its own place's git. I kept the marker text.
   - Test: `changes_tests::ssh_repo_at_a_local_repos_path_is_listed_by_its_own_git`. LOCAL's repo and an SSH place's repo sit at the same path; the server's git runs through `Remap` onto another repo. Each section must list only its own untracked file, and no section may fail. Red on 0fd1a5a8 at changes_tests.rs:503: `left: ["only-local.txt"] right: ["only-server.txt"]`. Green after the fix.
   - Helper: `remote_git_tests::same_path_places` (pub(crate)) builds that window. It uses the existing `Remap`, `add_place` and `server_exec`.
2. [minor] `use rustix::fs::{.., mkdirat, openat, statat}` hid three calls. **fixed.** The import now brings in types only (`AtFlags, CWD, FileType, Mode, OFlags`). `openat` (work tree and closure), `mkdirat` and `statat` are called as `rustix::fs::…`, each on its own marked `guarded` line. The closure's `std::fs::File` line keeps its marker. MARKED `("changes.rs", "guarded", 4)` → `8`: field, use, work-tree openat, closure signature, closure openat, mkdirat, statat, unlinkat. Behaviour is unchanged: same calls, same flags (`NOFOLLOW`, `SYMLINK_NOFOLLOW`), same order and error mapping. The only changes are the call paths and one match arm turned into a block. `folder_swapped_for_a_link_after_the_check_is_never_written_through`, `folder_swapped_for_a_file_after_the_check_is_left_to_git` and `symlinked_folder_*` pass.

Commands (run-heavy.sh, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/X5/target; full output qa-artifacts/X7-PA/run-r1.txt):
- `cargo check --workspace --all-targets`: Finished, no warnings
- `cargo test -p vr-ide place_audit`: 22 passed; 0 failed
- `cargo test -p vr-ide changes`: 57 passed; 0 failed
- `cargo test -p vr-ide recovery`: 29 passed; 0 failed
- `cargo test -p vr-ide remote_git`: 30 passed; 0 failed
- rustfmt (edition 2024) on changes.rs, changes_tests.rs, remote_git_tests.rs: clean

Failure cases (round 1):
- marker on an SSH-reachable call: test `changes_tests::ssh_repo_at_a_local_repos_path_is_listed_by_its_own_git` (same path on LOCAL and SSH).
- changing the X7 write chain's no-follow guarantees: tests `folder_swapped_for_a_link_after_the_check_is_never_written_through`, `symlinked_folder_is_never_written_through` (unchanged, pass).
- An OutsideRepo error of one place failed the other place's section: covered by the same new test's `Line::Failed` assertion. Groups are now per place, so an error marks only that place's roots.

## New states (round 1)
None: no thread, cache or branch was added. The grouping key gained the place.

## Files
crates/vr-ide/src/changes.rs
crates/vr-ide/src/changes_tests.rs
crates/vr-ide/src/place_audit_tests.rs
crates/vr-ide/src/remote_git_tests.rs

DONE X7-PA
