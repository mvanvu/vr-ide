# FU-SEC SEC-16 guard: bind-mount aliases (dev, ino) + Skip written form

Mode: fix (security follow-up, batch USER-20). Worktree `.claude/worktrees/ws2-fu-sec`, branch `team/ws2-fu-sec`, base 344dfcd. Not staged, not committed.
Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, Agent, SubagentHandback.

## Progress
- start: notes created; read 04_dev_FX-SEC16.md (+ GF14), review_FX-SEC16.md, private.rs and its consumers
- step: design: Folder gets a OnceLock (dev, ino) taken at protect / made / first by-name hit; is_private and Skip::under compare ancestors' ids top-down; Skip::hides_entry compares DirEntry ino, stats only on an inode hit; Skip maps written + real forms from real and cleaned root
- step: private.rs rewritten (ids, made, hides_entry, written-form mapping, alias seam + 5 new tests); found stale-id risk (a removed protected test folder's inode reused) → an id match is confirmed against the folder itself (stat only on a match)
- step: consumers switched to hides_entry (file_index, tree, project), accounts::create calls made(), README + 07_features_vi.md updated, rustfmt
- step: rustfmt --check clean; cargo check queued (background)

## Design
`vr_core::private` (crates/vr-core/src/private.rs), still the one shared guard (USER-13):
- Each protected `Folder` now also carries its identity `(st_dev, st_ino)` (`Mutex<Option<Id>>`). Taken by `protect()` when the folder exists (one lstat at first registration; a known folder is still a no-fs no-op), by the new `made(dir)` (called by `ai::accounts::create` right after it makes `<state>/accounts`), or the first time a check meets the folder by name (`is_private` lexical/canonical hit, `Skip::hides_entry` spelling hit). No check of another path stats the protected folder to learn it.
- `is_private(path)`: lexical → canonical as before; when neither matches and an identity is known, `under_id` lstats `path`'s existing folders top-down (the user-given path, stopping at the first missing part or the first hit, so nothing below a protected folder is stat'ed) and compares with the known identities.
- `Skip::under(root)`: snapshot of the known identities; `whole` also when `real(root)` lies under a protected identity (lstat of root's own ancestors). New `Skip::hides_entry(path, ino)`: spelling match, else inode match against `DirEntry::ino()` (read with the name, no stat) and only on an inode hit one lstat of the entry to confirm the device.
- Stale identity guard: an identity match is confirmed by one lstat of the protected folder (`Folder::still`) — a removed folder leaves its inode number to the next folder made (very likely in test runs that protect and delete temp folders), which must not become private. This stat happens only on a match, never on a plain check; the in-process test server's walks never match the local folder, so qc_s8a's spy sees nothing.
- Nit: `Skip::under` maps both stored forms (written and canonical) from both root forms (`real(root)` and `clean(root)`), for `whole` and for `dirs`.
- Consumers: vr-fs `file_index::walk_one` and vr-search `walk_builder` `filter_entry` → `hides_entry(e.path(), ino(e))` (`ignore::DirEntry::ino`, unix; `None` elsewhere); vr-fs `Tree::children` → `hides_entry(&path, DirEntryExt::ino(&entry))`.
- Bind mounts cannot be made by an unprivileged test, so the tests use a `#[cfg(test)]` seam in `id_of` (thread-local alias → target: a path under the alias stats as the same path under the target), which is exactly what a bind mount looks like to lstat. Consumers' ino plumbing is covered by the existing vr-fs/vr-search SEC-16 tests (spelling path) and compile check; the identity branch is unit-tested in vr-core.
- Residual (documented in README wording): when the accounts folder ITSELF is the source of a bind mount at mount point X, `readdir` of X's parent reports the covered directory's inode, so a walk from above X does not match X by inode; a root at/under X, an opened path under X and a listing of X are still refused (`under_id` lstats the path itself, which reports the mounted folder). The common case in the review (a mount of the home folder) is covered.

## Files changed
- crates/vr-core/src/private.rs (identities, `made`, `Skip::hides_entry`, written-form mapping, test seam + 5 new tests)
- crates/vr-fs/src/file_index.rs (`ino` helper, `hides_entry` in `filter_entry`)
- crates/vr-fs/src/tree.rs (`hides_entry` with the entry's inode)
- crates/vr-search/src/project.rs (`ino` helper, `hides_entry` in `filter_entry`)
- crates/vr-ide/src/ai/accounts.rs (`create` calls `vr_core::private::made(&dir)`)
- README.md (Safety model: "bind mount ... not recognised" line replaced)
- .ai-dev-team/workspace/07_features_vi.md (worktree copy: last line drops the bind-mount limit; the SEC-16 feature line names bind mounts)

## Tests for the gate
Batch build mode (USER-20): no test run here. New tests in vr-core `private::tests` (each red on 344dfcd: `made`, `hides_entry` and the seam do not exist; behaviourally the alias and written-form asserts fail with the old matching):
- `a_second_mount_of_the_folder_is_known_by_its_identity` — alias of the temp home (seam): `is_private` true for alias/state/accounts, a file in it and a missing tail; false for alias/state and alias/state/other.txt; `Skip::under(alias)` not whole, `hides` false (not by spelling), `hides_entry(alias/state/accounts, Some(ino))` true, the `state` entry and `None` ino false, the same ino on another folder false (device+inode confirm); roots inside the alias folder → `whole`.
- `the_identity_of_a_folder_made_later_is_taken_when_it_is_made` — protected before it exists: a Skip/is_private of another place does NOT take its identity (no stat of it); `made()` does; then an alias path is private.
- `an_identity_counts_only_while_the_folder_still_has_it` — folder renamed away keeps its inode: the moved folder is not private / not whole / not hidden; the protected path is still private.
- `a_walk_that_meets_the_folder_by_name_takes_its_identity` — `hides_entry` by spelling fills the id.
- `skip_maps_the_folder_as_written_as_well_as_resolved` (nit) — protected via a link that is then replaced by a real folder: `Skip::under(base)` hides both `link/accounts` (written) and `data/accounts` (canonical); a root inside `link/accounts` → whole; a root spelled `./link/x/..`.
Related set for the gate: `cargo test -p vr-core private::`, vr-fs `file_index::tests::file_index_never_lists_the_ai_accounts_folder` + `tree::tests::tree_never_lists_the_ai_accounts_folder` (+ file_index/tree modules), vr-search `project::tests::search_never_reads_the_ai_accounts_folder` (+ project module), vr-ide `private_guard_tests`, `ai::accounts::tests`, `slash_tests::ws_open_refuses_the_accounts_folder_and_what_is_under_it`, `explorer_tests`, `search_tests`, `remote_ai_tests::qc_s8a` (strace spy: no local-state touch in the SSH window).
- step: check 1 rc=101 (E0505 in protect: closure borrowed `written`); fixed (closure takes the path); check 2 queued
- step: check 2 rc=0, no warning/error lines; target removed

## Commands run + result (trimmed)
- `rustfmt --edition 2024` then `--check` on crates/vr-core/src/private.rs, crates/vr-fs/src/file_index.rs, crates/vr-fs/src/tree.rs, crates/vr-search/src/project.rs, crates/vr-ide/src/ai/accounts.rs → rc=0.
- Check 1: `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FU-SEC/target $TB/run-heavy.sh cargo check --workspace --all-targets` → rc=101, `error[E0505]: cannot move out of written because it is borrowed` (private.rs `protect`); log qa-artifacts/FU-SEC/check1.log. Fixed (the `known` closure takes the path as an argument).
- Check 2 (same command, required to verify the compile fix): log qa-artifacts/FU-SEC/check.log
  ```
      Checking vr-ide v0.1.0 (.../worktrees/ws2-fu-sec/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 42.27s
  rc=0
  ```
  `grep -E "^(warning|error)" check.log` empty. Target dir removed.

## Deviations
- Two cargo checks instead of one: the first failed to compile; the second verifies the fix. No other cargo command.
- An identity match stats the protected folder once to confirm it is still that folder (`Folder::still`); without it, inode reuse after a protected temp folder is removed would make unrelated folders private (flaky tests, and a false refusal in production). It runs only on a match, never on a plain check.
- 07_features_vi.md edited in the worktree copy (tracked in the repo, same content as the main checkout's copy).

## Out-of-scope issues noticed
- `links.rs` (lexical accounts check) and the folder picker (`app_workspace.rs` private list) keep their own path checks; they could ask `vr_core::private::is_private` to get the identity match too.
- The accounts folder itself bind-mounted at a mount point is not matched by inode from a walk above the mount point (readdir reports the covered inode); see Design.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shared guard | capabilities.md (`vr_core::private`) | extended in place, no new module |
| entry inode without stat | ignore 0.4.35 `DirEntry::ino`, std `DirEntryExt::ino` | used |
| account folder creation hook | `ai::accounts::create` | one `made(&dir)` call |

## Self-review (COST-31)
Locks: `matches` takes the read lock itself, so `is_private` and `Skip::under` drop theirs before `under_id` (no nested read on a std RwLock). Stats: none of the protected folder per check (only `protect` first time, `made`, a by-name hit, or an identity match); ancestors of user paths only. Empty list → no cost. Found and fixed: E0505; a stale-inode false positive (added `still`); README wording narrowed to what is covered.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-13 "code enforces it, deterministically, at one shared guard — not per caller by convention" | pass | identity matching added inside the one shared guard `vr_core::private`; consumers only pass the entry inode |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | only cargo: `run-heavy.sh cargo check --workspace --all-targets` (twice: compile error, then rc=0); no build/test/clippy |
| SEC-16 | pass | a second mount of a folder above the accounts folder is refused by open (`is_private` via ancestor ids), walks (`hides_entry` inode + device), listings and roots (`whole`); no open/read/list inside |
| BASE-1 | pass | diff limited to the guard, its three walk consumers, accounts::create hook, README, 07_features_vi.md |
| BASE-2 | pass | no contract change; `Skip::hides` kept, `hides_entry` and `made` added |
| BASE-3 | pass | 5 new tests written first-class, listed under Tests for the gate, red on 344dfcd |
| BASE-4 | pass | check output above; tests at the batch gate |
| BASE-5 | pass | heavy command via run-heavy.sh; nothing left running |
| BASE-6 | pass | English why-comments only |
| BASE-9 | pass | guard stricter; no secret logged |
| BASE-10 | pass | no test run (batch); related set listed |
| BASE-11 | pass | worktree only, no stash/reset |
| BASE-14 | pass | checks ran as background tasks, resumed on notification |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first, progress per step |
| BASE-22 | pass | test names follow private.rs neighbours |
| BASE-23 | pass | open (is_private), walk entry (hides_entry), walk/list root (whole), lazy id (made, by-name) each tested |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard deferred to the gate per USER-20; rustfmt --check clean |
| BASE-32 | pass | D-WS2-16 guard kept; review FX-SEC16 minor + GF14 nit addressed |
| BASE-34 | pass | one guard denial (inline python write) → used Write/Edit tools instead, same effect allowed by the guard text |
| BASE-38 | pass | rustfmt only on changed files |
| BASE-51 | pass | no experiment |
| BASE-54 | pass | logs only in qa-artifacts/FU-SEC; target removed |
| COST-1 | pass | cargo via run-heavy.sh |
| COST-3 | pass | no sleep/poll |
| COST-8 | pass | Edit/Write tools for code edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related tests listed |
| COST-13 | pass | scratch in qa-artifacts/FU-SEC |
| COST-16 | pass | output to log, summary read |
| COST-26 | pass | no runs beyond the checks |
| COST-31 | pass | Self-review section |
| COST-37 | pass | CARGO_TARGET_DIR under qa-artifacts |
| COST-38 | pass | batch: check only, Tests for the gate |
| COST-39 | pass | wrapper finished, no leftovers |
n-a: BASE-7 (no commit) · BASE-8 (no dependency) · BASE-12 (nothing outside repo) · BASE-13 (no untracked file deleted) · BASE-20 (nothing removed) · BASE-21 (no secret) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code only) · BASE-29, BASE-41 (no browser/credentials) · BASE-31 (no container) · BASE-33 (no other system) · BASE-35 (no further user rule for this area) · BASE-36 (vr-ide scope) · BASE-37 (review finding, not a running-app defect) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-42 (no test settings) · BASE-43 (no roles) · BASE-44 (no fake adapter) · BASE-45, BASE-52 (no AC-n) · BASE-46 (no runtime evidence; gate) · BASE-47 (no computed value) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (developer, not verifier) · BASE-53 (no stored value) · BASE-55 (no screen change)
n-a: COST-2, COST-6, COST-7, COST-19, COST-20, COST-21, COST-24 (qc/browser) · COST-4 (no suite run) · COST-5 (no browser/server) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader) · COST-14 (no CI) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-23 (no long run) · COST-25 (no load) · COST-28 (no flake) · COST-30 (reviewer)
