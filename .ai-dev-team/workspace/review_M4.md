# Review M4 (phase 3 + phase-4 retarget) — CHANGES_REQUESTED

Scope: `git -C .claude/worktrees/m4 diff master...HEAD` (1f1e8fc, 57917e6, merge cb03c36, 068b433). Worktree clean at review time.

## Findings

1. [major / security medium] crates/vr-ide/src/orch/mon_validate.rs:909-917 — CWE-200 secret and MON-6 checks run on each `new` fragment, never on the text that lands
   Data path: model report → `edits[i].new` (each checked alone) → `post` (fragments joined with base text, :952-959) → D1 commit pushed to the plugin repo on GitHub.
   Exploit: base line `Read the board.`; edit 1 `old "Read the "` → `new "acme"`, edit 2 `old "board."` → `new "-shop."` (adjacent spans are allowed, :949 only refuses `end > start`). Neither fragment holds `acme-shop`, the post text does → MON-6 passes. Same with `password` + `= hunter2…`, or `ghp_` + 10 chars + 10 chars (each body below the 20-char minimum of `prefixed_tokens`). The model, not code, decides whether a run identifier or a secret reaches a public repo; only the user's eyes on the diff stop it.
   Fix: after `post` is built per target, take the post lines that hold any `new` byte (map each span to post coordinates, widen to whole lines, merge touching ranges) and run `has_secret` and the identifier match on that joined text; refuse with `Reject::Secret("edit N new (joined)")` / `Reject::Identifier`. Keep the per-field checks for the commit message, rationale and CHANGES fields. Tests: the two adjacent-edit cases above → refused.

2. [minor] mon_validate.rs:237-254 — `TreeBase::load` does not check the mode itself
   It relies on `TreeReader::tree` refusing symlinks and submodules (true for `PluginRepo::tree`, vr-git-write plugin.rs:842-848). DM4-2 says M7a adds a second `TreeReader` for the work clone; if that one lists `120000`, `0o120000 & 0o111 == 0` makes a symlink a non-executable Text target. Fix: in `load`, refuse the base when `e.mode` is not `0o100644`/`0o100755` (one test with a fake 120000 entry).

3. [minor / low] crates/vr-ide/src/ai/plugin_src.rs:471 — `PluginSource::reader()` is public and hands out the full `PluginRepo`
   It is still the checked reader (same `repo_with` folder/owner/source checks as `snapshot_for`), but the returned value also carries `plugin_fetch`, `plugin_advance`, `release_unpinned` and ref updates, which any crate code can now call without `src_lock`, the fetch interval or the notices (the M4 test itself calls `reader().plugin_fetch()` / `plugin_advance`). Fix: `pub(crate)` and a narrow read-only method on `PluginSource` (e.g. `read_commit(commit, targets) -> TreeBase` doing the on-branch check), or a newtype exposing only `on_branch`/`tree`/`blobs`; tests move/advance through a `#[cfg(test)]` helper.

4. [minor] mon_validate.rs:277 — `d2_base` accepts any commit on the accepted history (head ancestors and kept tips), not only the run's pin
   An unreachable or fetched-not-taken commit is refused (tested :2409). Binding to the run's pin is left to the caller (M9). Fix: take the run record's pin type (or read the pin inside) instead of a bare `&Oid`, or state the contract on M9's row.

