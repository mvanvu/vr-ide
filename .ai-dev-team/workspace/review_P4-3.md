# Review P4-3: state folder `.ai-dev-team` and legacy migration

Verdict: **CHANGES_REQUESTED**

Diff: `git -C .claude/worktrees/p4-3 diff master...7b2e023` (37 files). The mutation grep (`|| true`, `&& false` on `+` lines) returns nothing. The red-proof mutations are gone: `run_active` is real, the migration is called, and the legacy symlink check is present (`orch/migrate.rs:89`). This repo's `.ai-dev-team/` is not touched by the diff, and the repo has no `.vr-team/`.

## Findings

1. [major] crates/vr-git-write/src/lib.rs:299,367,392 — the commit's parent is not pinned, so a concurrent commit gets reverted in HEAD.
   Scenario: `head` is read at :299 and the private index is built from it at :367. `git commit` at :392 takes whatever HEAD is at commit time as the parent. That moment comes after `git mv` and after every hook has run, and the default timeout is 600 s. Suppose the user commits Y in a terminal or another tool during that window. Our commit then gets parent Y but tree X plus the renames. HEAD silently drops Y's changes, which reappear as staged changes in the real index.
   Fix: build the commit with `write-tree` on the private index, then `commit-tree -p <head>` (signing via `-S` when `sign::enabled`), then `update-ref -m <msg> HEAD <new> <head>`. That last step is a compare-and-swap and fails if HEAD moved. On failure, `git mv` back. Add a test that moves HEAD between the build and the update.

2. [minor] crates/vr-git-write/src/lib.rs:392 — hooks: my judgement is that this commit should skip them, which fix 1 does by construction.
   The commit only renames HEAD's blobs, so content hooks have nothing new to check. Running them has three costs:
   - An auto-staging pre-commit hook (`git add` in a formatter hook) writes working-tree content into the private index. The commit then holds more than the moved paths.
   - A strict commit-msg hook, for example one that demands a ticket ID, fails every time. The leader then starts anyway and creates `.ai-dev-team/`, and every later start reports `Both`. The legacy board stays stranded, with a notice but no recovery by code.
   - A slow hook delays the team start on the check thread for up to 600 s, on every retry.

   Record the choice as a decision (USER-13: code decides). If the leader keeps hooks, fix 1 still needs a check of HEAD's parent after the commit.

