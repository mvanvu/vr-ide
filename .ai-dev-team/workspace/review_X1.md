# Review X1 (team/x1 0b7d68f8)

Tools available: Read, Bash (read-only git/grep), Write (team files), Skill, SendMessage, SubagentHandback.

## Findings

[minor] crates/vr-ide/src/git.rs:1553-1570 (fs_event) — every file event under a root counts as a status change, ignored build output included
Scenario: a `cargo build` writing under an ignored `target/` in a big repo, with the watcher reporting those paths → `status.changed()` on each event → one status request every STATUS_MAX_WAIT (2 s) for as long as the build runs. The lane coalesces to one running plus one queued request, so there is no storm, but a slow repo runs status back to back.
Fix (optional): skip events whose path `Status::is_ignored` already says is ignored, or only count events outside `.git`/ignored folders. Not required for approval.

[minor] crates/vr-ide/src/git.rs (Pending::Status arm) — a truncated status (`Status::truncated()`, output cap hit, entries empty) is drawn as "no changes": no tint, no dots, no hint
Scenario: huge repo over the output cap → explorer looks clean. Matches X1a's contract (answer, not error); a user cannot tell it from clean. Fix (optional): leave decorations off and note it as a follow-up, or show a dim marker in the status line.

[minor] crates/vr-ide/src/ui/explorer.rs:~170 — the badge on the focused cursor row uses the selected-row foreground, not `dim`
Scenario: REQ 1 says dim letter; on the focused row the letter is full-contrast. Defensible for contrast (kind colours do the same) and the developer states it; no change needed unless the design owner wants it dim.

## Checked, no defect
- Debounce 300 ms / max wait 2 s: `schedule_status` restarts `quiet_since` per new event, `dirty_since` caps the wait; asks at once when the roots differ (tree loaded, root added or removed).
- Answer ordering: `StatusTrack::take` drops `id < shown_id`; Superseded/ShutDown answers are skipped before the match; mutation-tested per notes.
- Repo removal: status lives in `RepoEntry`; `row_git` goes through `serial_for`, so a removed root never draws.
- Retry on timeout: `ReadKey::Status`; the last answer is kept while a retry is due, `asked = None` re-asks at once, cleared after RETRY_TRIES; `.git` events reset tries.
- No UI-thread status work: requests go to the worker lane; render only does hash lookups (`by_path`, `changed_dirs`, `ignored` ancestors).
- SSH: `row_git_at` uses the place's own git (remote exec); a test covers it.
- Rendering: tints (warning / git_name_ok / git_name_error / dim), folder name colour unchanged (D-UX3-8), folder `●`, badge dropped before the name is cut (`BADGE_CELLS`), no letter on ignored files. Contrast test covers both depths (4.5 on the explorer, 3 on the selection).
- `GIT_OPTIONAL_LOCKS=0` is set in vr-git, so the status read does not touch `.git/index` and cannot re-trigger itself.

## Files read
crates/vr-ide/src/git.rs (diff plus fs_event, serial_for, request, drain_responses, retry), crates/vr-ide/src/ui/explorer.rs (diff plus the style block), crates/vr-ide/src/theme.rs and theme/palette.rs (diff), crates/vr-git/src/status.rs (folder_changed, get), crates/vr-git/src/worker.rs (coalescing), crates/vr-git/src/cmd.rs (env), .ai-dev-team/workspace/04_dev_X1.md. Tests were read only through the notes' list (not opened).

## Rule check
| rule | result | evidence |
|---|---|---|
| Status plumbing (debounce, order, removal, retry, SSH) | pass | schedule_status, StatusTrack::take, ReadKey::Status, row_git_at |
| No status work on the UI thread / no request storm | pass | worker lane coalesces; minor note on ignored-dir events |
| REQ 1 tints + dim letter badge | pass | git_tint, badge_of; focused row keeps selected-row colours (minor) |
| REQ 2 folder dot, name colour kept (D-UX3-8) | pass | FolderChanged -> no tint, `●` |
| Narrow width: badge before name cut | pass | badge filter on text width + BADGE_CELLS |
| Contrast git_name_ok / git_name_error | pass | theme test in both depths |
| design_taste / USER-21 | pass | quiet letters and one dot, accents carry status only |
| GOLDEN | pass | notes: no snapshot changed |

APPROVED X1

## Re-check (quick pass 1)
Diff read: eac4b73f (git.rs fs_event and StatusTrack::take, explorer_git_tests.rs), plus Status::is_ignored in crates/vr-git/src/status.rs:142 and the Pending::Status arm in git.rs (~1810).

Earlier minors:
- Minor 1 (ignored events ask for status): closed. git.rs fs_event skips `status.changed()` when `Status::is_ignored(rel)` is true on the drawn answer. Worker invalidation and `forget_path` still run.
  - Tracked files in a folder whose name matches an ignore pattern are not hit. git never lists a tracked file as ignored. `is_ignored` only matches an ignored entry or an ignored ancestor folder, and a folder holding tracked files is listed per file.
  - Newly un-ignored files are not hit. Un-ignoring means editing `.gitignore`, a tracked non-ignored path whose event still asks. An exclude or index change arrives as a `.git` event, which is never ignored.
  - With no drawn answer (`shown` None), the event counts as before.
- Minor 2 (truncated drawn as clean): closed. `take` refuses a truncated answer and does not advance `shown_id`, so a later complete answer with a higher id is still drawn. A kept stale answer refreshes on the next file or `.git` event, which re-asks. With no earlier answer nothing is drawn, as before. The `D? (X1)` choice (keep the last answer) fits D-UX4-17.
- Minor 3 (badge contrast on the unfocused selected row): skip reason holds. 3.82 / 3.32 meets 3:1, it is LOW, and raising it costs a new token or the dim tone.

New findings: none. One remark, not a finding: if a repo grows past the output cap after a good answer, the old tints stay until it shrinks, and the status filter keeps using the old ignored set. The user sees an old answer, not a clean-looking one, which is the intended trade.

Tests: `events_under_ignored_output_never_ask_for_status` fails on the old code (it counts status requests, with a tracked-file control). `a_truncated_status_is_not_drawn_as_clean` uses a real truncated status and fails on the old code, since `take` would return true. Red proof is in the notes.

## Rule check
| rule | verdict | evidence |
|---|---|---|
| BASE-9 | pass | git.rs `take`: truncated is kept, not drawn as clean; the failure and timeout arms are unchanged |
| COST-26 | pass | explorer_git_tests.rs, both new tests tied to the two fixes, red proof in the notes |
| REQ 1/2 unchanged | pass | no render or theme change, no snapshot change; tracked and un-ignored events still ask |
| USER-22 / USER-21 | pass | no UI text or visuals changed |

APPROVED X1
