# Review FX-SEC16 — shared SEC-16 guard (code + security, by reading, USER-20)

Scope: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-fx-sec16 diff b3eb4eb..0fda835` (12 files). Notes: 04_dev_FX-SEC16.md. I ran no cargo and wrote no project file.

Verdict: **APPROVED** — minor 1, nit 1 (neither blocks).

## Findings

[minor] crates/vr-core/src/private.rs:54-71 (`Skip::under`) and 85-104 (`real`) — the folder is matched by its realpath spelling only, so a root that reaches the same folder through a bind mount is walked
Scenario: the user adds a root whose path is a second mount of the home folder, for example a toolbox or distrobox host mount such as `/run/host/home/u`, or a bind mount of `/home/u` under `/mnt`. realpath does not unify bind mounts. `real_root` (`/run/host/home/u`) is then not a prefix of the protected `/home/u/.local/state/vr-ide/accounts`, so `skip.dirs` stays empty. The Go to File walk (file_index.rs) and the project search walk (project.rs) enter `…/.local/state/vr-ide/accounts/work/` there: `.credentials.json` is indexed, and its content can match a search. `App::open_path` and `in_accounts` miss it for the same reason. Bind mounts are uncommon, so this is minor.
Fix: identify the protected folder also by `(st_dev, st_ino)`, taken once in `Skip::under` and in `is_private`. In `filter_entry`, compare a directory entry's inode (`ignore::DirEntry::ino()`, no extra stat on unix), and stat only on an inode match to confirm the device. `is_private` can do the same comparison for each existing ancestor of the path.

[nit] crates/vr-core/src/private.rs:34-40 (`is_private`) — the guard stats inside the folder before refusing
`real(path)` calls `canonicalize` on the full path first. For `<state>/accounts/work/.credentials.json`, realpath lstat's `work` and `.credentials.json` inside the folder: a metadata look, with no open, read or listing. This is acceptable under the SEC-19 amendment (lstat inside an account folder is allowed; content, names and listing are not), and it also covers the tree's and index's per-symlink `is_private`. Cheap to tighten: return true when the lexical path (after `.` and `..` are cleaned) starts with the protected folder's written or canonical form, and canonicalize only otherwise.

## Checked and fine
- (1) **Coverage.**
  - Root above the folder: `Skip.dirs` hides the folder at the walker's `filter_entry`, before it is entered, in both file_index and the search `walk_builder`. In the tree, `hides` drops the entry itself.
  - Root equal to or inside the folder: `whole` returns a "private folder" error, or an empty listing for `Tree::children`.
  - Links: walks do not follow links. A symlink entry is checked with `is_private` before `is_file`/`resolve_symlink`. Expanding a link to the folder recomputes `Skip::under(dir)` and gets `whole`. A state folder reached through a link inside the root is recomputed per directory.
  - Paths: `..`, relative paths (`App::resolve` runs before the guard) and files not made yet are all covered by `real`, which resolves the longest existing prefix and adds the missing tail lexically.
  - A dangling link into the folder is not private, but it opens nothing (`open_doc` returns NotFound) and walks do not list it.
  - `protected()` also resolves an accounts folder that does not exist yet (its tail is lexical), so a folder created during a long walk is still skipped.
  - Every local opener reaches the guard through `App::open_path`: CLI, session restore, typed Open, Go to File, search, explorer, run report. Path completion goes through `in_accounts` on its base.
- (2) **The guard's own reads.** Walks and listings never enter the folder; one `read_dir` entry for its name is all. `is_private` stats inside only (nit above).
- (3) **TOCTOU.** Between the check and the open, only a same-uid process could swap a link, and such a process can read the credentials directly. Not worth a finding.
- (4) **Remote places.** vr-server never calls `protect`, so its list is empty and walks there are unchanged. vr-ide calls `is_private` only through `in_accounts`/`open_path` on LOCAL paths, and SSH files open through `place_jobs`.
- (5) **Tests.** Each listed behaviour test asserts exact lists or a refusal, so each would fail if its guard line were removed:
  - the file_index list without `.credentials.json` or the link;
  - the tree listing with hidden files shown;
  - search for "needle" in the credentials file;
  - the `open_path` refusals;
  - Go to File and the explorer with hidden files shown.
  On b3eb4eb they also fail to compile, since `vr_core::private` is new. The main.rs order test is a source-text check; it is acceptable.
- (6) `real(d.as_path())`: `d` is `&PathBuf`, and `real(d)` would deref-coerce to the same `&Path`. The edit is type-equivalent.
- Registration: main.rs protects `vr_config::state_dir()` (the `VR_IDE_STATE_DIR` override is read the same way) before `load_workspace` sets `app.ai.state_dir` from that same function. `in_accounts` also registers the app's own state.

## Files read
| File | Status |
|---|---|
| crates/vr-core/src/lib.rs | read |
| crates/vr-core/src/private.rs | read |
| crates/vr-fs/src/file_index.rs | read |
| crates/vr-fs/src/tree.rs | read |
| crates/vr-ide/src/ai/accounts.rs | read |
| crates/vr-ide/src/app.rs | read (open_path; load_workspace state source) |
| crates/vr-ide/src/commands/slash.rs | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/main.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read (count change) |
| crates/vr-ide/src/private_guard_tests.rs | read (test list, setup) |
| crates/vr-search/src/project.rs | read |

## Rule check FX-SEC16
| Rule | Result | Evidence |
|---|---|---|
| SEC-16 | pass | walks and listings skip the folder before entering it; `open_path` refuses; links and `..` resolved; stat-inside residue in `is_private` (nit, allowed by SEC-19); bind-mount spelling gap filed minor |
| SEC-19 | pass | only lstat/realpath inside the folder, from `is_private`; nothing opened, read or listed |
| SEC-R19 / remote | pass | server process has an empty list; vr-ide checks LOCAL paths only |
| USER-13 | pass | one process-wide guard consulted by code at every walk, listing and open; no caller can leave it out |
| USER-20 | pass | developer: one cargo check, rc 0; one type-equivalent edit after it; reviewer ran no cargo |
| BASE-23 | pass | one behaviour test per entry point, plus unit tests of the guard |

APPROVED FX-SEC16 — FINDINGS 2 (minor 1, nit 1)

## Re-check GF14
Diff: `git -C /home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2c-int show ee68d03` (private.rs, private_guard_tests.rs). Notes: `## GF14`. Read only; I ran no cargo and wrote no project file.

