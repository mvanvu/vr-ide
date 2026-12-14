# Review S2-19b — SSH tab wiring (code + security)

Diff: `git -C /home/rainy/DEV/vr-ide/.worktrees/s2-19b diff ba29fe1e 95cc7096` (7 files).

## Findings

[major] crates/vr-ide/src/ssh_conn/attempt.rs:276 — the production half of the AC-7 fix (`MasterBackend::open_root_in`) has no test and no red proof
Scenario: delete `MasterBackend::open_root_in` (attempt.rs:276-278) or let it fall back to the trait default. The default calls `open_root(fs.remote(), ..)`, which opens the folder on a throwaway `RemoteFs` (attempt.rs:272-273). In production every saved-connection place again gets a `RemoteFs` with no roots, so every read, open, watch and Save All fails with "not inside an open remote folder". That is the defect this task found, and it would come back with every test still green. The reasons:
- flow_tab_tests.rs:270 gives its fake its own `open_root_in` body. That is a copy of the production body, not a call to it.
- attempt_tests.rs:1826 `RealButExe` (the fake-ssh rig over the real backend) passes on `open_root` only, so it uses the default and still has the throwaway file system.
- M7 changes registry.rs only, never the backend.
Fix (pick one):
(a) Add a test that calls `MasterBackend.open_root_in(&fs, folder)` on a `RemoteFs` over a testkit helper (the same helpers as flow_tab_tests `Rig::helper`). Assert that `fs.roots()` holds the resolved folder. Run it red with the override removed. Also make `RealButExe` pass `open_root_in` on to `MasterBackend.open_root_in`.
(b) Better: drop `Backend::open_root` and make `open_root_in` the required method. Then no implementer can open on a throwaway file system and every fake models production. This touches the reload_tests.rs fake (on the do-not-edit list), so it is the leader's call.

[minor] crates/vr-ide/src/places.rs:288 — `panel_tab` is guessed from unrelated fields, and its true branch is reachable only from test-only constructors
Scenario: `link.is_some() || life.is_none()`. Its true branch is reached only from `add_server_place` (tests and the guard harness) and `remote::start_handover` (no production caller). A later production path that builds a place without a supervisor (`life: None`) would silently open a panel server shell again, against D-SSH2-39 d.
Fix: give `NewSsh` an explicit `panel_tab: bool` set by each constructor. Or have `add_server_place` / `start_handover` call `add_place_tab` themselves and remove the parameter from `place_up`.

[minor] crates/vr-ide/src/places.rs:347 — the `refill_ssh` doc comment is out of date
Scenario: it still says "a server tab starts in the first folder". A refill from the registry (the retry after a login stop) starts none, because its SSH tab comes from `open_connect_tabs`.
Fix: word it like the `add_ssh` doc: "(not for a saved connection's place, see `NewSsh::panel_tab`)".

Checked and found sound:
- No user path opens a panel server shell. `add_place_tab` is called only from `place_up`, and the registry's `NewSsh` is `link: None, life: Some`.
- `open_connect_tabs` opens one tab per `live` and needs `Connected{place}` with `l.place == place`.
- Reconnecting to Connected keeps `live`, so no second tab opens. A retry after a login stop goes through `retire_owned`, which closes the old strip tabs before the refill connect opens one new tab.
- `connect_with` refuses while `live` is set.
- The connect's tab counts through `editor_ids(conn)`, and the 17th tab is refused with the notice.
- `end_place` closes `editor_ids(ws.conn)` on Disconnect and Remove, including after a give-up.
- The place's `RemoteFs` is the same `Arc` that `life_of` holds, so the supervisor's `adopt_root_ids` keeps the root over a reconnect.
- The only root is the resolved start folder.
- Restore spawns nothing before a click.
- The S8 question comes before any close.

## Files read
- diff ba29fe1e..95cc7096 (all 7 files; flow_tab_tests.rs skimmed by fn/assert)
- ssh_conn/actions.rs l.126-185
- ssh_conn/registry.rs l.1081-1111, 1195-1260, 1455-1600
- ssh_conn/attempt.rs l.210-280
- ssh_conn/attempt_tests.rs l.1780-1830
- places.rs l.262-460
- remote/lifecycle.rs `end_place` l.760-805
- remote/mod.rs `retire_owned` l.615-622
- commands/terminal.rs `open_ssh_tab` l.726-785
- vr-remote/src/fs.rs l.575-600, 770-790
- spec AC-4..AC-12, threat model SEC-S2-19/21/22/23/24/25, UI spec F4-F15, decisions D-SSH2-39..52, user-rules USER-13/21/22
- notes 04_dev_S2-19b.md

