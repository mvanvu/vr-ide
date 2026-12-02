# Review R20 — vr-ide place core + guard (code + security)

Scope: worktree `.claude/worktrees/r20`, commit 6d88713 (`git show HEAD`). Notes: `04_dev_R20.md`.

## Files read
- crates/vr-ide/src/place.rs — read
- crates/vr-ide/src/place_table.rs — read
- crates/vr-ide/src/place_tests.rs — read (table, fence and guard tests)
- crates/vr-ide/src/app.rs — read (diff hunks + mouse/welcome handler 1630-1720 to follow entry points)
- crates/vr-ide/src/app_workspace.rs — read (D82 line)
- crates/vr-ide/src/commands/{completion.rs, slash.rs, mod.rs, registry.rs, remote.rs} — read
- crates/vr-ide/src/event_loop.rs, lib.rs — read
- crates/vr-ide/src/remote/{mod,connect,lifecycle}.rs, ssh/{mod,remote_recent}.rs, ui/{mod,remote_view}.rs — read (stubs as the board row says)
- Followed callers only: commands/find.rs (replace_open, switch_scope), commands/search.rs (show, handle_key BOX_COMMANDS), ai/mod.rs (bar click), ai/tab_menu.rs, ai/review.rs, ui/welcome.rs (recent hits), vr-core fence.rs (arm)

## Findings

[major / security high] crates/vr-ide/src/app.rs:1687-1692 — SEC-R8 / AC-R17: welcome-screen recent-workspace click skips the guard
Scenario: a remote window with no file open shows the welcome screen. `ui/welcome.rs:676-697` still draws the local recent-workspace rows. Clicking a row calls `commands::slash::open_recent_workspace` directly, not `/ws recent` or `workspace.open_recent`, so `RECENT_WORKSPACES` (LocalOnly) is never checked. `open_workspace_from(entry.file, entry.roots)` then loads a local `.vr-workspace` file and puts local root paths into the remote window. Every later `fs()` call sends those local path strings to the server: the same-path mixing that D11/SEC-R8 forbid. No notice is shown.
Fix: in that handler, run `if self.place_allows(crate::place_table::command("workspace.open_recent"))` before opening the workspace (or route the click through `run_command`). Better still, do not draw or hit-test the recent rows when `is_remote()` (welcome.rs, the recent-files block too). Add a `place_` test that clicks a welcome recent row in a remote window: the roots must stay unchanged and the notice must show.

[major / security medium] crates/vr-ide/src/commands/find.rs:523-526 (and :410) — SEC-R8 / AC-R17: Replace in Project opens through `find.replace_open` (`Any`)
Scenario: in a remote window, press ctrl+r (`find.replace_open`, row `Any`) with no file open, or while the box is in Project scope (after `search.project` or `explorer.search_folder`, both RemoteOk; `search.rs:1873` forwards ctrl+r there through `BOX_COMMANDS`). `replace_open` calls `open_project(app, true)`, which is exactly what `search.replace_project` does, so `REPLACE_FILES` is bypassed. Path 2: open the file-scope replace bar (allowed), then press ctrl+f. `switch_scope` copies `replace_mode` into the project search (find.rs:410). In both cases the project replace row is live and no "Replace in files is not available…" notice shows. The fence (R3, vr-search replace) only stops the write in production. In unit and test builds it is not armed. Paths under the allowed config/state dirs (the HOME-overlap variant) pass it.
Fix: in `search::show` (when `replace`) and in `switch_scope` (when `replace_mode`), refuse with `app.place_allows(place_table::command("search.replace_project"))` and drop `replace_mode` when refused. Or make one helper the only way to set `search.replace_mode = true`. Add a `place_` test for ctrl+r with no doc, and for file-replace followed by ctrl+f, in a remote window.

