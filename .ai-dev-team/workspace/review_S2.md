# Review S2: Places model in the window (code + security)

Scope: worktree `/home/rainy/DEV/vr-ide/.claude/worktrees/s2` (team/s2 at 98f69ca, uncommitted), `git diff` + untracked `places.rs`.

Verdict: **APPROVED** (no blocker or major findings; 4 minor).

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/places.rs (new) | read |
| crates/vr-ide/src/app.rs | read (diff; callers of `after_disk_check`, `keep_discarded`, `views.push` checked) |
| crates/vr-ide/src/place.rs | read (diff + `become_remote` / `become_local` / `place_leftovers`) |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/place_tests.rs | read (only additions; no existing test changed) |
| qa-artifacts/S2/run2.sh (m1–m4) | read |

## B5: is S2 behaviour-neutral on master?
Yes. Every place routing step resolves to the same branch as the old `is_remote()` code:
- `place_allows` is unchanged (place.rs:315). The fence is armed at the same point, after a pure `map_window_place` that does no I/O.
- `window_place()` is the SSH id only while `is_remote()`. `become_remote` re-tags every open view, and `add_doc` stamps `window_place()`. `become_local` refuses while any doc is open (`place_leftovers`), so no view can carry a stale or foreign place. The other `views.push` sites (slash.rs:1780 `/keys`, ai/review.rs:458 diff) are untitled with no path. They never reach `recheck`/`watch`, and they are not modified buffers.
- `ws_watcher == watcher_of(window_place())` matches the old branch exactly. `recheck` now looks up the doc before taking the remote branch, but `recheck_remote` did the same lookup first (place_jobs.rs:1155), so nothing changes.
- `become_remote` runs once per window (`AlreadyRemote`), so it never leaves a second place holding a `Remote` clone. `unmap_window_place` drops the clone before `remote::reset`.

## Findings

[minor] crates/vr-ide/src/places.rs:169-179 — "ids never reused" holds only by the callers' discipline
Scenario: `remove(a)` followed by `insert(SshWorkspace::new(a, ..))` is accepted. `a.0 < next` and `a` is no longer present, so a removed id comes back for a different server. Any `View.place`/`At` still holding `a` would then resolve to the new host, which is place confusion (SEC-S1). Today this is unreachable: the only callers are `map_window_place` (fresh `reserve_id`) and `test_add`. `Places.ssh` is also `pub`, so a caller can bypass `insert` entirely.
Fix: keep a `retired: BTreeSet<PlaceId>` or a high-water mark of ids ever inserted, and refuse those with `NotReserved`. Alternatively, have `reserve_id` return a non-Clone `Reserved(PlaceId)` token that `insert` consumes. Make `ssh` `pub(crate)` with accessors. Add the remove-then-reinsert case to `places_ids_are_never_reused`.

[minor] crates/vr-ide/src/place_audit_tests.rs `marker_of` — the word ends at any non-letter, non-`-` character
Scenario: the typo `// place: local_state` or `// place: local2` is read as the marker `local`. That is weaker than `local-state`, but the count still needs a reviewed `MARKED` row, so the effect is small. Exact-word matching is sound for `local-only` and `localish` (both tested).
Fix: accept the word only when the next character is end-of-comment, whitespace or `(`. Add `local_state` to `place_audit_marker_words_are_exact` as unmarked.

[minor] crates/vr-ide/src/place_tests.rs `place_lifecycle_wrappers_act_only_on_their_place` — the own-place branch of `close_place_asking` is not exercised
Scenario: a mutation that turns `close_place_asking(app, own_id)` into a no-op still passes, because only the foreign/LOCAL ids and `reconnect_place(own)` are asserted. There is no caller yet, so no user can hit this.
Fix: assert that `close_place_asking(app, ssh)` gives the same result as `disconnect(app)` in the same state (the refusal notice with a folder still open, or the window going local when empty).

[minor] crates/vr-ide/src/places.rs:266 — `target` falls back to the server's own host word
Scenario: a `RemotePlace` without `with_target` (tests only today; `take_place` always sets it) gets `SshWorkspace.target = info.host`. This contradicts the field doc and SEC-S8: "only the validated target is shown, never the server's word". Once S3 renders section headers from `target`, a place made this way would display a server-controlled string.
Fix: when `target` is `None`, refuse the mapping or use a fixed local label (`"server"`). Never use `info.host`.

