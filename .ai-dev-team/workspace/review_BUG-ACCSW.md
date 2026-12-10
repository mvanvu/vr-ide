# Review BUG-ACCSW (commit 61a8c85, branch team/ai-switch-keep)

Tools used: Read, Bash (git show / git grep / grep, read-only), Skill, Write (this file).

## Findings

[major] crates/vr-ide/src/ai_switch_tests.rs:3309 — no test covers a target whose own history entry lacks a transcript that the shared folder has
Scenario: the transcript `<shared>/-proj/<id>.jsonl` exists, and the target's `accounts/personal/projects` is not the shared link (a link elsewhere, a clash, or `IN_USE`). Only `reachable` looking in the target's own entry (switch.rs:1037) prevents `--resume <id>`, which claude would refuse, leaving a dead tab. Neither new test checks this: `menu_switch_without_a_reachable_transcript_…` deletes the transcript outright, so it would still pass if `reachable` looked in `history_dirs["claude"]` (the shared folder) instead of the account entry. The holds unit test only checks the helper, not the path `reachable` builds. The behavior that changed is not covered by any test.
Fix: add a menu-path test. Before the switch, make `<state>/accounts/personal/projects` a link to some other temp folder (so `ensure` returns `ELSEWHERE`) and keep the transcript in the shared folder. Assert there is no `--resume` and no `--continue`, the mode is `New`, and the "new conversation; the old one stays on claude@work" notice appears exactly once.

[minor] crates/vr-ide/src/ai_switch_tests.rs:3251 — stale premise in an existing test
Scenario: the comment "An unshared history cannot be resumed elsewhere either" and the line `shared = false` no longer drive the result. The case now passes only because that tab was opened without an id, so `Env::open` wrote no transcript. A reader would believe the flag is still what is being tested.
Fix: reword the comment to "no transcript reachable from the target", or make the case the unshared-target test from the finding above.