### Paths into the folder: none newly missed
- **Folder made after protect.** `protect` stores `real(clean(dir))`, which resolves the longest existing prefix and adds the missing tail as written. A folder created later as a plain directory therefore has exactly that canonical form, and so does a state folder created later. Test `private_covers_a_folder_made_after_it_was_protected` covers it.
- **`..` and `.`.** The lexical pre-check can only add refusals: `clean` collapses `x/link/..` lexically, which at worst refuses a path the kernel would resolve elsewhere, the safe direction. When the lexical check does not match, `real(path)` runs as before. So nothing the earlier version refused is let through, and `..` detours are still resolved.
- **Relative paths.** `clean` leaves them relative, so the lexical check is skipped and `real(path)` resolves them against the cwd as before. `App::open_path` passes an absolute path after `resolve`.
- **Symlink into the folder.** No lexical match, so `real(path)` resolves the link and its result is compared with `d.real`, unchanged. Walks still do not follow links.
- **Walks.** `Skip::under` reads only the stored canonical forms, so no walk stats the protected folder any more. The gate cause is fixed: the in-process test server walks its own root and only `real(root)` is resolved. The stat-inside nit from the first round is also gone for paths spelled inside the folder.

### Trade-off (parent turned into a symlink after protect): acceptable under SEC-16
It needs the state folder, or one of its parents, to be moved and replaced while vr-ide runs. Only the user or a same-uid process can do that, and such a process can read the credentials directly. The next start protects the new layout.

### Findings
[nit] crates/vr-core/src/private.rs (`Skip::under`) — `Skip::under` uses only the canonical form, while `is_private` uses both forms
Scenario: at start `~/.local/state` was a symlink to `/data/state`, so `real` = `/data/state/vr-ide/accounts`. While vr-ide runs, the link is replaced by a real folder that holds the accounts. A walk of `$HOME` now enters `~/.local/state/vr-ide/accounts`: neither stored form maps it, because `written` is not consulted by `Skip`. This belongs to the same restructuring class as the accepted trade-off.
Fix (no stat): in `Skip::under`, also map `d.written` with `strip_prefix(real_root)` and with `strip_prefix(clean(root))`, as `is_private` already checks both forms.

Rule check update: SEC-16 pass (checks never stat the protected folder; walks and opens still refuse it; residual restructuring gap accepted) · SEC-19 pass (no stat inside the folder for paths spelled inside it) · SEC-R19 / remote pass (the in-process server walk no longer touches the local state) · USER-13 pass · USER-20 pass (the developer's gate-fix cargo runs went through run-heavy one at a time; reviewer none).

APPROVED GF14 — FINDINGS 1 (nit 1)