## Rule check S2-19b
| Rule | Status | Evidence |
|---|---|---|
| AC-4 | pass | flow_tab_tests::an_unknown_host_key_asks_first_… asserts the S4 question and that Cancel gives no place, no tab, 1 spawn |
| AC-7 | pass | attempt.rs:483-484 opens the root in `server`, which reaches the place through registry.rs:1474/1515. The production override is untested (major above) |
| AC-8 | pass | actions.rs `open_connect_tabs` opens one tab per `live` and is guarded by `Work.tabbed`. places.rs `place_up` opens no panel shell for a registry place. Test connect_opens_one_… covers 20 passes |
| AC-9 | pass | lifecycle.rs:781-784 closes the strip tabs. Tests: closing_tabs_keeps_… (master alive), disconnect_with_nothing_unsaved_… |
| AC-10 | pass | remove_and_a_disconnect_after_a_give_up_… (tabs stay after the give-up and close on Disconnect); Reconnecting → Connected opens no tab |
| AC-12 | pass | a_restore_opens_nothing_until_the_click_… (0 plans, 0 spawns, 0 keyring calls, then 1 tab) |
| SEC-S2-19 | pass | the diff adds no secret or attempt path. `open_root_in` runs once per attempt on the worker |
| SEC-S2-21 | pass | grep: `end_place` and `retire_owned` close `editor_ids(conn)` before the helper and masters end. assert_all_ended checks the order |
| SEC-S2-25 | pass | grep: the new tab is `open_editor_term(app, conn, place, …)` on the connection's own place; no key routing changed; the remote_guard run is in the notes (25 passed) |
| USER-13 | pass | the tab open, one tab per connect and the panel-tab choice are all decided in code |
| USER-21 | pass | string literals in the diff use only web-prod, host.example, project-a, /home/user |
| USER-22 | pass | nothing removed by request; the unused import in registry.rs is gone, with no stub left |
| REAL | pass | the flow tests run the real registry, attempt, places, terminal (/bin/sh on a testkit helper) and session. Only ssh, askpass and the keyring are fake |
| BASE-3 | fail | M1-M7 red proofs cover actions.rs, places.rs, registry.rs and lifecycle.rs, but no test turns red for `MasterBackend::open_root_in` (major above) |
| BASE-16 | pass | reuses open_ssh_tab, reveal_section, end_place and leave. The fakes are rebuilt because the originals are private, which the Reuse table declares |

CHANGES_REQUESTED

## Re-check fix 1

Diff: `git -C /home/rainy/DEV/vr-ide/.worktrees/s2-19b diff 95cc7096..69d648bb` (5 files). Re-check by a replacement reviewer; I read only this round's diff and the code it touches.

### Earlier findings
1. [major] attempt.rs:276 `MasterBackend::open_root_in` untested: **fixed**.
   - attempt_tests.rs:1838 `the_real_backend_opens_the_start_folder_in_the_places_own_file_system` calls the production `MasterBackend.open_root_in` on a fresh `RemoteFs` over a testkit helper. It asserts that `fs.roots()` starts empty and afterwards equals `[resolved]`. The resolved folder must match `canonicalize()`, so a root outside the start folder also fails the test.
   - Red proof M8 (qa-artifacts/S2-19b/fix1-red-m8.log): with the override removed, the test fails at attempt_tests.rs:1849 with `left: [] right: ["/tmp/.tmp…"]`. That is the throwaway file-system defect.
   - `RealButExe` now passes `open_root_in` on to `MasterBackend.open_root_in` (attempt_tests.rs:1829), so the fake-ssh rig over the real backend models production.
   - The mutual-recursion change is sound. `MasterBackend::open_root` (attempt.rs:272-273) now calls `RemoteFs::new(remote.clone()).open_root(folder)` directly. The trait default `open_root_in` (attempt.rs:221-222) calls `self.open_root`. The override (attempt.rs:278-279) calls `fs.open_root`. No cycle remains, with or without the override. Before the fix, removing the override gave open_root → default open_root_in → open_root, a stack overflow. Now the same mutation gives a clean assertion failure.
   - `open_root` on the real backend has no production caller. The only production call is attempt.rs:486 `backend.open_root_in(&server, &folder)`. Its error mapping (`e.to_string()`) is the same as before.