[minor] crates/vr-ide/src/ai/history.rs:190-201 — linear scan on the UI thread when the project folder is known
Scenario: with N project folders, a click runs one `readdir` plus up to N `lstat` calls on the UI thread. That is milliseconds on a local disk but can be seconds on NFS. Past 10 000 entries (in `readdir` order), the transcript's folder may never be checked: the result is false and the switch starts New with the notice, even though claude could open the conversation.
Fix: first check `<history>/<sanitised root>/<id>.jsonl` (the tab's root is known), and fall back to the bounded scan only for long or hashed folder names. Or document the cap in the README.

Uncertain (not filed): when a migration `CLASH` leaves the target account unshared but holding an older `<id>.jsonl` with the same id, `holds` says true and the switch resumes the stale copy. Before this change it started New with the notice. This needs a duplicated id, which only a manual copy of folders creates. Not seen in config.

## Security (focus items)
- Building the path in `holds`: the id is gated by `valid_session_id`: 36 bytes, lowercase hex with hyphens only, so no `/`, `.` or NUL can get into the name. `entry` is a fixed map, and the account name passed `for_tool` before `path_of`. No traversal.
- Symlinks: `read_dir` follows the account's `projects` link, as claude does. Project folders that are symlinks are skipped (`DirEntry::file_type` does not follow them), and a transcript that is a symlink counts as absent. Both fail safe: the switch starts New with the notice. Only names are read and nothing is opened or written (USER-4).
- Codex and `None`: `holds` returns `None`, so the old rule `was_shared && shared` applies. For claude, `None` can only happen when `state_dir` is missing, and `to_account` already returns an error earlier in that case.
- Remote sessions: the tab menu shows no account rows for them (tab_menu.rs:208, 240), so `reachable` never looks in local history for a remote id.

## Diagnosis
Both mechanisms can happen in the code. `AiSession::shared` is set only by `spawn_kind_in` (mod.rs:1173) and by a completed switch (switch.rs:1428). `restart_in` and restore never refresh it. Claude reports `session_id` before any transcript exists. The fix closes both. It is still not confirmed that either one is what the user hit. If the user's target account shows "history not shared (…)", the switch still starts New by design (D65), so the report would come back. The leader should ask whether that warning appeared.

## Files read
- crates/vr-ide/src/ai/switch.rs — read (diff, `to_account`, `reachable`, `start`, `run`)
- crates/vr-ide/src/ai/history.rs — read (diff, `entry`, `ensure`/`link`)
- crates/vr-ide/src/ai_switch_tests.rs — read (diff, plus the neighbouring `menu_switch_*` tests)
- README.md — read (Accounts → Switch)
- Followed: ai/mod.rs (`session_id`, `started`, `share_history`, `spawn_kind_in`, `restart_in`), ai/usage.rs (`valid_session_id`), ai/tab_menu.rs (`open`, `switch_now`)

## Rule check BUG-ACCSW
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | `reachable` decides the id (switch.rs:984-985). Test `menu_switch_keeps_…` asserts `--resume|<id>|` with `shared=false` |
| AC-2 | pass | `run` keeps `root` and `name` (switch.rs:1374, 1416-1443). The test asserts one tab, `mine@personal` and the same root |
| AC-3 | pass | when the transcript is unreachable, `run` starts New and gives one `info` (switch.rs:1454-1457). The test counts exactly one notice. See the major finding for the missing unshared-target case |
| BASE-3 | pass | red/green in the notes: both new tests failed on 2f4f61b, 144 passed after |
| BASE-13 | pass | `holds` only reads names. The switch adds no move or delete; the migration in `share_history` predates this change |
| BASE-16 | pass | reuses `Pending`, `advance`, `start`, `run`, `Start::Id`, the manual notice, history.rs, and `valid_session_id` |
| BASE-20 | pass | README Switch paragraph matches the code |
| BASE-23 | pass | `git grep to_account\|switch_now`: the only caller is tab_menu.rs:372/441. There is no slash, status-bar or palette switch (`switch::command` is autoswitch on/off) |
| USER-4 | pass | no writes. `read_dir` and `lstat` touch only the target's history entry |
| USER-13 | pass | `reachable`/`holds` decide in code; the model is not asked |
| USER-21 | pass | names used: work, personal, mine, -proj, -other-folder |


Round 0 verdict: CHANGES_REQUESTED

## Re-check round 1
Scope: `git diff 61a8c85 ff5be26` (history.rs, switch.rs, ai_switch_tests.rs), read in full. Judged by reading: under D-WS2-41 the green run, guard and remote_guard happen at the batch gate. The red mutation runs (r1-red.log, quoted in the notes) failed for the right reasons.

1. [major] test for a target that is not shared — **closed**. `menu_switch_to_an_account_that_keeps_its_own_history_starts_new_with_one_notice` (ai_switch_tests.rs:3335) links `accounts/personal/projects` to another folder, so `ensure` returns ELSEWHERE. It asserts the transcript is in the shared folder, then drives the switch through `menu_choose`. It checks: no `--resume` or `--continue`, a live run, mode New, exactly one notice, the link left as found, and the transcript kept. With the mutation where `reachable` looks in the shared folder, the argv held `--resume|<ID>|`, so the test pins the behaviour that changed.
2. [minor] stale comment — **closed**. The comment at ai_switch_tests.rs:3251 now names what decides the case, and the misleading `shared = false` line is gone.
3. [minor] linear scan on the UI thread — **closed**. `holds_bounded` (history.rs:209-245) first does one lookup in `claude_project(root)` and lists the project folders only when that misses. A wrong guess of claude's folder name costs nothing: a hit still needs a real `<id>.jsonl` file under a real (non-symlink) folder, and a miss falls back to the bounded listing as before. `claude_project` emits only `[A-Za-z0-9-]` (one dash per UTF-16 unit, matching claude's JS regex), so `history.join(name)` cannot leave the history folder. The symlink rule is the same on both paths. The new test `holds_looks_in_the_folder_of_the_root_first` covers the root lookup with a listing cap of 0, the fallback, a long root and a symlinked root folder. Removing the root lookup fails it at history.rs:726.

No new defects in the round's diff. The earlier "uncertain" note (a stale copy with the same id after a CLASH) still stands and is not filed.

### Rule rows changed
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | the unshared-target case is now pinned by the menu-path test (ai_switch_tests.rs:3335), with its mutation proof |
| BASE-3 | pass | round-1 red: both new tests failed under the mutations (history.rs:726; argv `--resume|<ID>|`). Green is deferred to the batch gate (D-WS2-41) |

APPROVED