## Deviations judged
1. `App.workspace` still holds server folders: sound. There is one place per window, and `place_allows` / the fence still guard it, so no place-confusion path opens.
2. Empty `SshWorkspace` fields until S10a: sound. Nothing reads `ssh(id).ws/watch/git` yet. Note for S10a: `Live` is never switched to `Disconnected` on a drop, so `places.fs(id)` stays `Some` during a drop. That is harmless while nothing calls it, and S10a must wire it.
3. `remote_tools` left out: acceptable (a type-visibility issue). S8a/S10a must add it.
4. No per-place watch receiver: sound. Only one server watcher exists, and routing goes by `View.place`, which always equals `window_place()` on master.
5. `fenced` marker kept: sound. Per-file totals are unchanged: ai/mod 4 = 2+2, app 10 = 4+5+1, explorer 10 = 2+8, slash 10 = 7+3, git 8 = 4+2+2. The one new row is `places.rs local 1`.
6–8. Test names, re-tagging, and a fallback prefix for an id gone from the window: sound. The fallback is unreachable on master and safer than `None`.

Forward note (S4, not S2): `event_loop.rs:105/120` still publishes recovery with the window prefix. This is equivalent on master because every view has the window's place. B1 assigns that file to S4.

## Rule check S2
| Rule | Result | Evidence |
|---|---|---|
| B5 | pass | place.rs:315 `is_remote()` unchanged; fence armed as before; `tests/remote_guard.rs` untouched (11/11 in notes); existing place_tests unchanged (diff is a single added hunk); exactly one place per remote window (`AlreadyRemote` + test `place_become_remote_maps_the_window_onto_one_ssh_place`); m2 red |
| SEC-S3 | pass | place.rs:54 `allowed_at`; `local_only_refused_when_ssh_active` iterates every COMMANDS/SLASH row; m1 red |
| SEC-S2 / B1 | pass | app.rs keep_discarded groups by `View.place`, `recovery_place_of` per place (LOCAL `None`, removed id still `ssh-` prefixed); m4 red. Autosave path is S4 (forward note) |
| SEC-S1 | pass | `Places::fs(id)` returns only that place's `PlaceFs` (`PlaceFs::remote(id, ..)`); recheck/reload/watch route by the doc's own `View.place` |
| USER-13 | pass | `active_place()` decided by code per the §1 table; palette uses `prev_focus`; `last` kept in `sync_mode`; tested |
| ids never reused | pass (minor m above) | counter-only `reserve_id`; m3 red; reinsert of a removed id is not refused (finding 1) |
| MARKED restructure | pass (minor) | totals per file preserved; exact-word test; `_`/digit boundary weak (finding 2) |
| lifecycle wrappers own place only | pass | lifecycle.rs:682/693 check `id == window_place()`; foreign/LOCAL → notice only (tested); own close branch untested (finding 3) |
| BASE-16 | pass | reuses `place_prefix`, `write_docs_at`, `disconnect`/`retry`, `PlaceFs::remote`, `Workspace::empty_in` |
| BASE-51 | pass | run2.sh m1–m4: real mutations, cp-restore + `cmp`; each names the failing test |
| BASE-3/4 | pass | tests with code; real trimmed output in notes |
| BASE-25 | pass | fmt/clippy exit 0 in notes |

## Re-check quick pass 1
Files in this round: places.rs, place_audit_tests.rs and place_tests.rs (all read). The dev notes list mutations q1–q4 (from copies, each restored and `cmp` identical) and three tests that failed before the fixes.

| Finding | Status | Evidence |
|---|---|---|
| 1 ids reused (SEC-S1) | fixed | places.rs: `reserve_id` adds the id to the private `reserved` set. `insert` checks `Taken` first, then removes the id from `reserved`, and refuses it with `NotReserved` if it was not there. This covers LOCAL, ids never handed out and ids already used, so a removed place's id stays retired. `Places.ssh` and `SshWorkspace.id` are now private. `places_ids_are_never_reused` covers a retired id and a used-then-removed id; q1 makes it fail. |
| 2 marker word end | fixed | `marker_of` ends the word only at whitespace, `(` or the end of the comment. `local_state`, `local2` and `local,` are no marker. MARKED is unchanged and the audit tests pass, so every existing marker still parses; q2 makes the word test fail. |
| 3 own-place close untested | fixed | `place_close_place_asking_disconnects_its_own_place` runs the same remote window twice, with a folder open and empty: once through `close_place_asking(own)` and once through `disconnect`. It asserts both end in the same state and that the state changed; q3 makes it fail. |
| 4 target from server (SEC-S8) | fixed | Without a validated target, `target.unwrap_or(NO_TARGET)` gives `"(ssh)"`. `info.host` is used only as recovery-name input (through `place_prefix`). The test checks both the placeholder and that a target set with `with_target` is kept as given; q4 makes it fail. |

New issues: none. One note that is not a finding: a crate-internal caller could still put a workspace with another id in place of an existing one, through `*places.ssh_mut(a)? = SshWorkspace::new(b, ..)`, because `SshWorkspace::new` is `pub`. Nothing does this, and it would be deliberate misuse. If S10a wants to close it, `ssh_mut` could hand out field-level access instead of `&mut SshWorkspace`.

B5 is unaffected: `place_allows`, the fence and `become_remote`/`become_local` were not touched in this round.

Verdict: **APPROVED**.
