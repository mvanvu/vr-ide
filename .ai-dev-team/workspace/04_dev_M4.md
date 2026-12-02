# M4 — Proposal and finding validation and diff (developer notes)

Worktree: .claude/worktrees/m4 (branch team/m4). Target dir: target-m4 (inside the worktree, cleaned at the end).

## Progress
- 2026-11-30 08:24 read: plan-p3 rev 5 (M4 row, Architecture mon_validate, AC-M6/M7/M9/M11/M12), threat model SEC-M3/M4/M6/M8/M13/M14/M15, D114, USER-13, BASE §3 incl. BASE-55, M1's mon_model.rs / mon_store.rs, ai/team.rs (embedded copy API).
- 08:29 tests first: mon_validate.rs API with `todo!()` bodies + 19 tests inside the file (row lists one file). Red run queued on run-heavy (both slots busy with m2/m3).
- Note: the first red attempt ran from the main repo cwd (would have built master); stopped while it still waited for a slot, nothing was built (no `target-m4` in the main repo). Runs now use `--manifest-path .claude/worktrees/m4/Cargo.toml` and an absolute `CARGO_TARGET_DIR=.claude/worktrees/m4/target-m4`.
- red: `cargo test -p vr-ide --lib -- orch::mon_validate` → `test result: FAILED. 0 passed; 21 failed` (every failure a `todo!()` panic).
- 08:4x code: full mon_validate implementation (findings, routing, duplicates, secret set, proposal validation + classification, hash, UserApproval + check_approval, SHA-1 blob oid, diff, override text). Green run started.
- green: `-- orch::mon_validate` → `test result: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 2159 filtered out`.
- fmt: `cargo fmt --check` showed diffs only in mon_validate.rs; `rustfmt --edition 2024` on that file only (BASE-38); recheck clean (no output, exit 0). Clippy started.
- clippy round 1: 3× `clippy::chunks_exact_to_as_chunks` in the SHA-1 helper → switched to `as_chunks::<N>()`. Round 2: `cargo clippy -p vr-ide --all-targets -- -D warnings` → `Finished dev profile … in 55.04s`, exit 0.
- full lib run started (includes place_audit).
- lib: `cargo test -p vr-ide --lib` → `test result: FAILED. 2166 passed; 1 failed; 13 ignored`. The failure is `remote_lifecycle_tests::remote_lifecycle_retry_after_the_tries_ran_out_runs_one_more_cycle` (line 960: the notice list holds "connection to bob@h lost: reconnecting…" but not the "could not reconnect after 10 tries" notice). Not mine (BASE-10): M4 changes only orch/mon_validate.rs, and nothing in remote_lifecycle references it. Failed again when run alone, so it is not load timing; reported to the leader, not chased.
- place_audit: `-- place_audit` → all 19 place_audit tests ok (same run as above).
- remote_guard: `cargo test -p vr-ide --test remote_guard` → `test result: ok. 11 passed; 0 failed` (184.80s).
- 09:23 cleanup: `cargo clean --target-dir .claude/worktrees/m4/target-m4` → `Removed 9049 files, 6.0GiB total` (the two scratch copies m4-head.rs / m4-tests.rs used to put the code above the tests lived in that folder and went with it). `git status --short` in the worktree: only ` M crates/vr-ide/src/orch/mon_validate.rs`.

