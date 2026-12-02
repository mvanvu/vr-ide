# Review S0 — SSH workspace design (02_plan-ssh-ws.md) at master b6b5432

Verdict: **CHANGES_REQUESTED** (4 B, 7 M, 5 m)

## Blocking

**B1 — Recovery is not routed per place (SEC-R9/R27).** §1 says "keyed by `At` (… recovery)". But recovery is published with one workspace and one prefix for every document: `event_loop.rs:105` and `:120` call `publish_at/write_docs_at(&app.docs, &app.workspace, app.recovery_place())`, `app.rs:1509` returns one prefix per window, and `recovery.rs:46` uses `Entry::in_workspace(d, ws, place)`. `event_loop.rs` is in no row and not in the routing table. Failure: in a mixed window the server buffers are written with the LOCAL workspace and no place prefix. A local and a server `/home/u/p/a.txt`, both modified, get the same recovery name, so on a panic one buffer overwrites the other. Fix: compute the prefix per document from `View.place` (LOCAL → none, SSH → `place_prefix(host, install_id)`) and pass that place's workspace. Add `event_loop.rs` to S4. Tests: `recovery_same_path_two_places_two_files` and `recovery_server_buffer_named_with_place_prefix`.

**B2 — `Document` local I/O bypasses `PlaceFs`; SEC-S1 types do not cover the main write path.** `Document.path` stays a `PathBuf`. `Document::save/open/reload/check_disk` and `DiskVersion::of_path` do local I/O on it. `commands/file.rs:68-82` chooses between a server save and a local `doc.save()` with a runtime branch. Today the fence catches a wrong branch. After S12 nothing does: `place_audit_tests.rs` PATTERNS has no `.save()` / `Document::save`. Failure: any branch on `active_place()` instead of the document's place (for example Save all while a local terminal has focus) writes a server buffer to the local file with the same name. `config_file_changed(&p)` (file.rs:90) also fires for a server path that looks like the local settings path. Fix: only `LocalFs` may call these `Document` disk methods. They take a `LocalPath` newtype that only `At::local()` mints, and a compile_fail doctest proves it. Add `.save()` / `Document::save` to the audit PATTERNS. Sweep step: `save_all_with_focus_on_other_place`.