[minor] crates/vr-ide/src/place.rs:86 — `fence_allowed` lists the config and state dirs only. The plan ("Process fence") says config, state **and cache**. The helper cache (vr-remote `builds.rs`, `~/.cache`) is used through unfenced std::fs today, so nothing breaks yet (uncertain: it would break once a fenced entry point touches the cache during a reconnect reinstall, R21). Fix: add the cache dir, or record in decisions.md that the plan line is dropped.

[minor] crates/vr-ide/src/app.rs:259 — `pub place` lets any code assign `Place::Remote(..)` without arming the fence, or set it back to `Local`. "Once only" holds only by convention. Fix: make `Place` impossible to construct outside `place.rs` (a private field in the variant), or narrow the field's visibility and document that `become_remote` is the only writer.

Notes, not R20's (owner per the board): the AI bar "Changes" click (`ai/mod.rs:1986` → `review::open_list`, bypasses `ai.changes`). The AI tab menu (account switch, remove, usage: `ai/tab_menu.rs`). `/ai <tool>` reading `named_accounts` (RemoteOk). All three are R25 ("account menu / usage / history / changes rows say not available"). The welcome Add-workspace button opening the local picker belongs to R28. The leader should make sure R25 and R28 carry these as guard entry points.

Checked and fine: both dispatchers are guarded. Key bindings, palette, explorer menu, AI tab Rename and slash helpers all go through `run_command` or slash `enter`. The completeness tests check both directions against `registry::all_commands()` (PENDING included) and `SLASH_COMMANDS`, and fail on a missing or extra row. An unknown id or name gives `LocalOnly("This command")`. The `/ai` word parsing refuses at least what `slash::ai` routes to accounts and usage (it may refuse more, never less). `become_remote` refuses a second call and a non-remote fs, and the fence is armed before the place is set. `FENCE_ENABLED = cfg!(not(test))`: the fence is armed only inside `become_remote`, so never in a local window; production and integration binaries arm it (the proof of that is R34's `remote_guard.rs`, not in this task). Every writer of recent files and workspaces is gated (`remember_recent`, `recent_file_renamed`, `remember_workspace`; D82 accepted). Path completion is off at both readers (`path_cands`, `read_listing`). The stubs match the board row.

## Rule check R20
| Rule | Result | Evidence |
|---|---|---|
| AC-R17 | fail | Table and guards are right, but two entry points bypass them: welcome recent click (app.rs:1687), Replace in Project via find.replace_open / scope switch (find.rs:523, :410) |
| AC-R19 | pass | `ssh.connect` and `/ssh` map to `PLAIN_SSH`; the ssh picker submits through the guarded slash `enter`; local window keeps them (place_local_window_runs_local_only_commands) |
| SEC-R8 | fail | the "one place-check helper on every command" claim does not hold (same two bypasses); table completeness and unknown→LocalOnly are pass |
| SEC-R27 (recents) | pass | three gated writers; tests place_remote_window_records_no_recent_file / _workspace |
| BASE-1 | pass | board files + app_workspace.rs line accepted by D82; module lines in mod.rs/registry.rs/ssh/mod.rs needed for the stubs |
| BASE-2 | pass | `Where`, `FENCE_ENABLED`, notice text match plan "Command guard" |
| BASE-3 | pass | red proof by mutation recorded (qa-artifacts/R20/red.log) |
| BASE-4 | pass | trimmed outputs in notes |
| BASE-9 | pass | unknown names refused by default |
| BASE-10 | pass | `place_`, `slash`, whole package |
| BASE-16 | pass | reuse table; no duplicated logic found |
| BASE-23 | fail | "every dispatcher guarded" covered only the two `(c.run)` sites; direct calls to the guarded features were not searched (findings 1–2) |
| BASE-25 | pass | guard run as written (guard2.log) |
| BASE-38 | pass | rustfmt on changed files; fmt check exit 0 |

CHANGES_REQUESTED

## R20 re-check (fix round 1)

Scope: commit 0e62afe (`git show 0e62afe`), notes `04_dev_R20.md` `## Fix round 1`.

### Files read
- crates/vr-ide/src/app.rs, commands/find.rs, commands/search.rs, place.rs, place_table.rs, place_tests.rs — read (the round's whole diff)

### Earlier findings
1. Welcome recent click — fixed. The guard arm `Some(WelcomeHit::Recent(_)) if !self.place_allows(RECENT_WORKSPACES) => {}` comes before the opening arm (app.rs:1689) and uses the same constant as `/ws recent` and `workspace.open_recent`.
2. Project replace — fixed. `search::show` refuses the replace request with the notice and forces `replace_mode` off in a remote window. That covers `find.replace_open`, `search.replace_*`, `explorer.replace_folder` and folder search plus ctrl+r. `switch_scope` drops a carried-over row and falls back to Query. A grep of every `replace_mode =` setter and every `replace_mode:` initialiser finds only these two places for the search panel. `request_preview` can be reached only from `Field::Replace`, which requires `replace_mode`, so there is no way left to start the replace job.
3. Cache dir — answer accepted. vr-config has no cache path. The helper cache (vr-remote `builds.rs`) goes through unfenced std::fs, so allowing the dir would only widen the fence.
4. Place seal — fixed. `PlaceSlot(Place)` has a private field and `become_remote` is its only writer, after the fence is armed. `PlaceSlot::default()` still lets code reset a remote window to Local. That is harmless: the fence is process-global and stays armed.

### New (minor, no blocker)
[minor] crates/vr-ide/src/place.rs:141 — `become_remote` does not clear a project replace row that is already open. If a local window has Replace in Project open when it turns remote (connect flow R28), Enter in the Replace field still reaches `request_preview` → `apply`. The fence stops the write in production, but the user sees a fence error instead of the notice. Fix: in `become_remote`, set `search.replace_mode = false` and drop `search.preview`. Or hand this to R28 as a switch step.

[minor] crates/vr-ide/src/place_tests.rs (place_remote_welcome_recent_row_opens_nothing_local) — `if let Some(r) = hit` makes the click assertion optional. If the welcome layout ever stops drawing the row, the test passes without testing anything. The red run shows the row is drawn today. Fix: `expect` the hit, or assert explicitly that the row is not drawn when `is_remote()`.

### Other local-only paths, same pattern
Searched again for direct calls next to the dispatchers. LocalOnly features covered: replace, recent workspace, workspace save, ssh tab, config/keymap/keys, recent files. The only remaining direct entry points are the AI bar "Changes" click, the AI tab menu, the account read in `/ai <tool>`, and the welcome Add-workspace picker. All four are in R25 and R28 scope (noted in round 0). `workspace.save_as` and `/ws save` have no other caller of `save_workspace` than the guarded `/ws save` (slash.rs:1057).

## Rule check R20
| Rule | Result | Evidence |
|---|---|---|
| AC-R17 | pass | the welcome click and both replace entry points refuse with the notice; tests place_remote_welcome_recent_row_opens_nothing_local, place_remote_replace_open_refuses_the_project_replace, place_remote_scope_switch_drops_the_file_replace_row (red fix1-red.log → green fix1-place.log 65 passed) |
| AC-R19 | pass | unchanged from round 0 |
| SEC-R8 | pass | every replace_mode setter and the welcome hit are guarded; PlaceSlot seal; completeness tests + unknown→LocalOnly unchanged |
| SEC-R27 (recents) | pass | unchanged writers gated; welcome click opens no local workspace |
| BASE-1 | pass | the round touches only the files the findings name |
| BASE-2 | pass | notice texts and rows unchanged |
| BASE-3 | pass | 3 new tests red before the fix |
| BASE-4 | pass | outputs quoted in the notes |
| BASE-9 | pass | refusal by default kept |
| BASE-10 | pass | place_, find/search/welcome, whole package |
| BASE-16 | pass | reuses place_allows and the table constants |
| BASE-23 | pass | setter grep + welcome arms (re-verified) |
| BASE-25 | pass | guard as written (fix1-guard.log) |
| BASE-38 | pass | rustfmt on changed files only |

APPROVED