2. [minor] places.rs:288 `panel_tab` guessed from link/life: **fixed**.
   - `NewSsh.panel_tab` is now an explicit field (places.rs:284) and the guessing method is gone. `add_ssh` and `refill_ssh` read the field and pass it to `place_up` (l.307/334, 358/383). A struct literal makes every future constructor choose.
   - Constructors (grep `NewSsh {`, all four):
     - registry.rs:1518 `place` sets `false`. This is the only production user path: saved connections, connect, retry and refill.
     - places.rs:447 `add_server_place` sets `true`. Its only callers are unit tests and tests/remote_guard.rs, an integration test.
     - remote/mod.rs:322 `add_place` sets `true`. It is reached only through `start_handover`, which has no non-test caller (grep: remote_connect_tests.rs only).
     - places.rs:589 is the new test.
   - These values match the old guess for each constructor, so behavior is unchanged.
   - The new test `places_panel_tab_is_the_constructors_choice` covers life None + `false`, which gives 0 panel tabs and was red against the old guess (notes step 2). It also covers `true`, which gives exactly one panel tab, owned by the place that asked.
3. [minor] places.rs:347 `refill_ssh` doc: **fixed**. It now says "not for a saved connection's place, see [`NewSsh::panel_tab`]".

### New issues
None. The round adds no state, thread, I/O or secret path.

Optional cosmetic note, not a finding: attempt.rs:273 wraps the expression in redundant parentheses, `(RemoteFs::new(..).open_root(folder)).map_err(..)`.

### SEC-S2-25 check (panel server shell)
No production path can open a panel server shell. `add_place_tab` runs only from `place_up` when `panel_tab` is true (places.rs:400). The only production constructor sets `false` (registry.rs:1518). Both `true` constructors are reachable only from tests and the guard harness.

### Files read (round 1)
- diff 95cc7096..69d648bb (all 5 files)
- ssh_conn/attempt.rs l.218-224, 272-280, grep `open_root_in|.open_root(` (production call l.486)
- places.rs l.425-450, grep `panel_tab` (l.284-400)
- grep `NewSsh {`, `add_server_place|start_handover`, `add_ssh(|refill_ssh` across the repo
- qa-artifacts/S2-19b/fix1-red-m8.log
- notes 04_dev_S2-19b.md "## Fix round 1"

### Rule check S2-19b (re-check fix 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-4 | pass | not touched by this round; round-0 evidence stands |
| AC-7 | pass | attempt.rs:486 opens the root in the place's `server`. The new attempt_tests.rs:1838 pins `MasterBackend::open_root_in` to that `fs` (roots == [resolved]) and was red without the override (M8 log) |
| AC-8 | pass | the registry place sets `panel_tab: false` (registry.rs:1518), so it opens no panel shell. The SSH tab still comes from `open_connect_tabs` (unchanged) |
| AC-9 | pass | not touched; round-0 evidence stands |
| AC-10 | pass | not touched; round-0 evidence stands |
| AC-12 | pass | not touched; round-0 evidence stands |
| SEC-S2-19 | pass | no secret or attempt path added. `open_root_in` is still called once per attempt (attempt.rs:486) |
| SEC-S2-21 | pass | not touched; round-0 grep evidence stands |
| SEC-S2-25 | pass | explicit `panel_tab`. The only production constructor sets false. The true constructors are test or harness only (`add_server_place`) or have no production caller (`start_handover` → `add_place`). Test places_panel_tab_is_the_constructors_choice |
| USER-13 | pass | the panel-tab choice is a field set in code by each constructor, with no model decision |
| USER-21 | pass | new literals: web-prod, user@host.example and tempdirs only |
| USER-22 | pass | the guessing method was removed outright, with no stub or leftover mention |
| REAL | pass | the new tests run the real `MasterBackend` and the real `add_ssh`/`place_up` over a testkit helper. Nothing is faked |
| BASE-3 | pass | red-first for both changed behaviors: M8 (attempt override removed → FAIL, log saved) and the panel_tab test (red against the old guess, notes step 2) |
| BASE-16 | pass | reuses testkit `remote`, `RemoteFs::open_root` and `app_tests::test_app`. No new helper duplicates an existing one |

APPROVED