## Answers to the brief
1. Destination: code-chosen (`ctx.destination` overwrites the model field, :993); `check_approval` checks `approval.destination == stored.destination` and re-validates with the approved destination (:1154); hash covers destination + blobs. A wrong base passed for a destination yields stale or identical text (blob binding). OK.
2. `TreeBase::load`: oids/modes from ls-tree, every blob re-hashed (SHA-256 when the oid is 64 hex) — OK; symlink/submodule refused by `PluginRepo::tree` only (finding 2); traversal refused by `check_target` and by tree_entry; a target outside `skills/**`/`agents/**` Markdown is classed Code, not refused — this follows SEC-M6 ("outside the allowlist ... is classed code") and P4's Code path writes nothing to the plugin.
3. See finding 4; unreachable commits refused.
4. One check via `mon_digest::has_secret` (strips unsafe chars first); Cf/bidi/Cc refusal on every agent field incl. `old`; `\r` cannot come from the model; shell expansion and frontmatter checks run on the post text, so joins and nested fences are caught; sizes capped (4/16 KiB new, 4 MiB base). Gap: finding 1.
5. Checked reader, but over-wide (finding 3).
6. No stale `EmbeddedBase`, `TEAM_ROOT`, `CodeReason::MonitorAgent`, `team::content`, `default_destination(is_source)` caller in crates/.
7. Grep for `|| true` / `&& false` in added lines: empty. Every mutation point from the notes (default, destination overwrite, hash check, exec bit, SHA-256 branch, on-branch, approval destination) is in its correct form at HEAD; worktree clean — no live mutation remains.
8. USER-13: met except finding 1 (a refusal left to the user's reading of the diff).

## Rule check M4
| Rule | Status | Evidence |
|---|---|---|
| USER-13 | fail | finding 1; destination, class, blobs otherwise code-decided |
| D125 | pass | notes: target-m4 kept, no store read; nothing in diff touches stores |
| BASE-3 | pass | two mutation rounds recorded; mutation points verified at HEAD |
| BASE-9 | fail | finding 1 (secret check bypass) |
| BASE-16 | pass | reuses PluginRepo tree/blobs/on_branch, mon_digest::has_secret |
| SEC-M3 | pass | check_target, exact-once old, caps, chars |
| SEC-M4 | pass | approval binds hash/destination/blobs; stale test on real git |
| SEC-M6 | pass | outside allowlist / exec → Code |
| SEC-M13 | fail | finding 1 |
| SEC-M15 | pass | post-text `!`` / fence / frontmatter checks |
| AC-M7 / AC-M9 / AC-M12 | pass | tests in mon_validate |

## Files read
- crates/vr-ide/src/orch/mon_validate.rs — read (implementation fully; tests 2140-2515 and helpers)
- crates/vr-ide/src/ai/plugin_src.rs — read (diff + `reader`/`repo_with`/`snapshot_for`)
- crates/vr-ide/src/orch/mon_model.rs — read (diff)
- Followed: vr-git-write plugin.rs (`tree`, `tree_entry`, `blobs`, `on_branch`), validate.rs (`Oid`), mon_digest.rs (`has_secret`, `prefixed_tokens`)

---

# Re-review M4 fix round 1 (5f1ecd9) — CHANGES_REQUESTED

Scope: `git show 5f1ecd9` (plugin_src.rs, mon_validate.rs). Earlier findings 1-3 are fixed; finding 4 moved to M9 (leader).

## Earlier findings
1. Fixed. `landed_lines` (mon_validate.rs:761-780) plus the joined check (:1008-1017). Edge cases traced:
   - edit at file start: `rposition` finds no newline, so start = 0;
   - edit at file end, and an empty `new` at EOF: `b[last..]` has no newline, so end = len;
   - empty `new`: the zero-width range takes the line it joined;
   - multi-line `new`: first byte's line start to last byte's line end;
   - `new` ending in `\n`: stops before it, and the next edit's line merges when it is consecutive;
   - overlapping or same-line widened spans: they come in sorted order and merge through `start <= prev.end + 1`.
   No slice can go out of bounds. The tests cover identifier, `password =` and split `ghp_` joins, plus a clean adjacent pair.
2. Fixed. `TreeBase::load` (:236-246) refuses a target with any mode other than 100644 or 100755 before any blob is read; tested with 120000 and 160000.
3. Fixed. `PluginReader` (plugin_src.rs:308-329) is `pub(crate)`, has a private field and exposes only `on_branch`, `tree` and `blobs`. `reader()` is `pub(crate)`. `repo_for_test` is `#[cfg(test)]`. Outside tests, the only crate caller of `reader()` is `d2_base`.

DM4-8 (over-refusal when a base line on an edited line already matches a secret pattern or an identifier) is accepted: the refusal is safe, the reason is shown, and the model can rewrite the line. DM4-9 and DM4-10 are accepted.

## New findings
5. [major] mon_validate.rs:2942-2987 — the adopted test `real_git_tree_rules_for_d2` can pass for the wrong reason.
   Scenario:
   - The branch moves are swallowed: `r.plugin_advance(&pinned, &next).ok()` (:2968), `let _ = r.plugin_advance(&next, &gl)` (:2982), and `let _ = …plugin_fetch()` (:2954, :2981).
   - If an advance fails, `next` or `gl` is not on the accepted history. `d2_base` then errors on the on-branch check, and `assert!(e.is_err())` passes even if `PluginRepo::tree` stopped refusing symlinks or submodules.
   - The side-branch case only checks `unwrap_err()` and never says why it failed.
   Fix:
   - `.unwrap()` every fetch and advance.
   - Assert the error text: `symbolic link` for the symlink commit, `submodule` for the gitlink commit, and `accepted ai-dev-team history` or `not a commit` for the side commit.
   - Remove the `eprintln!` lines (:2956, :2967, :2970, :2984) and `let _ = sym;` (:2963).
6. [major] mon_validate.rs:3018 — `real_git_tampered_blob_is_refused` asserts nothing specific.
   Scenario: `assert!(e.0.contains("hash") || e.0.contains("oid") || !e.0.is_empty())` is true for any error, so it works like the `|| true` pattern the brief bans. If `replace` stopped taking effect, or `d2_base` failed for an unrelated reason, the test still passes. It does not prove the re-hash on real git.
   Fix: assert `e.0.contains("do not hash")` and remove the `eprintln!` (:3016). Optionally assert that `d2_base` succeeds before the replace ref and fails after it, which is already half done with `good`.

The other 5 adopted tests are sound:
- `model_destination_is_overwritten…`
- `one_changed_byte_after_approval_is_refused`
- `bad_targets_are_refused_or_never_text`
- `monitor_agent_is_an_ordinary_allowed_target`
- `secrets_format_chars_crlf…`

## Grep
`git show HEAD | grep -E '^\+' | grep -E '\|\| true|&& false'`: empty. The finding 6 assertion is the same kind of tautology written another way.

## Rule check M4 (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| USER-13 | pass | joined refusal decided by code |
| SEC-M13 | pass | `has_secret` on joined lines; test `fragments_that_join…` |
| BASE-9 | pass | mode refused in `load`; read-only `PluginReader` |
| SEC-M3 / SEC-M6 | pass | 120000/160000 refused (FakeTree test); real-git proof weak (finding 5) |
| BASE-3 | fail | two adopted tests are not real red proofs (findings 5, 6); own tests red by mutation, 3 rounds |
| BASE-46 | fail | adopted QC tests kept with vacuous asserts and debug output |
| D125 | pass | notes; no store read |

## Files read
- crates/vr-ide/src/ai/plugin_src.rs: read (diff)
- crates/vr-ide/src/orch/mon_validate.rs: read (diff, including all 9 new tests)
- Followed: vr-git-write plugin.rs `plugin_fetch` / `plugin_advance` (they make no tree check, so the swallowed results decide what the test proves)

---

# Re-review M4 quick pass (986f282) — APPROVED

Scope: `git show 986f282` (mon_validate.rs tests only).

- Finding 5: fixed. `real_git_tree_rules_for_d2` unwraps every fetch and advance. Each refusal asserts its own reason:
  - side-branch commit: "accepted ai-dev-team history" / "not a commit";
  - symlink commit: "symbolic link", from `tree_entry` through `d2_base`, which only gets there after the on-branch check passed;
  - gitlink commit: "submodule".
  The `eprintln!` lines and `let _ = sym` are gone; nothing like them is left anywhere in the file.
- Finding 6: fixed. `real_git_tampered_blob_is_refused` asserts `contains("do not hash")`, which is only the re-hash refusal in `TreeBase::load`.
- Red proofs (notes, Quick pass): each mutation fails the test that targets it.
  - Round A: symlink refusal plus re-hash off → 0/2 pass.
  - Round B: submodule refusal off → 1/2 pass.
  After the rounds, vr-git-write shows no diff against master and the worktree is clean.
- Grep `|| true` / `&& false` on added lines: empty.

## Rule check M4 (quick pass)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | rounds A/B red at the changed asserts; `cmp` clean; no product diff |
| BASE-46 | pass | adopted tests now assert exact refusals |
| SEC-M3 / SEC-M6 | pass | real-git symlink and submodule refusals proven |
| SEC-M4 | pass | real-git re-hash refusal proven |

## Files read
- crates/vr-ide/src/orch/mon_validate.rs: read (diff)