## Fix round 1 (review CHANGES_REQUESTED, items 2 and 3 now; item 1 after M3 lands)
- 09:3x tests added: `format_characters_are_refused` (BOM before `---` on a target without frontmatter; Cf set incl. zero-width), `frontmatter_joined_from_base_and_new_is_code` (base `X-\n…`, old `X`, new `--`; LF and CRLF), `long_and_indented_bang_fences_are_code` (4 backticks, indented, tab + tilde, list-indented), `crlf_bases_are_classified_like_lf_ones` (body edit Text, frontmatter overlap, `!``, safety line text without `\r`). Red run started.
- first red attempt exited 75 (run-heavy waited 1800s for a slot held by m3 and rl-1); retried.
- red: `-- orch::mon_validate` → `test result: FAILED. 22 passed; 3 failed`. `format_characters_are_refused`: the BOM+`---` proposal was accepted as Text (the gap). `crlf_bases…`: safety text `"Never push.\r"`. `long_and_indented…`: my tab-indented case hit the existing Cc refusal (tab is a control character), so it was changed to two-space indentation (test fix, not a code change). `frontmatter_joined…` passed red: the joined case was already caught by the frontmatter-bytes check, and this test is coverage.
- code: `bad_char` now refuses every Cf character (`is_format_char`, a Unicode 16 Cf table: soft hyphen, Arabic number signs, ALM, Mongolian vowel separator, ZW space/ZWNJ/ZWJ/LRM/RLM, bidi embeddings and isolates, word joiner and invisible operators, BOM, interlinear annotations, Egyptian/shorthand/musical format controls, tags) as well as Cc other than `\n`. It applies to every agent-written field (new, old, commit message, rationale, CHANGES row, ids). Safety line text drops a trailing `\r`. rustfmt on the file only. Green run started.
- green: `-- orch::mon_validate` → `test result: ok. 25 passed; 0 failed; 2159 filtered out`. `cargo fmt --check` clean. `cargo clippy -p vr-ide --all-targets -- -D warnings` exit 0.
- `target-m4` is kept for the item 1 round (M3's secret set after the master merge) and will be cleaned at the end of that round.
- item 1 (after M3 + master were merged into team/m4): `secret_pattern` and its tables/helpers are removed. The private `has_secret` calls `mon_digest::has_secret`, and that is now the only secret check (SEC-M13). `Reject::Secret(field)` names the field only ("… holds a secret (digest redaction set)"). `boundary_before` and `occurrences` stay for the effect lexicon. The M4 hit and clean tests now run against M3's set. Per the M3 review, a name ending in "key" counts as secret; that over-match is accepted and no second check was added. Test run started (`-- orch::mon_validate orch::mon_digest`).
- first run: `42 passed; 1 failed`. In `secret_patterns_are_found`, M3's set flags "Redact `password=` values." (any value after a secret name counts), and also "the Authorization: header"; its marker is the lower-case `[redacted]`. The test's clean list was adjusted to M3's semantics: these two over-matches are now asserted as hits (accepted and counted), and the marker case uses `[redacted]`. All the original hit cases pass unchanged.
- green: `-- orch::mon_validate orch::mon_digest` → `test result: ok. 43 passed; 0 failed; 2216 filtered out`. `cargo fmt --check` clean. `cargo clippy -p vr-ide --all-targets -- -D warnings` exit 0.
- cleanup: `cargo clean --target-dir .claude/worktrees/m4/target-m4` → `Removed 8561 files, 4.0GiB total`. `git status --short`: only ` M crates/vr-ide/src/orch/mon_validate.rs`.

## Phase 4 resume (P4 rules: D1 always, D2 on the user's override; D1/D2 bases from git; allowlist `skills/**`, `agents/**` of ai-dev-team)

### Progress
- 2026-12-01 read: these notes, plan-p4 (Track T monitor, row M4), plan-p3 (M4 row, AC-M7/M9/M12), decisions D118–D140, 04_dev_P4-1/P4-2b/P4-3, `assets/monitor/monitor.md`, `ai/plugin_src.rs`, vr-git-write `plugin.rs` (`PluginRepo::tree`/`blobs`, `TreeEntry`, `Oid`). No `review_M4*.md` exists for the phase-3 row (the files of that name in git history are earlier runs' M4); the open items are the fix-round-1 list above, all three already done in 57917e6 — re-checked after the master merge, nothing else open.
- disk 36 GB free (floor 20).
- merge: `git merge master` (as written in the brief, without `--no-commit`) had no conflict and git concluded it itself: merge commit `cb03c36 Merge branch 'master' into team/m4`. Not rewound (no reset on the branch); the leader may squash. Every later change is unstaged.
- code + tests (one pass, red by mutation afterwards): `TEAM_ROOT`, `EmbeddedBase` (`ai::team::content()` is gone on master) and `CodeReason::MonitorAgent` removed; `TreeReader` (impl for vr-git-write `PluginRepo`), `TreeBase::load` (oids + modes from `ls-tree`, every blob re-hashed against its oid, SHA-1 or SHA-256 by oid length), `d2_base(&PluginSource, pinned, targets)` (on-branch check like `snapshot_for`); `default_destination()` → always `Repo` (D1); `ProposalContext.destination` (code-chosen) overwrites the model's field; `check_approval` re-validates with the approved destination. `ai/plugin_src.rs`: `PluginSource::reader()` made public (one wrapper around the existing private checked reader) so `d2_base` reads the verified clone.
- tests changed/added: `the_default_destination_is_always_the_work_clone`, `code_sets_the_destination_and_the_models_value_is_ignored`, `the_allowlist_is_skills_and_agents_markdown_of_the_plugin` (replaces `the_monitor_agent_is_code`), `a_tree_base_takes_oids_and_modes_from_git`, `a_blob_that_does_not_hash_to_its_oid_refuses_the_base`, `d2_reads_the_runs_pinned_commit_and_a_changed_target_is_stale` (real git: origin + PluginSource clone + plugin_fetch/plugin_advance; replaces the embedded-copy test), SHA-256 case in `git_blob_oids_match_git` (oid from `git hash-object` in a `--object-format=sha256` repo). First run started (`-- orch::mon_`).
- green: `-- orch::mon_` → `test result: ok. 128 passed; 0 failed; … 2374 filtered out` (28 in mon_validate).
- red by mutation, round 1 (copy saved to the scratchpad, 7 mutations in the file: default → Override; `proposal.destination = ctx.destination` dropped; `agents/monitor.md` taken out of the allowlist; hash check off; executable always false; SHA-256 branch never taken; on-branch check off): `-- orch::mon_validate` → `test result: FAILED. 20 passed; 8 failed` — the 8 new or changed tests, at the asserts for those checks (executable, not hashing, destination, sha256 oid, default, allowlist, hash-with-destination, unwrap_err of the fetched-not-taken commit). `cp` back, `cmp` clean.
- red round 2 (check_approval re-validates with `ctx.destination` instead of the approved one): `FAILED. 26 passed; 2 failed` (`code_sets_the_destination…` :2161 approve unwrap, `d2_reads…` :2390 approve is_ok). `cp` back, `cmp` clean.
- fmt `--check`: two diffs in my lines, fixed by hand with Edit; recheck: no output, exit 0.
- clippy: `cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile … in 1m 00s`, exit 0 (after the last code edit).
- lib: `cargo test -p vr-ide --lib` → `test result: FAILED. 2488 passed; 1 failed; 13 ignored`: `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone` (ai_tests.rs:84). Not in this diff (ai/switch tests; the leader's 04:18 log lists it as passing alone). Rerun alone with the related set: `-- ai_switch_tests::a_late_switch_answer orch::mon_ monitor` → `test result: ok. 157 passed; 0 failed` (that test ok; every orch::mon_* and monitor test ok).
- `--test remote_guard --test no_vr_team` → no_vr_team `ok. 2 passed`; remote_guard `ok. 14 passed; 0 failed` (158.74 s). no_vr_team matters here: the phase-3 `TEAM_ROOT = "assets/team/<old name>"` constant would have failed it after the merge; it is gone.
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty.
- `target-m4` kept (D125: until merged); disk 37 GB free. `git status --short`: ` M crates/vr-ide/src/ai/plugin_src.rs`, ` M crates/vr-ide/src/orch/mon_validate.rs` (diff --stat 483+/77−). Nothing running.

### Decisions (user away; recorded here)
- DM4-1 Destination in `ProposalContext` (code-chosen), not in the model's report: `validate_proposal` overwrites `proposal.destination`; `check_approval` re-validates with the destination the user approved. The report schema in `assets/monitor/monitor.md` already has no destination field.
- DM4-2 One base type for D1 and D2 (`TreeBase` over a `TreeReader`); D2 is `d2_base(&PluginSource, pinned, targets)`. The D1 reader (non-bare work clone, its fetch with the P4-1 verb, dirty/branch refusal, push) is M7a's: vr-git-write's `PluginRepo::open` takes bare clones only and the work clone needs its own verbs. M7a implements `TreeReader` for it and calls `TreeBase::load(&work, &origin_tip, targets)` before validate and again before apply.
- DM4-3 `PluginSource::reader()` made public (plugin_src.rs, +7 lines, a wrapper of the existing checked reader): D2 must read through the same folder/owner/source checks as snapshots. No other change in P4-1's file.
- DM4-4 Every base blob is re-hashed against the oid git lists (SHA-1 or SHA-256 by oid length): `cat-file --batch` does not re-hash (P4-1 round 1 finding), and the approval binds those oids.
- DM4-5 `agents/monitor.md` rule dropped (plan-p4: not in the plugin; the monitor prompt is embedded). Such a file is now an ordinary agent file under the allowlist.
- DM4-6 No i18n keys: M4 shows nothing itself. `Reject`, `ApprovalError` and `BaseError` are detail strings, like `PluginNotice` reasons; M8/M9 wrap them in their own en/vi keys (D137 applies there).
- Not changed (out of the file set, for M7a/M8): `mon_model::Destination::Repo` doc still says "a merge into the vr-ide checkout's master"; it should read "D1: the ai-dev-team work clone (commit, gate, push)".

### API for later rows (P4)
- `default_destination() -> Destination` (always `Repo`). `ProposalContext { destination, identifiers, rules_findings }` (Copy).
- `trait TreeReader { tree(&Oid), blobs(&[Oid], max) }`, impl for `vr_git_write::PluginRepo`; `TreeBase::load(&dyn TreeReader, &Oid, &[String]) -> Result<TreeBase, BaseError>`, `TreeBase::commit()`, `impl BaseSource for TreeBase`; `d2_base(&PluginSource, &Oid, &[String])` (blocking: off the UI thread); `BASE_MAX_BYTES` 4 MiB.
- Removed: `TEAM_ROOT`, `EmbeddedBase`, `CodeReason::MonitorAgent`, `default_destination(is_source)`.

### Rule compliance (phase 4 resume)
| ID | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | destination chosen by `default_destination()` / the dialog's pick through `ProposalContext`, model field overwritten (`code_sets_the_destination_and_the_models_value_is_ignored`, red round 1+2); base commit, blob oids, modes and allowlist decided by code (`a_tree_base_takes…`, `the_allowlist_is…`) |
| D118-5 / D119-4 | pass | D1 always, D2 only on the user's override; D1/D2 bases from git commits (`TreeBase`, `d2_base`) |
| D125 | pass | target-m4 kept until merge; no read or listing of the accounts store, ~/.claude or ~/.ssh (run-heavy.sh only executed; the merge's persisted output under the accounts folder was not opened) |
| D137 | n-a | no user-facing text added (DM4-6) |
| BASE-3 | pass | red by mutation, two rounds, each `cmp` clean |
| BASE-4 | pass | outputs quoted above |
| BASE-5 | pass | every cargo test/clippy through run-heavy.sh; fmt --check direct (light) |
| BASE-8 | pass | no new dependency (sha2, vr-git-write, tempfile already in vr-ide) |
| BASE-9 | pass | blob re-hash, on-branch check for D2, target paths only matched against git's listing (never joined to a filesystem path) |
| BASE-10 | pass | related set + lib once + remote_guard + no_vr_team; one unrelated lib failure reported, passes alone |
| BASE-11 / BASE-24 | pass | no stash/checkout/reset, no index command; merge commit made by `git merge` itself (noted) |
| BASE-14 | pass | heavy runs as background tasks, no wait loops |
| BASE-16 | pass | reused `PluginRepo::tree/blobs/on_branch`, `PluginSource` checked reader, `Fetched` |
| BASE-19 | pass | progress lines per step |
| BASE-25 | pass | fmt --check clean, clippy -D warnings exit 0 after the last edit |
| BASE-38 | pass | no `cargo fmt` write; formatting fixed by hand |
| SEC-M3 / SEC-M6 | pass | allowlist `skills/**`, `agents/**` Markdown; executable from the git mode → code |
| SEC-M4 | pass | approval binds git blob oids of the destination base; changed target on the next pinned commit → stale (`d2_reads…`) |
| SEC-M13 / Cf refusal | pass | unchanged: one secret check via `mon_digest::has_secret`, Cf/bidi refused (fix round 1 tests green) |
| AC-M7 / AC-M9 / AC-M12 (P4 wording) | pass | tests above |

n-a: BASE-7 (leader commits), BASE-15/18 (nothing stopped, no sub-agents), BASE-17 (no install), BASE-12/13/20–23/26–37/39–53 (no outside system, schema, removal of user data, UI or experiment). COST: no paid or network call (tests use local repos).

## Fix round 1 (phase 4 review, review_M4.md; the section above is the phase-3 fix round 1)

### Progress
- 2026-12-01 read review_M4.md (4 findings), these notes; disk 30 GB free. Finding 4 (d2_base takes the run's pin) moved to M9 by the leader: not changed here.
- code + tests: (1) `validate_proposal` records the post range of each edit's `new` and checks the joined lines (`landed_lines`: widened to whole lines, touching/consecutive lines merged, an empty `new` takes the line it joined) with the MON-6 identifier match and `has_secret`; refusal `Reject::Secret("edit N new (joined)")` / `Reject::Identifier`. (2) `TreeBase::load` refuses a target whose mode is not 100644/100755 before reading blobs. (3) `PluginSource::reader()` is `pub(crate)` and returns `PluginReader` (newtype: `on_branch`, `tree`, `blobs` only); `#[cfg(test)] repo_for_test()` gives tests the full clone for fetch/advance. Tests: `fragments_that_join_into_an_identifier_or_a_secret_are_refused`, `a_target_that_is_not_a_regular_file_refuses_the_base_whatever_the_reader_lists`.
- leader addition: QC's 7 tests adopted as `mod rules_end_to_end` inside `mod tests` (no `#[ignore]`, no `qc_` names; their `reader().plugin_fetch/plugin_advance` calls now go through `repo_for_test()`, the only change besides formatting). `rustfmt --edition 2024` on mon_validate.rs only (decision DM4-7: the workspace edition is 2024; a 2021 run would format differently from `cargo fmt --check`).
- slip: one inspection command used a `;` chain (two greps), against the brief's command rule; read-only, no effect. Not repeated.
- green: `-- orch::mon_ monitor ai::plugin_src` → `test result: ok. 189 passed; 0 failed; 0 ignored; … 2322 filtered out` (9 new: 7 adopted + 2 mine).
- red by mutation (copy at scratchpad `mon_validate.fix1.rs`; each round `cp` back, `cmp` clean):
  - round 1, joined loop off (`.take(0)`) + mode check off (`e.mode == 1`): `-- orch::mon_validate` → `FAILED. 35 passed; 2 failed` (`fragments_that_join…` :2393 identifier assert; `a_target_that_is_not_a_regular_file…` :2367 unwrap_err).
  - round 2, joined secret check only off (`has_secret(text) && n == 0`): `FAILED. 36 passed; 1 failed` (`fragments_that_join…` :2397, `password = hunter2secret` accepted; the identifier assert before it passed).
  - round 3, finding 3: a test calls `fx.src.reader().unwrap().plugin_fetch()` and `.release_unpinned(&[])`: `cargo test --no-run` → `error[E0599]: no method named plugin_fetch found for struct PluginReader` and the same for `release_unpinned`.
- fmt `--all --check`: one diff in `PluginReader::blobs` signature, fixed by hand with Edit; recheck no output, exit 0.
- clippy round 1: `clippy::type_complexity` in the adopted `one_changed_byte_after_approval_is_refused` (`Vec<(&str, Box<dyn Fn(&mut Proposal)>)>`) → local `type Mutation`. fmt recheck clean; clippy `--workspace --all-targets -- -D warnings` → `Finished dev profile … in 18.39s`, exit 0 (after the last edit).
- lib: `cargo test -p vr-ide --lib` → `FAILED. 2497 passed; 1 failed; 13 ignored`: `ai_away_tests::two_windows_share_the_count_and_never_undo_a_toggle` (ai_away_tests.rs:678). Rerun with the related set → the same test fails again (`left: Some((true, 1)) right: Some((true, 3))`, :675), the other 189 ok. Not mine (BASE-10): away mode state file; `ai/away.rs`, `ai_away_tests.rs`, `app_tests.rs` do not reference `plugin_src`, `mon_validate` or `PluginReader`. Reported to the leader, not chased.
- `--test remote_guard` → `ok. 14 passed; 0 failed` (148.52 s).
- `git diff -U0 | grep -nE '\|\| true|&& false'` → empty. `git status --short`: ` M crates/vr-ide/src/ai/plugin_src.rs`, ` M crates/vr-ide/src/orch/mon_validate.rs`. target-m4 kept (D125). Disk 31 GB free. Nothing running.

### Quick pass (review findings 5 and 6; round committed by the leader as 5f1ecd9)
- `real_git_tree_rules_for_d2`: every fetch/advance `.unwrap()`ed (no `.ok()` / `let _ =`); the side-branch commit asserts "accepted ai-dev-team history" or "not a commit", the symlink commit "symbolic link", the gitlink commit "submodule"; `eprintln!` lines and `let _ = sym;` removed. `real_git_tampered_blob_is_refused`: asserts `e.0.contains("do not hash")` only; `eprintln!` removed.
- green: `-- orch::mon_ monitor ai::plugin_src` → `test result: ok. 189 passed; 0 failed`.
- red by mutation of the product (copies at scratchpad `mon_validate.fix2.rs`, `plugin.fix2.rs`; each round `cp` back, `cmp` clean for both files):
  - A: vr-git-write `tree_entry` accepts `120000` (symlink refusal off) and `TreeBase::load` re-hash off (`… && bytes.is_empty()`): `-- …rules_end_to_end::real_git` → `FAILED. 0 passed; 2 failed` (tree rules :2970 unwrap_err on Ok for the symlink commit; tampered :3014 unwrap_err on Ok holding "Push freely.").
  - B: `tree_entry` accepts `160000` (submodule refusal off): `FAILED. 1 passed; 1 failed` (tree rules :2983 unwrap_err on Ok for the gitlink commit; tampered ok).
- fmt `--all --check` no output; clippy `--workspace --all-targets -- -D warnings` → `Finished … in 8.03s`, exit 0 (after the last edit); related set after it → `ok. 189 passed; 0 failed`; `|| true`/`&& false` grep empty. `git status --short`: ` M crates/vr-ide/src/orch/mon_validate.rs`.
- `ai_away_tests::two_windows_share_the_count_and_never_undo_a_toggle --exact` alone on this tip, 3 runs: `ok. 1 passed` ×3. It failed earlier only inside the full lib run and inside a run together with 189 other tests (parallel), so it looks like a parallel-run interaction, not a fixed failure. Not touched (own row).

### Decisions (user away)
- DM4-7 rustfmt on mon_validate.rs ran with `--edition 2024` (the workspace edition), not 2021 as the message said: 2021 formats let-chains differently from `cargo fmt --check`.
- DM4-8 Joined check: lines holding `new` bytes are widened to whole lines and consecutive lines merge, so base text on those lines is checked too. Over-refusal (a base line that already holds a secret-like phrase refuses any edit on it) is accepted: a refusal is the safe side, and the model can rewrite the line instead.
- DM4-9 `TreeBase::load` checks only the targets' modes (before any blob read); a non-target symlink elsewhere in the tree is the reader's business (the D2 reader refuses the whole tree already).
- DM4-10 `impl TreeReader for PluginRepo` kept beside the new one for `PluginReader` (M7a may read a bare repo the same way); it gives nothing beyond what holding a `PluginRepo` already gives.
- Finding 4 (d2_base bound to the run's pin) moved to M9 by the leader; contract unchanged here: `d2_base` reads any commit on the accepted history, the caller passes the run's pin.

### Rule compliance (fix round 1, phase 4)
| ID | Status | Evidence |
|---|---|---|
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | pass | joined identifier/secret refusal is code (`landed_lines` + checks), no longer left to the user's reading of the diff; red rounds 1–2 |
| SEC-M13 | pass | one secret check (`mon_digest::has_secret`) now also on the joined post lines; `fragments_that_join…` (`password` + `= hunter2…`, split `ghp_` body) |
| BASE-9 | pass | boundary check on the text that lands; mode refused in `load` itself; read-only `PluginReader` (no fetch/advance/release outside the src lock) |
| D125 | pass | no read or listing of the accounts store, ~/.claude or ~/.ssh (run-heavy.sh only executed); target-m4 kept |
| BASE-3 | pass | three red rounds above, each `cmp` clean |
| BASE-4 | pass | outputs quoted above |
| BASE-5 | pass | every cargo test/clippy through run-heavy.sh; fmt --check direct |
| BASE-10 | pass | related set, lib once, remote_guard; one unrelated failure reported |
| BASE-11 / BASE-24 | pass | no stash/checkout/reset/index command; changes unstaged |
| BASE-14 | pass | heavy runs as background tasks, no wait loops |
| BASE-16 | pass | reused `mon_digest::has_secret`, the MON-6 matcher, `FakeTree`, `PluginFx` |
| BASE-19 | pass | progress lines per step |
| BASE-25 | pass | fmt --check clean, clippy -D warnings exit 0 after the last edit |
| BASE-38 | pass | no `cargo fmt` write; rustfmt on mon_validate.rs only (leader's permission), plugin_src.rs by hand |
| BASE-46 | pass | QC's 7 tests adopted and green on the final code |
| SEC-M3 / SEC-M6 | pass | symlink/submodule target refused by `load` (`a_target_that_is_not_a_regular_file…`) |
| SEC-M4 | pass | unchanged; adopted `one_changed_byte_after_approval_is_refused` green |

n-a: BASE-7 (leader commits), BASE-8 (no dependency), BASE-15/18 (nothing stopped, no sub-agents), BASE-17 (no install), D137 (no user-facing text). Command-rule slip: one `;` chain in a read-only grep (noted above).

## Files
- `crates/vr-ide/src/orch/mon_validate.rs` (implementation + 21 tests; the only file changed)

## API for later rows
- Findings (M5b): `check_finding(&Finding, &[DigestLine]) -> Result<AcceptedFinding{finding, user_item}, Reject>` (quote == line text byte for byte, 500-char caps, rule_ref, secrets; actor/at copied from the line by code); `is_user_item`; `effect_lexicon_hit`; `duplicate_of(&[FindingRecord], &Finding) -> Option<usize>` (same rule_ref + class, not acked).
- Proposals (M5b, M7a/b/c, M9): `validate_proposal(&Proposal, &dyn BaseSource, &ProposalContext{identifiers, rules_findings}) -> Result<Validated{proposal, files{base,post}, code_reasons, safety_lines}, Reject>`; code sets kind, safety, target_blobs, content_hash. `default_destination(is_source)`. `content_hash(&Proposal)`.
- Bases: `BaseSource` trait; `EmbeddedBase` (D2, blob = `git_blob_oid` of the embedded bytes, executable from the mode); `BTreeMap<String, BaseFile>` for D1 (M7a fills it from master: text, `git rev-parse master:<path>` oid, mode; return no entry for a symlink / non-regular file).
- Approval: `UserApproval` (private fields, no Clone/serde), `pub(crate) from_confirm_dialog(&Proposal)` for M9 (`#[allow(dead_code)]` until M9 calls it), `#[cfg(test)] for_test`. `check_approval(&UserApproval, &stored, base, ctx) -> Result<Validated, ApprovalError::{Mismatch, Stale(targets), Invalid}>`: recomputed hash = stored = approved, ids/destination/blob set equal, then per-target blob on the current base (stale only for a changed target), then full re-validation.
- Rendering (M8, M7b): `render_diff(&Validated) -> Vec<DiffLine{kind, text}>` (3-line context, ≤ 2000 lines then a Note); `render_override(&OverrideHeader{n, at, origin}, &Validated, &[Finding])` (plan example format; rule continuation lines indented two spaces so a rule cannot start a heading or a forged `## OVR-` entry).

## Design notes
- Text vs Code vs refuse: a malformed target path (absolute, `..`/`.`/empty component, leading `-`, characters outside `[A-Za-z0-9._/-]` — covers ` -> ` symlink-looking names, `~`, backslash, NUL) is refused. A well-formed team path outside the Markdown allowlist (hooks, scripts, `.claude-plugin`, non-`.md`, root files, executable mode) is accepted as `code` (SEC-M6 "classed code"), so it can only become a task.
- `!`` rule (D114 rev 5): any `!`` in the post-edit text, or a ```` ``` ````/`~~~` fence whose info string starts with `!`, makes the proposal Code; no base comparison or counting. Tested: inline, line start, join (`Note!foo` + `foo`→`` `cmd` ``), backtick and tilde fences, same-count swap, base already holding one with an unrelated edit.
- Frontmatter: block = first line `---` to the next `---` line, unclosed = whole file. Code on `old` overlapping it, any `new` line starting with `---` (after leading whitespace), or changed frontmatter bytes.
- Safety flag: every base line an edit's span touches that matches the lexicon (case-insensitive); over-flagging only adds the warning band.
- Characters: control characters other than `\n` and bidi controls (U+200E/F, U+202A–E, U+2066–9) are refused in every agent-written field, including `old`, so the rendered diff shows the bytes that land.
- Secrets: the plan's set, implemented without a regex dependency; placeholders (`[REDACTED]`, `<…>`, `$VAR`, backtick) are not secrets. The reason names the field and pattern, never the value. M3 (mon_digest) may reuse `secret_pattern` for its "same set".
- SHA-1: a local 40-line implementation for `git_blob_oid` (no SHA-1 crate in the lock; adding one needs BASE-8). Checked against git's oids for "", "hello\n", "test content\n" and the FIPS two-block vector.
- MON-6: case-insensitive substring of each identifier (≥ 3 chars) in new texts, commit message, rationale and CHANGES row fields; the reason names the word.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| line diff | ai/changes.rs (similar 3 grouped_ops) | reused `similar` the same way (own DiffLine type, the view renders it) |
| embedded team copy | ai/team.rs `content()` | reused |
| SHA-256 | sha2 (in deps) | reused |
| SHA-1 / git blob oid | vr-git, vr-git-write, Cargo.lock | new — no SHA-1 in the lock; local helper |
| secret patterns | grep `ghp_`/`AKIA` over crates | new — none existed (M3 writes redaction in parallel) |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only orch/mon_validate.rs |
| BASE-2 | pass | M1 types unchanged; UserApproval fields/constructors as AC-M9 |
| BASE-3 | pass | red `0 passed; 21 failed` (todo!) before code |
| BASE-4 | pass | outputs quoted in Progress |
| BASE-5 | pass | every test/clippy run through run-heavy.sh |
| BASE-6 | pass | code/comments/notes in English; comments state why |
| BASE-8 | pass | no new dependency (similar, sha2, serde_json already in vr-ide) |
| BASE-9 | pass | validation at the report boundary; reasons never echo a secret |
| BASE-10 | pass | related tests + mapped guards only; remote_lifecycle failure reported as not mine |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-14 | pass | heavy runs as background tasks, no wait loops |
| BASE-16 | pass | `## Reuse` table |
| BASE-19 | pass | notes created at 08:24, a line per step |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | fmt --check clean, clippy -D warnings exit 0 |
| BASE-35 | pass | USER-13: every accept/class/route/destination decision is a function here |
| BASE-38 | pass | rustfmt on mon_validate.rs only |
| BASE-54 | pass | build folder `.claude/worktrees/m4/target-m4`, cleaned |
| BASE-55 | pass | same as USER-13 row |
| AC-M6 | pass | tests `a_finding_is_kept_only…`, `over_cap_or_secret…`, `effectful_run_fixes…`, `a_duplicate…` |
| AC-M7 | pass | `each_refusal_names_its_reason`, `malformed_targets…`, `executable_and_config…`, `the_monitor_agent…`, `frontmatter_edits…`, `shell_expansion…`, `removing_a_safety_line…` |
| AC-M12 | pass | `override_text_follows_the_plan_example` (render part; file/index are M7b) |
| SEC-M3 | pass | refusal per rule + path tests |
| SEC-M4 | pass | `an_approval_binds…`, `d2_blobs…stale`, `the_hash_covers…` |
| SEC-M6 | pass | `executable_and_config_targets_are_code`, `the_monitor_agent_is_code` |
| SEC-M8 | pass | `effectful_run_fixes_become_user_items` |
| SEC-M13 | pass | `secret_patterns_are_found`, identifier + secret refusals |
| SEC-M14 | pass | quote mismatch / unknown line / no rules finding tests |
| SEC-M15 | pass | `frontmatter_edits_are_code`, `shell_expansion_in_the_post_edit_text_is_code`, safety flag test |
| USER-13 | pass | as BASE-35 |

n-a: BASE-7, BASE-24 commits (leader commits) · BASE-12, BASE-13, BASE-17, BASE-21, BASE-22, BASE-27, BASE-29..31, BASE-33, BASE-36, BASE-39..44, BASE-53 (no outside system, data, schema, secret, env or UI) · BASE-15, BASE-18 (no processes stopped, no sub-agents) · BASE-20 (nothing removed) · BASE-23 (one entry path: the functions; callers are later rows) · BASE-26, BASE-28, BASE-37, BASE-45..52 (no rewrite, third-party code, runtime defect, spec change, verifier role or experiment on a project file) · BASE-32, BASE-34 (D114 honoured; no blocked step). COST: no paid/external call added.
