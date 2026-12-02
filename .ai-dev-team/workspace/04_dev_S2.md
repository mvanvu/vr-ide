# S2 Places model in the window (Places, SshWorkspace, View.place, active_place, per-place index/watcher routing)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/s2 (branch team/s2 at 98f69ca)

## Progress
- read brief, plan §1/§6
- read place.rs, app.rs (watchers, docs, recovery, index), lifecycle.rs, place_audit_tests.rs, S1 notes/review
- wrote places.rs (Places, SshWorkspace, SshState/Live, active_place, tab_place, window_place, note_active_place); app.rs (View.place, places field, watcher_of, add_doc/close_doc/recheck/after_disk_check by View.place, recovery_place_of, keep_discarded per place, index_place/file_index_of, sync_mode notes last); place.rs (map in become_remote/unmap in become_local, allowed_at); lifecycle.rs wrappers; place_audit_tests MARKED -> (file, marker, count) + `local` marker; tests appended to place_tests.rs
- first run: compiled; 2 failures (audit table, recovery name assertion) fixed; rustfmt on changed files; started qa-artifacts/S2/run2.sh (mutations + related + guard)
- run2.sh done (log was target-s2/run2.log, trimmed below): m1–m4 red, each restored with cp and `cmp` identical; related runs and guard green
- extra related: ai_away_tests, welcome_tests, ai::auto_clear::, ai::team_start:: green (they call become_remote)
- capabilities.md: S2 row added; target-s2 removed (`cargo clean` refused because logs were inside → `rm -rf target-s2`, as in S1)

## Files changed (worktree team/s2, nothing staged)
- crates/vr-ide/src/places.rs (new): `Places`, `SshWorkspace`, `SshState`/`Live`, `InsertError`; `App::{map_window_place, unmap_window_place, window_place, active_place, tab_place, note_active_place}`
- crates/vr-ide/src/app.rs: `View.place` (manual `Default`, LOCAL); `App.places`; `App.index_place` + `file_index_of(place)`; `watcher_of(place)` (`ws_watcher` = `watcher_of(window_place())`); `add_doc` stamps `View.place` and watches on that place; `close_doc` unwatches on the closed view's place and only counts tabs of the same place; `recheck` / `after_disk_check` route by the document's `View.place` instead of `is_remote()`; `recovery_place_of(id)` (`recovery_place()` delegates); `keep_discarded` writes once per place with that place's prefix; `sync_mode` keeps `places.last`
- crates/vr-ide/src/place.rs: `allowed_at(rule, place)`; `become_remote` maps the window onto an SSH place (before arming the fence; refused as NotRemoteFs if it cannot) and re-tags open views; `become_local` unmaps; `place_allows` UNCHANGED (still `is_remote()`, doc says S10a switches it)
- crates/vr-ide/src/remote/lifecycle.rs: `close_place_asking(app, id)` → `disconnect` for the window's place; `reconnect_place(app, id)` → `retry`; other ids → `rleave.not_remote` notice, nothing else
- crates/vr-ide/src/lib.rs: `pub mod places;`
- crates/vr-ide/src/place_audit_tests.rs: `MARKERS` are words (`local-state`, `local`, `guarded`, `fenced`), matched exactly by `marker_of` (`local-only` is not `local`); `Hit.marker`; `MARKED` rows are `(file, marker, count)`; `table`/`marked_off`/row check per (file, marker); new `place_audit_marker_words_are_exact`. Total counts per file unchanged except the new `places.rs local 1`
- crates/vr-ide/src/place_tests.rs: appended tests only (existing tests untouched)

## Tests added (place_tests.rs)
- `local_only_refused_when_ssh_active` (AC-S2, SEC-S3): SSH place active → `allowed_at` false for every LocalOnly row, true on LOCAL, `place_allows` agrees, `workspace.add_workspace` refused with one notice, no picker
- `old_remote_window_still_refuses_local_only` (B5): focus a local terminal tab → `active_place()` LOCAL and `last` LOCAL, yet the old remote window still refuses LocalOnly commands (add_workspace, team.agent)
- `places_ids_are_never_reused`, `place_become_remote_maps_the_window_onto_one_ssh_place`, `place_active_place_follows_the_table`, `place_active_place_of_remote_tabs_in_the_old_window`, `place_keep_discarded_names_each_buffer_by_its_place`, `place_watcher_and_index_are_routed_by_place`, `place_lifecycle_wrappers_act_only_on_their_place`
- place_audit_tests.rs: `place_audit_marker_words_are_exact`