**B3 — `/ssh` base folder chosen from a server path.** The plan says "commands/ssh.rs unchanged". But `commands/ssh.rs:330-335` `active_base` runs `app.workspace.root_of(active_doc.path)`. After S2 `App.workspace` is LOCAL, so a server document under a path that is also a LOCAL root (the sweep's `L`) makes the local `/ssh` run in the local `L` and resolve relative words there (SEC-S6, AC-S2). Fix: use the active document only when `View.place == LOCAL`; otherwise use the LOCAL primary root or home. Add `commands/ssh.rs` to S9 and add a sweep step.

**B4 — Rows that run in parallel share files with Track T, F1 and M, with no dependency between them.** S8 files overlap:
- P4-2a: `ai/mod.rs:1047` `start_run`, `ai/restore.rs:419`, `ai/switch.rs:1044`, `ai/team_start.rs:295` (`plugin_dir`)
- P4-3: `ai/auto_clear.rs:57` (`.vr-team` text)
- M7b/M8: `ai/mod.rs`
- M8: `ai/tab_menu.rs`
- M6b: `orch/runtime.rs`

S9 overlaps M8/M9 on `commands/team.rs`. S9 overlaps F1 on `place_table.rs`, and S2 overlaps F1 and P4-3 on the i18n toml files. The AC-T11 test from P4-2a is also written against the remote-window mode that S8 deletes. Fix:
- S8 depends on P4-2a, P4-2b, P4-3, M6b and M8, and S8 rewrites the AC-T11 test.
- S9 depends on F1 and M9.
- S2 depends on F1.
- i18n: each row lists its keys and the leader merges them, so no two running rows edit `en/vi.toml`.

## Should fix

**M1 — `place_audit_tests.rs` is a shared file.** `MARKED` holds exact per-file counts (`:157`), and every S2–S9 row that moves a marked line must edit it. Only S13 lists it. Fix: each row edits only its own `MARKED` lines and the leader merges them. Name this in §6.

**M2 — Results and jobs must carry the place they were made in.** "scope = active place" is decided at start, but search rows and preview (`commands/search.rs`), git entries, completion lists and place_jobs callbacks hold `PathBuf`. `ui/search_panel.rs:17` renders against `app.workspace`, and `ui/tabs.rs:136` shows the LOCAL label. Neither file is in any row. Rule: every result or job stores the `At` it was made with and never re-resolves through `active_place()`. Test: search on SSH, focus a local terminal, open a result → the server document opens.

**M3 — Cross-place paste and typed paths are undecided.** `explorer.rs:1677-1730` uses one `fs` for source and destination. With `PlaceFs` a cross-place paste fails part-way with `Unsupported`, and a cut moves only part of the files. Fix: refuse it up front with one notice when the `copied` place ≠ the destination place. A typed path in file.open / save_as goes to the place of its document, or the active place when there is none. Tests for both.

**M4 — Master is unsafe between S10a and S13.** The fence armed in `place.rs:211` goes away with `become_remote` in S10a. The sweep only lands in S13, so neither the fence nor the proof is there in between. Fix: S10a..S13 on one integration branch, or a written "no install and no `/reload` from master until S13 is done". S10a states that the fence is no longer armed.

**M5 — S13 is a finishing row with 4 jobs, and "stragglers" is unbounded.** Split it into S13a (`Root.path` private + named stragglers) and S13b (mixed sweep + audit). List the stragglers in §3: `event_loop.rs`, `commands/ssh.rs`, `ui/tabs.rs`, `ui/search_panel.rs`, `vr-term/src/types.rs:170` (`TermError::Fenced`), `reload_tests.rs:557`, `remote_connect_tests.rs:418`.

**M6 — Tests are not named for each blocker.** SEC-S1/S2/S3/S4/S6 and AC-S1..S5 describe test kinds but name no `file::fn`. Name one per item, for example:
- `remote_guard.rs::mixed_window_sweep`
- `remote_lifecycle_tests::disconnect_one_of_two_hosts_leaves_other`
- `remote_lifecycle_tests::drop_shows_only_in_own_tabs`
- `session_tests::ssh_restored_disconnected_no_spawn`

**M7 — S8 is larger than L** (11 ai files, runtime, 4 test suites). Split it into S8a (mod, picker, remote, restore, switch, ui/ai_view) and S8b (away, auto_clear, limits, tab_menu, board_tab, team_start, runtime). This also eases B4.

## Minor
- **m1** — `control.rs:131`: with the user's own ControlPath vr-ide never sends `-O exit`. SEC-S4 and AC-S3 ("no ssh left") must exempt this case and test only the owned master.
- **m2** — Restore with saved folders that no longer exist on the server: code rule needed (drop them with one notice; none left → picker).
- **m3** — `reopen_login` refuses while `remote_ui.connect` is set (`remote/mod.rs:525`). A place that drops during another connect never gets its login back. Rule needed: retry when the connect ends.
- **m4** — Line refs: `search.rs:600` is `cancel.clone()` (`search_roots` is at :597). `TermTab.remote` is at `terminal.rs:119`. S12 omits `vr-term/src/types.rs`.
- **m5** — Away mode with a place that is not Live: code rule needed (no answers into its sessions until it is Live again).

## Place-confusion checklist
| Path | Status |
|---|---|
| clipboard / explorer paste | gap (M3) |
| drag/drop | no file-drop code in the tree: n/a |
| recent files | covered (app.rs:836/871) |
| go-to-file | covered (app.rs:2168) |
| slash with paths, `~` | covered (slash/completion) |
| AI tool cwd | covered (S8, SEC-S6) |
| git / worktrees | covered per place |
| watchers | covered |
| recovery | gap (B1) |
| `/ssh` base | gap (B3) |

## Rule check S0
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass (gaps) | active place, close, reconnect and migration are decided by code; m2, m3 and m5 still leave choices without a rule |
| AC-S1..S6 traced | pass | every AC has rows (§6 AC column) |
| AC tests named | fail | M6 |
| SEC-R8 kept/replaced | fail | replaced by types, but `Document` I/O is untyped (B2) |
| SEC-R9 | fail | recovery not per place (B1) |
| SEC-R16 | pass | §2 drop: install_id + root check before a held save |
| SEC-R17 | pass | stricter: restore never connects |
| SEC-R24 | pass | per-connect socket folder (control.rs:121); m1 |
| SEC-S1..S9 complete | fail | B1, B2, B3, M2, M3 |
| Rows ≤ L | fail | S8 (M7), S13 (M5) |
| Parallel rows file-disjoint | fail | B4, M1 |
| Code claims at b6b5432 | pass | ~60 refs checked; m4 |
| Tests named per blocker | fail | M6 |

## Re-check round 1 (rev 2)

Verdict: **CHANGES_REQUESTED**. One new blocker (B5) and two new should-fix items (M8, M9). Every earlier finding is fixed.

### Earlier findings
| ID | Status | Evidence in rev 2 |
|---|---|---|
| B1 | fixed | §2 Recovery, one publish per place, `event_loop.rs` in S4, two named tests. m: `recovery_place_of` lives in `app.rs:1509`, which S4 does not own. Have S2 add it. |
| B2 | fixed | `LocalPath` + typed `Document` I/O (S1), `&Path` versions deleted (S13b), PATTERNS extended, sweep step. `Backing::External` (document.rs:100/513) already makes every local disk method return `NotLocal`, so the second guard is real. |
| B3 | fixed | §3 `ssh.rs:330`, S9, `ssh_base_ignores_server_doc` |
| B4 | fixed | S2 after F1, S8a/S8b/S9 after Track T and M rows, i18n merged by the leader. One overlap is left: S14 and P4-4 both edit README with no dependency (add P4-4 → S14). |
| M1–M7 | fixed | §6 merge routes, §1 results carry `At`, `explorer.cross_place`, `team/ssh-ws`, S13a/S13b, named tests, S8a/S8b |
| m1–m5 | fixed | §2 rules; line refs checked (search.rs:597, terminal.rs:119, types.rs:170) |

### New in rev 2
**B5 — "S1–S9 behaviour-neutral on master" is not true for S2 and is not proven.** §6 line 132 and §3 `place.rs:287`.
- Problem: S2 owns `place.rs` and switches `place_allows` to `active_place()`. In S2 the explorer sections (S3) and `TermTab.place` (S5) do not exist yet, so in an old remote window with no document open `active_place()` falls back to `last`, which starts LOCAL. `LocalOnly` commands are then allowed in a remote window (SEC-R8, AC-R17), for example Opening a local folder or AI: Start Team, which starts a local claude. Master is what the user installs and `/reload`s.
- Meanwhile rows S3–S9 rewrite the very `remote_*_tests` that would catch this.
- Fix:
  - Until S10a, `place_allows` keeps `is_remote()` (or `Places` sets `last` to the remote place in `become_remote`).
  - Add to §6: `tests/remote_guard.rs` and `place_tests` stay unchanged and green on master after every row S1–S9, and the rewritten `remote_*_tests` keep their old remote-window cases until S10a.
  - Test: `place_tests::old_remote_window_still_refuses_local_only`.

**M8 — `team/ssh-ws` has no sync rule.** On the prose path the leader merges by hand. `orch/merge.rs:630` merges only into `git.main()`. Master keeps moving while S10a–S13b run (F1, P4-*, M rows on app.rs, terminal.rs, ai/*). Fix: state by rule (USER-13) that the leader merges master into `team/ssh-ws` before S10a and before S13a. S13a's sweep then runs on the synced tip, and the final merge to master happens only when master has not moved since that sync (otherwise sync and run S13a again).

**M9 — Track S now waits on the end of the monitor chain.** S8a waits for M8 and S8b for M6b, S9 waits for M9, and S10a waits for S3–S9. Every Track S row after S9 therefore waits for M6b/M8/M9, which sit behind M7a. If GitHub credentials are missing while the user is away, M7a's QC push step can be held until the user returns (02_plan-p4.md risks). The overlaps are a few lines each, so the rows only need to not run at the same time, not a fixed order. Fix: make S8a↔M8, S8b↔M6b and S9↔M9 exclusion pairs ("not concurrently; whichever starts later rebases"), and write the critical path.

m6 — S13b says "compile fixes inside files already owned". Name them: vr-core document.rs/testutil.rs/watch.rs, vr-fs place.rs and tests/place.rs, vr-ide app_workspace.rs, commands/file.rs, recovery.rs, workspace.rs and their tests, ai/changes_tests.rs, explorer_tests.rs (about 170 call sites).

### Rule check S0 (changed rows)
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | fail | m2, m3 and m5 now have code rules. M8: the sync of `team/ssh-ws` is not given to a rule. |
| AC tests named | pass | §5, §6 |
| SEC-R8 kept/replaced | fail | B5 (on master between S2 and S10a) |
| SEC-R9 | pass | B1 fixed |
| SEC-S1..S9 complete | pass | B1–B3, M2, M3 covered |
| Rows ≤ L | pass | S8a/S8b, S13a/S13b |
| Parallel rows file-disjoint | pass | m: README between P4-4 and S14 |
| Tests named per blocker | pass | §5 |

## Re-check round 2 (rev 2.1, §6 Merge routes + rows S8a/S8b/S9/S14)

Verdict: **APPROVED**. Two minor items are left; the leader can fix them in the plan without another review round.

| ID | Status | Evidence |
|---|---|---|
| B5 | fixed | `place_allows` stays on `is_remote()` until S10a; `become_remote` sets `places.last`; `remote_guard.rs` and `place_tests` stay unchanged and green after each S1–S9 row; new test `old_remote_window_still_refuses_local_only`; S10a switches `place_allows` to `active_place()` |
| M8 | fixed | Sync rule: merge master in before S10a and before S13a; merge to master only when master has not moved since the sync, otherwise sync again and rerun S13a |
| M9 | fixed | S8a∥M8, S8b∥M6b, S9∥M9 are now exclusion pairs, not dependencies; critical path written |
| README | fixed | S14 depends on P4-4 |
| `recovery_place_of` | fixed | moved to S2 |
| m6 | fixed | The S13a developer writes the S13b file list, and S13b's brief carries it |

Minor:
- **m7** — When S10a deletes `become_remote`, the old remote-window cases kept in `place_tests.rs` and the rewritten `remote_{explorer,file,terminal,git,search,ai}_tests` stop compiling. None of those files is in S10a's Files. Add them to S10a, which deletes those cases together with the new `old_remote_window_still_refuses_local_only`.
- **m8** — The Waves line still says "S8a → S8b once their Track T and M dependencies merged". Change it to the exclusion-pair wording.

### Rule check S0 (changed rows)
| Rule | Result | Evidence |
|---|---|---|
| USER-13 | pass | the sync and exclusion pairs are fixed rules the leader applies |
| SEC-R8 kept/replaced | pass | B5 fixed; master keeps the `is_remote()` guard until the merge |
| Parallel rows file-disjoint | pass | exclusion pairs; README ordered; m7 |