3. [minor] crates/vr-git-write/src/lib.rs:384 — `git mv <dir> <existing dir>` moves the folder *into* the target.
   Scenario: the `to` absence check (:291–293) is a TOCTOU check. If `.ai-dev-team/` appears before :384, for example from a plain-claude prose run (AC-T7), the result is `.ai-dev-team/.vr-team/…`. The commit then records `.ai-dev-team/<files>`, and those files are not on disk at those paths.
   Fix: after `git mv`, verify that `to/<basename(from)>` does not exist and that `from` is gone. Otherwise run `git mv` back and refuse. Alternatively, do the FS move with `renameat2 NOREPLACE` and move the real-index entries with `update-index --index-info` (the same entry lines as the private index, with the real index's blobs).

4. [minor] crates/vr-git-write/src/lib.rs:349–352 with crates/vr-ide/src/orch/migrate.rs:114–116 — a folder that is staged but never committed is never migrated.
   Scenario: `tracked_files` (real index) is non-empty and HEAD has no entries, so move_dir refuses. `NotMoved` comes back on every start, and after the first leader it becomes `Both` forever.
   Fix: when HEAD has nothing under `from`, run `git mv` with no commit (the entries stay staged at the new path). Add a test.

5. [minor] crates/vr-ide/src/orch/migrate.rs:114–121 — when two windows start a team at once, the loser shows a false warning.
   Scenario: window A moves the folder. Window B already passed :86–99. Its `tracked_files` returns empty because `dir_path` accepts a missing dir, so it falls through to `rename`, which fails with ENOENT. B then shows "`.vr-team/` was not moved (No such file or directory)", although the folder was moved. No data is at risk: `git mv` and NOREPLACE both serialize correctly.
   Fix: on NotFound of the legacy folder at move time, re-check whether `STATE_DIR` exists now. If it does, return `Nothing` (or a "moved by another window" outcome) instead of `NotMoved`.

6. [minor] crates/vr-git-write/tests/move_dir.rs — no test covers the unmerged-index refusal. The brief lists it among the refusals, and the developer's table claims every refusal is covered.
   Fix: add a test that creates a conflicted index, then asserts `Refused`, an unchanged HEAD and the folder still in place.

7. [minor] crates/vr-ide/src/orch/heavy.rs:157–158 — the doc comment now contradicts itself: "`.ai-dev-team/local.md` … no fallback to the pre-D110 `.ai-dev-team/local.md`".
   Fix: "no fallback to the legacy folder's `local.md`" (name it through `LEGACY_STATE_DIR` in prose, not as a literal).

8. [minor] crates/vr-ide/src/orch/migrate.rs:43–76 — i18n (D137).
   The older team-start notes in `ai/team_start.rs` (:563–615) are English literals, so the precedent the developer cites is real. But it predates D137, which says each task that *adds* user-facing text adds its own en/vi keys. These five texts are new, so a Vietnamese user gets English migration notices.
   Fix: put the five texts in `team.migrate_*` keys in `en.toml` and `vi.toml`, rendered through `tf` in `team_start` (`Outcome` can keep returning data plus a key). The cost is small. The other renamed keys (`import_nothing`, `import_none`, `no_board`) are correct in both files.

## Answers to the brief
- Only the moved paths are named: the private index is HEAD plus the renames, so the commit holds only `from/* → to/*` with HEAD's blobs. Staged and unstaged changes inside and outside the folder are kept: the real index gets `git mv`, and the moved entries keep their staged blobs. Rollback with `git mv` back is sound. Refusals for a symlinked dir, an existing target, bad paths (`rel_parts`) and a linked worktree (`GitWriter::open`) are correct. The git runner clears its environment (`env_clear`; outer `GIT_INDEX_FILE` is dropped and only our absolute one is added), uses `--literal-pathspecs`, passes paths after `--`, and never invokes a shell. The verb fits the validation model (`dir_path` and `message`). Open issues: findings 1–4.
- Migration trigger, gating, remote/local-root exclusion, `Both` handling and NOREPLACE rename: correct. I accept the developer's stated limit, that a prose run outside vr-ide is invisible, together with fix 3.
- The literal sweep is complete. `no_vr_team.rs` has exactly one exempt line, matched whole in its own file and asserted to exist. `run-heavy.sh` reads `.ai-dev-team/local.md`.
- The place_audit exemption for `orch/migrate.rs` is justified: it only takes a `LocalPath`, `local_repo` returns `None` in remote windows, and it does its own no-follow checks.

## Rule check P4-3
| Rule | Result | Note |
|---|---|---|
| USER-13 | pass | the move, trigger, run-active check, tracked/untracked choice and commit are all code; the hooks decision should be recorded (F2) |
| USER-4 | pass | only the repo's own git and the folder; no settings or account files |
| D125 | pass | nothing under account/credential stores read (nor by this review) |
| BASE-10 | pass | related tests, one `--lib`, fmt and clippy shown in notes |
| BASE-11 | pass | the diff does not touch this repo's `.ai-dev-team/` |
| TDD / red proofs | pass | mutations listed; no live mutation left |
| D137 | fail (minor) | F8 |
| Secure by default | pass | no-follow, NOREPLACE, LocalPath, scrubbed env |

## Files read
All 37 files in the diff were read in full, or as their diffs for the literal-only renames (store, runtime, tools, lifecycle, merge, mon_*, auto_clear*, switch, board_tab, commands/team, place_tests, reload_tests, orch_board_tests, team_native_tests, testdata/monitor/leader.jsonl, keymap.toml, docs/keymap.md, README.md). Fully read: vr-git-write `cmd.rs`, `lib.rs`, `validate.rs`, `tests/move_dir.rs` (names and assertions); `orch/migrate.rs`, `orch/migrate_tests.rs` (run-active and symlink tests), `ai/team_start.rs` hunks, `orch/mod.rs`, `orch/heavy.rs`, `orch/mon_collect.rs`, `tests/no_vr_team.rs`, `place_audit_tests.rs`, `testdata/run-heavy.sh`, `docs/team.md`, i18n en/vi.

---

# Re-review P4-3 fix round 1 (90ee13b, against 7b2e023)

Verdict: **APPROVED** (two minor findings, below; neither blocks).

Round-1 findings:
- F1: fixed. The order is `write-tree` → `commit-tree -p <head> [-S]` → `git mv` + `mv_checked` → `update-ref -m … HEAD <new> <head>` (lib.rs:396–444).
  - A refused CAS calls `mv_back(to, from)`. That is the inverse `git mv`, which restores the index entries (blob, stage, flags) and the folder. No ref was moved, so the index and folder end up exactly as before.
  - The commit object left behind by commit-tree is unreachable and harmless.
  - In the ms between `git mv` and `update-ref`, a user commit could capture the rename. CAS then refuses ours and the folder goes back. Nothing is lost, and I accept that.
- F2: D138/D139 recorded. Commit hooks no longer run. Keeping `reference-transaction` is reasonable: a refusal there puts the folder back.
- F3: `mv_checked` covers the reachable race. See finding R1 for one edge case.
- F4: staged-only is fixed. Only `git mv` runs, the result is `Ok(None)`, and the notice is `Staged`. Tested at both levels.
- F5: `settle` works for the two-window case. See finding R2.
- F6: `move_dir_refuses_an_unmerged_index` added.
- F7: fixed.
- F8: the `team.migrate_*` block is in en.toml and vi.toml, rendered with `tf`. `lang` is captured before the thread. Placeholders match in both languages.
- Signing: `-S` is passed when `sign::enabled`, after the existing probe. A failure maps to `WriteError::Signing`. Tested.
- Seam: `SEAM_MIGRATE_GIT_ENV` and its read in `migrate_git_options` are both `#[cfg(test)]`. The release build always uses `Options::default()`. The 8 adopted tests live in `team_native_tests.rs`, which is a `#[cfg(test)]` module (team_start.rs:951).
- Grep for `|| true` / `&& false` on the added lines of 90ee13b: empty.

New findings:

R1. [minor] crates/vr-git-write/src/lib.rs:449 `mv_checked` — false positive when the legacy folder contains a child with its own name (`.vr-team/.vr-team/`).
   Scenario: the move is correct, but `to/.vr-team` now exists, so it is read as "moved inside". `mv_back` then moves only the inner folder out to `.vr-team`. The state folder ends up split across `.ai-dev-team/` and `.vr-team/`, with a notice that wrongly says "the folder is back". After the first leader, every start reports `Both`. No file is lost.
   Fix: before `git mv`, record `from`'s (dev, ino). Afterwards, require `to` to have that identity. If it does not, move back `to/<name>`.

R2. [minor] crates/vr-ide/src/orch/migrate.rs:106 `settle` — it also hides our own double failure.
   Scenario: `update-ref` is refused (or `mv_checked` finds a target made meanwhile), and then `mv_back` fails. The folder now sits at `.ai-dev-team/` (or inside it) with the rename staged but not committed. Since `.vr-team` is gone and `.ai-dev-team` exists, `settle` turns the `NotMoved("…could not be moved back…")` into `Nothing`, and no notice is shown.
   Fix: apply `settle` only when the legacy folder was already gone before this window's move started. For example, `move_now` returns a dedicated outcome when the source is missing at the start: `dir_path` or `symlink_metadata` NotFound, or rename ENOENT. Keep every other `NotMoved`.

## Rule check P4-3 (round 1)
| Rule | Result | Note |
|---|---|---|
| USER-13 | pass | the hooks choice, CAS, move back, staged-only move and the two-window outcome are all made by code |
| USER-4 | pass | repo git only; the test seam keeps the user's git config out |
| D137 | pass | en/vi block |
| D138 / D139 | pass | commit-tree/update-ref; reference-transaction kept |
| D125 | pass | no account stores read |
| TDD / red proofs | pass | mutations listed; grep empty |

Files read (round 1): from 90ee13b, I read the diffs of vr-git-write `lib.rs`, `orch/migrate.rs`, `ai/team_start.rs`, `orch/heavy.rs`, `i18n/en.toml` and `i18n/vi.toml` in full. For `tests/move_dir.rs`, `migrate_tests.rs` and `team_native_tests.rs` I read the test names and checked their gating. `docs/team.md` was skipped: notes only, already checked by no_vr_team. The master merge 6e4aacd was skipped: it was reviewed as P4-2t.

---

# Re-review P4-3 quick pass 1 (b9f82ec)

Verdict: **APPROVED**.

- R1: fixed. `mv_checked` (vr-git-write lib.rs) records `from`'s (dev, ino) before `git mv` and succeeds only when `to` has that identity. Because a rename keeps the inode, a `.vr-team/.vr-team/` child no longer trips the check. The move back runs only when `to/<name>` is the moved directory itself. Any other mismatch is a `Refused` that names both paths and leaves them in place, which is the safe default. Covered by `a_child_named_like_the_folder_moves_with_it`.
- R2: fixed.
  - `WriteError::Missing` is returned only in two cases: the source is NotFound at the start, or `git mv` failed and the source is now gone (so `git mv` changed nothing).
  - `move_now` maps `Missing` and rename ENOENT to `Gone`, and `settle` only acts on `Gone`.
  - A failed move-back is a `Refused`, so it stays a `NotMoved` with its notice (`migrate_says_so_when_the_move_back_fails_too`).
  - The two-window case still ends in `Nothing`. In the tracked case the second window's `ls-files` comes back empty, its rename then fails with ENOENT, and that becomes `Gone`.
- New variant: I found no exhaustive `match` on `WriteError` outside vr-git-write. The two match arms in `tests/write.rs` sit in matches that the developer's workspace `clippy --all-targets` compiled after the change. `migrate.rs` has a catch-all `Err(e)` arm.
- Grep for `|| true` / `&& false` on the added lines of b9f82ec: empty.

## Rule check P4-3 (quick pass 1)
| Rule | Result |
|---|---|
| USER-13 | pass (identity check, Gone/NotMoved decided in code) |
| D125 | pass |
| TDD / red proofs | pass (R1 and R2 mutations in the notes; grep empty) |

Files read: the diff of b9f82ec in `crates/vr-git-write/src/lib.rs` and `crates/vr-ide/src/orch/migrate.rs` in full; the new tests by name (`tests/move_dir.rs`, `orch/migrate_tests.rs`).