## Commands run (CARGO_TARGET_DIR=target-s2, through run-heavy.sh: qa-artifacts/S2/run2.sh)
- first run `cargo test -p vr-ide --lib place`: `147 passed; 2 failed` — `place_audit_marked_rows_match_the_marked_lines` (table not yet filled) and `place_keep_discarded_names_each_buffer_by_its_place` (names carry a timestamp before the prefix; assertion fixed to `contains("-{prefix}@")`)
- red proofs (BASE-51; copies `qa-artifacts/S2/*.m{1..4}.pre-mutation`, restored by cp, `cmp` → restored-identical for all four):
  - m1 `allowed_at` lets LocalOnly through → `place_tests::local_only_refused_when_ssh_active ... FAILED`
  - m2 `place_allows` decides by `active_place()` (the B5 bug) → `place_tests::old_remote_window_still_refuses_local_only ... FAILED`
  - m3 `reserve_id` reuses the id → `place_tests::places_ids_are_never_reused ... FAILED`
  - m4 `keep_discarded` uses the window prefix for every buffer → `place_tests::place_keep_discarded_names_each_buffer_by_its_place ... FAILED`
- final code:
  - `cargo test -p vr-ide --lib place` → `ok. 149 passed; 0 failed`
  - `cargo test -p vr-ide --lib workspace` → `ok. 99 passed; 0 failed`
  - `cargo test -p vr-ide --lib remote_` → `ok. 246 passed; 0 failed; 2 ignored` (all remote_*_tests incl. file, lifecycle, connect_wiring)
  - `cargo test -p vr-ide --lib recovery` → `ok. 24 passed`; `--lib app_tests` → `ok. 35 passed`
  - `cargo test -p vr-ide --lib ai_away_tests` → `ok. 23 passed`; `welcome_tests` → `ok. 70 passed`; `ai::auto_clear::` → `ok. 24 passed`; `ai::team_start::` → `ok. 12 passed`
  - `cargo test -p vr-ide --test remote_guard` → `ok. 11 passed; 0 failed; finished in 126.73s` (file unchanged)
- guard, exactly as written:
  - `cargo fmt --all --check` → `fmt exit=0` (no output)
  - `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s) in 1m 16s`, exit=0

## Deviations from the plan (with reason)
1. Behaviour-neutral layering (B5): `App.workspace` still holds the old remote window's server folders, `place_allows` still decides by `is_remote()`, the fence stays armed. `window_place()` names the SSH place the old window maps onto; S10a removes it.
2. `SshWorkspace` has every §1 field, but in the old single-place window `ws`, `login_tab`, `main_tab`, `git`, `watch`/`watch_rx`, `expanded`, `missing` and `Live.link`/`Live.life` stay empty. App/RemoteUi still own them, and S10a moves them. `remote_tools` is left out because its type `ai::remote::Lookup` is `pub(crate)`, and a pub field of that type does not compile. S8a/S10a adds it with that type made public or the field made `pub(crate)`. `Live` also carries `fs: PlaceFs` (what `places.fs(id)` returns) and `server: Option<RemoteFs>`.
3. Watch events are not split into one receiver per place yet. There is only one server watcher (the old window's), and the explorer's late listings are announced on the shared channel. Instead, `recheck` and `after_disk_check` route by the document's `View.place`, and watch/unwatch go through `watcher_of(View.place)`. S10a adds the per-place receiver (`SshWorkspace.watch_rx` exists for it).
4. File index: `index_place` and `file_index_of(place)` give per-place routing over the one index. Indexes for several places at once come with S10a's sections.
5. MARKED restructure: `fenced` is still an accepted marker word, because its 10 lines are in app.rs (4, the server watcher through `ws_watcher`, still fence-covered), commands/explorer.rs (2, S3) and git.rs (4, S6). Those rows move their own lines. S13a drops the word, with S12 deleting the fence. The new `local` marker is used once (places.rs `LocalFs::new` of the LOCAL place).
6. Test names `local_only_refused_when_ssh_active` and `old_remote_window_still_refuses_local_only` follow the plan exactly. The other new tests keep the module's `place_` prefix.
7. `become_remote` re-tags the views already open to the window's place, so View.place routing matches what the old code did (every tab of a remote window is a server tab).
8. `recovery_place_of` for an SSH id no longer in the window returns a `ssh-place-<n>-…` prefix, never `None`, so a server buffer cannot take a local file's recovery name.

## Out-of-scope issues noticed
- none

## i18n keys
- none (wrappers reuse `rleave.not_remote`)

## New states
- `places.last`: written in `sync_mode` (every key, mouse, event) and by become_remote/local and `Places::remove`. It is read only by `active_place()`, which nothing routes on yet in S2. A removed place is never active, because `active_place()` filters ids through `places.has`.
- `index_place`: stamped when a build starts. A roots change clears `file_index`/`index_rx` (app_workspace.rs:1058) as before.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| place types / place-checked fs | capabilities.md (S1), vr-core place.rs, vr-fs place.rs | reused `PlaceId`, `PlaceFs::remote`, `PlaceWatch`, `Workspace::empty_in` |
| recovery prefix | recovery.rs `place_prefix`, `write_docs_at` | reused, called once per place |
| disconnect / retry flows | remote/lifecycle.rs `disconnect`, `retry` | wrapped, not copied |
| terminal tab place | terminal.rs `TermTab::is_remote`, `TerminalPanel::active_tab` | reused |
| test server / fake fs | place_tests.rs `remote_app`, `server_place`, `ServerFs` | reused |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the row's files plus lib.rs (listed); git status shows nothing else |
| BASE-2 | pass | plan §1/§6 model; deviations 1-8 above with reasons |
| BASE-3 | pass | tests with the code; red by m1–m4 (progress lines) |
| BASE-4 | pass | real trimmed output above |
| BASE-5 | pass | build/test/guard through run-heavy.sh (run2.sh); small reruns direct |
| BASE-9 | pass | SEC-S1/SEC-S3 rows below |
| BASE-10 | pass | related sets from the brief + modules that call become_remote |
| BASE-11 | pass | no checkout/restore/stash/reset |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | nothing killed; nothing left running |
| BASE-16 | pass | Reuse table; capabilities.md S2 row |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created before the first change; progress lines |
| BASE-22 | pass | `place_*` prefix kept; plan-named tests named as the plan says |
| BASE-23 | pass | active_place: each focus case; wrappers: own id, LOCAL, unknown id |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| BASE-35 | pass | English code/comments, no AI attribution |
| BASE-38 | pass | `rustfmt --edition 2024` only on the 6 changed .rs files (lib.rs one line, already formatted) |
| BASE-46 | pass | all runs on the final code (mutations restored identical before the related runs in the same script) |
| BASE-51 | pass | m1–m4 from copies, cp back, `cmp` restored-identical |
| BASE-54 | pass | output only in target-s2, removed |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-5 | pass | target-s2 removed |
| COST-8 | pass | Edit tool for code; perl -pi one-liners (lib.rs line, test helper rename, recovery assertion, MARKED rows conversion, capabilities line) after copies in qa-artifacts/S2; notes appended with a heredoc to the team notes file only (not code) |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set includes modules that use `become_remote`/`recovery_place` (remote_*, ai_away, welcome, auto_clear, team_start, recovery, app_tests) |
| COST-13 | pass | script, copies in qa-artifacts/S2 |
| COST-22 | pass | target-s2 removed |
| USER-13 | pass | `active_place()` decided by code from the focus; `last` kept by `sync_mode`; nothing asks the user or model (`place_active_place_follows_the_table`) |
| AC-S2 | pass | `local_only_refused_when_ssh_active` green, red under m1 |
| SEC-S1 | pass | `places.fs(id)` gives only that place's `PlaceFs` (`fs.place() == id`); docs keep their own `View.place` for recheck/reload/watch/recovery (`place_become_remote_maps_...`, `place_watcher_and_index_are_routed_by_place`, `place_keep_discarded_...`) |
| SEC-S3 | pass | `allowed_at(LocalOnly, ssh) == false` for every row; guard refuses with notice (`local_only_refused_when_ssh_active`) |
| B5 (review_S0) | pass | `place_allows` unchanged; `old_remote_window_still_refuses_local_only` green, red under m2; remote_guard 11/11 and the old place_tests unchanged and green; fence still armed (place.rs unchanged there) |

n-a: BASE-6, BASE-8 (no dependency change) · BASE-7 (no commit) · BASE-12, BASE-13, BASE-29, BASE-31, BASE-33, BASE-36, BASE-40, BASE-41, BASE-43, BASE-49, BASE-50 (no other repo, shared env, browser, container, deploy, outward write, credentials, usage probe) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-32 (no new product decision) · BASE-34 (no blocked step) · BASE-37 (not a runtime defect) · BASE-39 (no schema) · BASE-42 (no new runner) · BASE-44 (fakes cover the refused path) · BASE-45 (criteria in spec) · BASE-47 (no fixed value changed) · BASE-48 (no state read back) · COST-2 (own role) · COST-6 (no audit) · COST-7 (no pages) · COST-11 (no e2e) · COST-12 (no requests) · COST-14 (no CI) · COST-15, COST-17 (no goldens/images) · COST-16 (outputs grepped) · COST-18–21 (no full run / re-check / triage)

## Quick pass 1
### Progress
- read review_S2.md and the leader's 4 minors
- red tests written (retired id, local_state/local2/guarded(why)/'local,' words, close_place_asking vs disconnect, NO_TARGET); added non-behavioural NO_TARGET const + Places::all(); red run started
- red run: 3 FAILED as expected (marker_words: local_state/local2/'local,' read as local; target: server host instead of placeholder; ids: retired id inserted Ok(PlaceId(1))); close_place_asking test green (proof by mutation q3). Fixes applied (reserved set, private ssh/id, marker end rule, NO_TARGET); started run3.sh
- run3.sh done: q1–q4 red then restored-identical; related runs and guard green; target-s2 removed

### Per finding
1. [minor] fixed in places.rs. `reserve_id` records the id in a private `reserved` set. `insert` takes the id out of that set and refuses (`NotReserved`) one that was never reserved or was already used, so a removed place's id stays retired. An id in use is still refused as `Taken`. `Places.ssh` is now private (read through `all()`, `ssh()` and `ssh_mut()`). `SshWorkspace.id` is private (read through `id()`), so no caller can bypass `insert` or change an inserted place's id. Test: `places_ids_are_never_reused` gains two cases, a retired id and a used-then-removed id; both are refused and neither shows up in `ids()`.
2. [minor] fixed in place_audit_tests.rs `marker_of`. The word ends only at the end of the comment, at whitespace or at `(`. `local_state`, `local2` and `local,` are now no marker; `guarded(why)` still counts. Test: `place_audit_marker_words_are_exact` has 4 new lines and the table check now includes a `guarded` row. All current markers in src still parse (the MARKED table is unchanged, and `place_audit_marked_rows_match_the_marked_lines` passes).
3. [minor] fixed with a new test, `place_close_place_asking_disconnects_its_own_place`. Two identical remote windows are set up, once with a folder open and once empty. `close_place_asking(own id)` is called on one and `disconnect` on the other. The test asserts the same end state (is_remote, dialog, notices, roots, number of places) and that this state differs from the starting one.
4. [minor] fixed in places.rs. Without a validated target, `SshWorkspace.target` is the fixed `places::NO_TARGET` (`"(ssh)"`), never `info.host`. `host` stays only as recovery-name input, which goes through `place_prefix` → `clean` as before. Test: `place_target_is_the_validated_target_or_a_placeholder` checks both the placeholder and that `with_target("bob@devbox")` is kept as given.

### Files changed in this round
- crates/vr-ide/src/places.rs (reserved set, private `ssh` + `all()`, private `id` + `id()`, `NO_TARGET`)
- crates/vr-ide/src/place_audit_tests.rs (`marker_of` end rule, MARKERS doc, test lines)
- crates/vr-ide/src/place_tests.rs (2 new tests, 2 new cases, `places.all()` in place of `places.ssh`)
- remote/lifecycle.rs was not changed (used only for mutation q3, restored identical)

### Commands run (CARGO_TARGET_DIR=target-s2, through run-heavy.sh)
- red before the fixes (`cargo test -p vr-ide --lib place`): `148 passed; 3 failed`
  - `place_audit_marker_words_are_exact` FAILED: lines 8/9/11 read as `local`
  - `place_target_is_the_validated_target_or_a_placeholder` FAILED: target was the server-reported host, not `"(ssh)"`
  - `places_ids_are_never_reused` FAILED: retired id insert gave `Ok(PlaceId(1))`, expected `Err(NotReserved)`
  - `place_close_place_asking_disconnects_its_own_place` passed (the code was already right), so its red proof is mutation q3
- mutations on the fixed code (qa-artifacts/S2/run3.sh; copies `*.q{1..4}.pre-mutation`; cp back, `cmp` restored-identical for all four):
  - q1 `insert` does not use up the reservation → `places_ids_are_never_reused ... FAILED`
  - q2 old letter/`-` word end → `place_audit_marker_words_are_exact ... FAILED`
  - q3 `close_place_asking` does nothing for its own place → `place_close_place_asking_disconnects_its_own_place ... FAILED`
  - q4 target falls back to `info.host` → `place_target_is_the_validated_target_or_a_placeholder ... FAILED`
- final code: `cargo test -p vr-ide --lib place` → `ok. 151 passed; 0 failed` (place_tests + place_audit_tests); `--lib remote_lifecycle` → `ok. 37 passed`
- guard, exactly as written: `cargo fmt --all --check` → exit 0; `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile ... in 1m 14s`, exit 0
- rustfmt only on places.rs, place_tests.rs, place_audit_tests.rs

### Rule compliance (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the 4 findings; files within the S2 row |
| BASE-2 | pass | contracts kept; `InsertError` variants unchanged; `ssh`/`id` made private as the review asked |
| BASE-3 | pass | three tests red before the fix (lines above); q3 red by mutation |
| BASE-4 | pass | real trimmed output above |
| BASE-5 | pass | runs through run-heavy.sh |
| BASE-9 | pass | SEC-S1/SEC-S8 rows |
| BASE-10 | pass | `--lib place` (place_tests + place_audit_tests) and remote_lifecycle (the wrapper's module) |
| BASE-11 | pass | no checkout/restore/stash |
| BASE-14 | pass | background runs, turn ended, no polling |
| BASE-15 | pass | nothing killed; nothing left running |
| BASE-16 | pass | reused `remote_app`, `server_place`, `disconnect`; no new helper outside the tests |
| BASE-19 | pass | progress lines in this section |
| BASE-22 | pass | new tests keep the `place_` / `place_audit_` prefixes |
| BASE-23 | pass | close: folder open and empty window; ids: retired and used-then-removed; markers: `_`, digit, `,`, `(` |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all --check` exit 0; `cargo clippy --workspace --all-targets -- -D warnings` exit 0 |
| BASE-38 | pass | rustfmt only on the 3 changed files |
| BASE-46 | pass | related runs and guard on the final code after every mutation was restored |
| BASE-51 | pass | q1–q4 from copies, cp back, `cmp` restored-identical; pre-fix copies `*.qp1-pre` |
| BASE-54 | pass | output only in target-s2, removed |
| COST-1 | pass | run-heavy.sh |
| COST-3 | pass | no polling |
| COST-4 | pass | no full suite |
| COST-5, COST-22 | pass | target-s2 removed |
| COST-8 | pass | Edit tool for all code changes; perl only for the `places.ssh` → `places.all()` rename in tests (after a copy) and inside the mutation script |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: place, place_audit, remote_lifecycle |
| COST-13 | pass | script and copies in qa-artifacts/S2 |
| SEC-S1 | pass | an id names one place for the life of the process: retired ids refused, `ssh`/`id` cannot be bypassed (`places_ids_are_never_reused`, q1) |
| SEC-S8 | pass | shown name = validated target or `NO_TARGET`, never server text (`place_target_is_the_validated_target_or_a_placeholder`, q4) |
| USER-13 | pass | close/reconnect of a place decided by code from the id (`place_close_place_asking_disconnects_its_own_place`, q3) |
| B5 | pass | `place_allows` and fence untouched in this round; place_tests (existing) green |

n-a: same as round 0 (BASE-6, 7, 8, 12, 13, 17, 18, 20, 21, 26–37, 39–45, 47–50; COST-2, 6, 7, 11, 12, 14–21), same reasons; i18n: no new keys.
