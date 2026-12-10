# BUG-ACCSW a manual AI account switch resets the session instead of keeping the current conversation
- Worktree: .worktrees/ai-switch-keep (branch team/ai-switch-keep, base 2f4f61b)

## Progress
- notes created
- read: the only manual entry path is the AI tab right-click menu (ai/tab_menu.rs `choose` -> `switch::to_account`). `/ai <tool> @acct`, the picker and the welcome account rows open NEW tabs by design; there is no slash/command switch. The manual switch already reuses the auto-switch steps (Pending/Ending -> start -> `run` with `spawn::Start::Id`), as BASE-16 asks.
- read: `to_account` carried the id only when `s.shared` (a flag set ONCE at the tab's first start, never refreshed) && `share_history(target)`; else a New conversation + info notice. When both proxies said yes but the transcript was not on disk, `--resume <id>` made claude exit "No conversation found" -> dead tab; the next Enter started a fresh conversation.
- probe (real claude 2.1.340, throwaway HOME + CLAUDE_CONFIG_DIR under qa-artifacts/BUG-ACCSW/live, no login, nothing of the user's read): unknown id -> "No conversation found with session ID: <id>" (lookup runs before auth); transcript reached through a symlinked `projects` -> found (claude goes on to "Not logged in · Please run /login"); transcript under ANOTHER project folder -> also found. claude resumes by id from any project folder of the account's history.
- BLOCKED-STEP (BASE-34): two probe commands were refused by the vr-ide roots hook (one with a command substitution, one listing the home folders); not retried another way; the probe was redone with literal paths inside qa-artifacts only.
- plan: decide the carry-over from the fact that matters (is `<id>.jsonl` reachable in the target account's history entry; read-only, bounded, in history.rs) instead of the stale flag; unknown for codex -> old rule.
- red: 2 new tests written first, run on the unfixed code -> both FAILED for the right reason (below).
- code: history::holds + switch::reachable, to_account decides by them; README switch paragraph updated.
- green: related run 144 passed / 0 failed (below).
- guard + remote_guard: queued through run-heavy, both exit 0 (below).
- self-review (COST-31) done, capability line added, rule table written.

## Root cause
The manual switch (tab menu -> `switch::to_account`) decided whether the conversation goes along from two proxies instead of the fact that matters:
1. `AiSession::shared`, a flag computed once when the tab's first run started (`spawn_kind_in` -> `share_history`) and never refreshed. Any transient "not shared" answer at that start (the account held elsewhere during its first migration: "in use; shared on a later start", "history changed meanwhile", "shared history folder changed meanwhile") left it false for the life of the tab, so every later manual switch dropped the id and started a NEW conversation, although a later start of the account had linked it and moved the transcript into the shared history, where the new account can open it.
2. The reverse: with both proxies true but the transcript not on disk (a conversation claude has not written yet), the switch passed `--resume <id>`; claude 2.1.340 then exits with "No conversation found with session ID: <id>", the tab is left dead, and Enter starts a fresh conversation with only "conversation id not known" — the silent reset of AC-3.
Not confirmed on the user's own accounts: their state and account folders may not be read (brief, D125), so which of the two the user hit is not known; both lead to the reported symptom and both are closed.

## Fix
- `crates/vr-ide/src/ai/history.rs`: `holds(history, tool, id) -> Option<bool>` — for claude, whether `<history>/<project folder>/<id>.jsonl` exists (one level, at most `MAX_PROJECTS` = 10 000 folders, names only, no file opened; an unreadable history holds nothing); `None` for codex (dated folders) or an id that is no canonical UUID. Matches what the real claude does (probe above: resume by id from any project folder, through the linked entry).
- `crates/vr-ide/src/ai/switch.rs`: `reachable(app, tool, to, id)` = `holds` on the target account's history entry (`<state>/accounts/<name>/projects`, or the tool's shared folder for its own config). `to_account` keeps the id when `reachable` says yes; when unknown (codex, no state folder) the old rule (`s.shared && share_history(target)`) applies. Otherwise New + the existing one notice `claude@<to>: new conversation; the old one stays on claude@<from>`. The tab keeps its name, folder and place (unchanged `run` path, as before). Docs of `to_account` and `Pending::id` updated.
- `README.md` (Accounts -> Switch) describes the rule.
- The automatic switch (`move_on`/`choose`) is unchanged: it already requires the target's history to be shared and keeps its own AC-20 notice; out of scope here (see Out-of-scope).

## Shared files
None: `ai/roots.rs` and `ai/mod.rs` (session start/restart) are not touched. The diff is `ai/switch.rs`, `ai/history.rs`, `ai_switch_tests.rs`, `README.md`.

## Tests added
- `ai_switch_tests::menu_switch_keeps_the_conversation_the_new_account_can_open` (AC-1, AC-2): tab started with `shared=false`, transcript in the shared history -> `--resume <id>` on the new account, same tab, name `mine@personal`, same root, same id, notice "switched from claude@work to claude@personal".
- `ai_switch_tests::menu_switch_without_a_reachable_transcript_starts_new_with_one_notice` (AC-3): id known, transcript gone -> no `--resume`/`--continue`, the run is live (no dead tab), mode New, exactly one "new conversation; the old one stays on claude@work" notice.
- `ai::history::tests::holds_finds_a_claude_transcript_by_id_in_any_project_folder` (unit of `holds`: other project folder, linked entry, missing id, missing history, a folder named like the file, codex -> None, bad id -> None).
- Test fake: `Env::open` now writes the conversation's transcript `<shared>/-proj/<id>.jsonl` for a claude tab opened with an id (a conversation under way has one, as with the real claude); `Env::transcript(id, there)` adds/removes it.

## Red -> green (BASE-3)
Red (unfixed code, `cargo test -p vr-ide --lib -- ai_switch_tests::menu_switch_`):
```
test ai_switch_tests::menu_switch_keeps_the_conversation_the_new_account_can_open ... FAILED
test ai_switch_tests::menu_switch_without_a_reachable_transcript_starts_new_with_one_notice ... FAILED
panicked at crates/vr-ide/src/ai_switch_tests.rs:3290:5:   (argv: --settings|...|--base| ACCT:personal  -> no --resume: conversation dropped)
panicked at crates/vr-ide/src/ai_switch_tests.rs:3319:5:   left: Continue  right: New   (resumed an id claude cannot find)
test result: FAILED. 4 passed; 2 failed; 0 ignored; 0 measured; 3248 filtered out
```
(The argv check of the second test was then made wrap-proof with `squeeze`, the row wraps on the 80-column screen; its failing assertion was the mode one either way.)
Green (fixed code, related set):
```
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=<target> cargo test -p vr-ide --lib -- ai_switch_tests ai::history:: ai::team_native_tests::team_start_account_switch ai::plugin_installs_tests::an_account_switch ai::plugin_installs_extra_tests place_audit
test result: ok. 144 passed; 0 failed; 0 ignored; 0 measured; 3111 filtered out; finished in 4.69s
```

## Guard and remote_guard (BASE-25)
```
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=<target> sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'
    Checking vr-ide v0.1.0 (.worktrees/ai-switch-keep/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 48.58s      -> guard exit=0, 0 warning/error lines
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=<target> cargo test -p vr-ide --test remote_guard
test result: ok. 25 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 686.89s   -> exit=0
```
<target> = .ai-dev-team/workspace/qa-artifacts/BUG-ACCSW/target; full logs: qa-artifacts/BUG-ACCSW/{red,green,guard,remote_guard}.log.
Formatter: `rustfmt --edition 2024` on the three changed .rs files only (BASE-38), before the guard.

## Live replay (BASE-37)
not verified live: no claude login exists in a throwaway HOME and the user's credentials may not be copied. What was run live instead: the real claude 2.1.340 binary in a throwaway HOME (probe in Progress) proving the two facts the fix relies on (resume by id through a linked history entry, from any project folder; "No conversation found" for an unreachable id). The reporter's steps (right-click the AI tab -> pick another account) are replayed by the two new tests through the same menu code (`tab_menu::open` + Enter -> `choose` -> `to_account`).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| resume on the new account | capabilities.md (switch.rs, tab_menu), `grep -n "fn to_account\|fn run\|fn restart_in"` | reused: the manual switch already runs the auto-switch steps (`Pending` -> `start` -> `run` with `spawn::Start::Id`); only its id decision changed |
| look inside an account's history | history.rs (the only module allowed to look in an account folder), `grep -rn read_dir crates/vr-ide/src/ai` | extended history.rs with `holds`; no new module |
| notice when not carried | switch.rs `run` manual branch | reused the existing "new conversation; the old one stays on …" notice |
| test fake | ai_switch_tests `Env`, `menu_choose`, `squeeze` | extended `Env::open` + new `Env::transcript` |

## New states
None: no new thread, job or cached value. `holds` is one synchronous bounded listing (≤ 10 000 names) on the UI thread at the moment of a manual switch, next to `share_history`, which already does file-system work there; a hung history folder would block as `share_history` already would.

## Self-review (COST-31)
- Correctness: id validated as a canonical UUID before it becomes a file name (no traversal); symlinked project folders and a symlinked transcript count as absent (conservative -> New + notice, never a refused `--resume`). codex keeps the previous rule (None -> `was_shared && shared`).
- Edge: transcript not yet written at the click -> New + notice (AC-3) instead of a dead tab; target history unreadable -> New + notice.
- Security: read-only; only the target account's history entry is listed, in history.rs; nothing opened or written.
- Tests: two menu-path tests (red first) + one unit test of `holds`; existing manual/auto switch tests unchanged except the fake now keeps a transcript for a conversation opened with an id.
- Nothing found to fix.

## Out-of-scope issues noticed
- The automatic switch (`move_on`/`choose`) still uses the start-time `AiSession::shared` flag for the session's own side; the same stale flag would make an auto switch start a new conversation (with its AC-20 notice). Candidate follow-up: reuse `switch::reachable` there.
- `AiSession::shared` is never refreshed after the first start (Enter restarts, restores of the same tab keep it).

## Shared files (merge route)
None touched: not `ai/roots.rs`, not `ai/mod.rs` (session start/restart). Merge after BUG-ROOTCWD needs no conflict handling from this side.

## Files changed
- crates/vr-ide/src/ai/switch.rs (to_account decision, `reachable`, docs)
- crates/vr-ide/src/ai/history.rs (`MAX_PROJECTS`, `holds`, unit test)
- crates/vr-ide/src/ai_switch_tests.rs (2 tests, `Env::open` transcript, `Env::transcript`)
- README.md (Accounts -> Switch)
- main tree (team file, not on the branch): .ai-dev-team/capabilities.md (AI tab menu line)

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: switch.rs, history.rs, ai_switch_tests.rs, README.md only; auto-switch gap written under Out-of-scope, not fixed |
| BASE-2 | pass | no API/contract change: `to_account` signature, notices and `Pending` shape unchanged |
| BASE-3 | pass | r0: two tests FAILED on the unfixed code, 144 passed after. r1: the two new tests FAILED under mutations (r1-red.log: history.rs:726 `Some(false)` vs `Some(true)`; ai_switch_tests.rs:3357 argv had `--resume|<ID>|`); green: to run at the gate (D-WS2-41) |
| BASE-4 | pass | r0 outputs above; r1 red output in Round 1 (qa-artifacts/BUG-ACCSW/r1-red.log); r1 green/guard/remote_guard: to run at the gate, commands listed in Round 1 |
| BASE-5 | pass | every cargo command through `$TEAM_BIN/run-heavy.sh`; nothing left running |
| BASE-6 | pass | code/comments/notes in English; comments say why (`was_shared`, `reachable`), no bug history |
| BASE-9 | pass | id checked by `usage::valid_session_id` before it becomes a file name (history.rs `holds`); read-only lookup |
| BASE-10 | pass | related set only (ai_switch_tests, ai::history, the two plugin/team switch tests, place_audit) + mapped guard and remote_guard; r1 ran only the 3 named tests (red proof) |
| BASE-11 | pass | no stash/checkout/restore/reset/branch switch; work only in .worktrees/ai-switch-keep |
| BASE-14 | pass | each compile ran as a background task and the turn ended; no sleep loops |
| BASE-15 | pass | stopped only my own task b61c8fv76 with TaskStop |
| BASE-16 | pass | Reuse table: the auto-switch resume path (`run` with `Start::Id`) reused; history.rs extended |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first; a progress line per step (Progress section) |
| BASE-20 | pass | README Switch paragraph rewritten to the new rule; capabilities.md line extended |
| BASE-22 | pass | `MAX_PROJECTS`/`PROJECT_NAME_MAX` beside `MAX_ENTRIES`/`MAX_DEPTH`; `holds_bounded` like `ensure_bounded`; tests in the `menu_switch_*` and `holds_*` families |
| BASE-23 | pass | the only manual entry path is the tab menu (searched: `grep -rn "to_account\|switch_now"`; `/ai @acct`, picker, welcome rows open new tabs); tests drive it through `tab_menu::open` + Enter |
| BASE-24 | pass | no git add/commit/stash; nothing staged |
| BASE-25 | pass | r0: guard exactly as written -> exit 0. r1: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` to run at the gate (D-WS2-41: no new cargo command) |
| BASE-32 | pass | D65 kept (switch at once, no question; New + notice when it cannot go along), D63 (named accounts only) and SEC-31 (never `--continue`) asserted in the new tests |
| BASE-34 | pass | two probe commands refused by the roots hook recorded as BLOCKED-STEP (Progress); not retried another way |
| BASE-35 | pass | USER rows below hold |
| BASE-37 | pass | not verified live (no claude login in a throwaway HOME); real claude 2.1.340 probe + menu-path tests instead (Live replay section) |
| BASE-38 | pass | `rustfmt --edition 2024` on the three changed .rs files only (r0 and r1) |
| BASE-46 | pass | r1: no code change after the red-proof compile except restoring the two mutated files (cmp identical to the copies); green/guard after the last change run at the gate |
| BASE-48 | pass | claude behaviour quoted from its real output ("No conversation found with session ID: …", "Not logged in · Please run /login") |
| BASE-49 | pass | claude's resume behaviour learned by running the intended commands on fixtures, not `--help` |
| BASE-51 | pass | r1 mutations started from copies qa-artifacts/BUG-ACCSW/{switch,history}.rs.r1, undone by cp back, `cmp` -> identical ("restored-identical") |
| BASE-54 | pass | build output only in qa-artifacts/BUG-ACCSW/target; probe HOME in qa-artifacts/BUG-ACCSW/live |
| COST-1 | pass | cargo runs through run-heavy.sh |
| COST-3 | pass | no polling; background tasks with notifications |
| COST-4 | pass | no full-suite run |
| COST-8 | pass | edits batched per file; reads grep-first after the leader checkpoint |
| COST-9 | pass | nothing left running: r0 runs completed, b61c8fv76 stopped; r1 red run bugq6twdu completed |
| COST-10 | pass | related set includes test files naming the changed code (`grep -rln "to_account\|menu_choose"`: ai_switch_tests, team_native_tests, plugin_installs(_extra)_tests) and place_audit (scans history.rs) |
| COST-13 | pass | probe files only under qa-artifacts/BUG-ACCSW/live |
| COST-16 | pass | full outputs in qa-artifacts/BUG-ACCSW/*.log; only summaries read |
| COST-26 | pass | related tests only |
| COST-31 | pass | Self-review section |
| COST-37 | pass | every compiler command through run-heavy with the brief's target dir |
| COST-38 | pass | r1 under D-WS2-41 (batch gate): no new cargo command after the rule came; tests for the gate listed in Round 1 `## Tests for the gate` |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings … vr-ide adapts instead" | pass | no write outside the repo's worktree and qa-artifacts; the new check only lists the account's history entry |
| USER-13 "vr-ide code is the primary decision maker" | pass | whether the conversation goes along is decided by code (`switch::reachable` / `history::holds`), nothing asked |
| USER-20 "Rust builds never run in parallel and never per task … ONE queued compile" | pass | one queued compile at a time through run-heavy (heavy_slots 1): red, green, guard, remote_guard as the brief's Commands list |
| USER-21 "README, docs, code comments, tests, test data … never name the user's other projects, customers, hosts, key files, accounts" | pass | names used: `work`, `personal`, `mine`, `-proj`, `-other-folder` only |
| AC-1 | pass | `menu_switch_keeps_the_conversation_the_new_account_can_open`: argv `--resume|<id>|`, same id after |
| AC-2 | pass | same test: one tab, label `mine@personal`, same root |
| AC-3 | pass | `menu_switch_without_a_reachable_transcript_starts_new_with_one_notice` + r1 `menu_switch_to_an_account_that_keeps_its_own_history_starts_new_with_one_notice` (target entry links elsewhere): no `--resume`/`--continue`, live run, mode New, exactly one notice |
n-a: BASE-7 (no commit asked) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-12 (nothing written to another repository) · BASE-13 (no untracked file of the user deleted; only own qa-artifacts) · BASE-21 (no secret in any output) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared database, app data or container) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser session, outward write or credential) · BASE-33 (no other system's state relied on) · BASE-36, BASE-55 (no app scope or screen change) · BASE-39 (no schema) · BASE-42 (no test-runner setting changed) · BASE-43 (no access rule) · BASE-44 (no client fake adapter) · BASE-45 (ACs come from the brief/board row; spec text owned by the leader) · BASE-47 (no computed value fixed) · BASE-50 (not a verifier) · BASE-52 (no request closed by a decision) · BASE-53 (no stored last-known value) · COST-2, COST-5, COST-6, COST-7 (no UI check, browser or audit) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flake) · COST-30 (reviewer rule) · COST-39 (no leaked process reported by run-heavy)

DONE

## Round 1
### Progress
- read: review_BUG-ACCSW.md (1 major, 2 minor), round-0 notes, QC S1..S4; worktree at 61a8c85, clean
- code: history::claude_project + holds(…, root) looks in the root's folder first (holds_bounded for the cap); switch::reachable passes the tab root; new menu test (target entry links elsewhere); stale comment reworded; rustfmt on the 3 files
- red proof: files copied to qa-artifacts/BUG-ACCSW/{switch,history}.rs.r1; mutations: reachable looks in the shared folder; no root-folder lookup
- red proof run (started before D-WS2-41 arrived; allowed to finish): both new tests FAILED for the right reason; mutated files restored, cmp identical
- D-WS2-41 received: no further cargo command; green, guard and remote_guard listed below as `to run at the gate`

### Findings
1. [major] fixed — `ai_switch_tests::menu_switch_to_an_account_that_keeps_its_own_history_starts_new_with_one_notice`: `<state>/accounts/personal/projects` is made a link to another folder (`ensure` leaves it: ELSEWHERE), the transcript stays in the shared history (asserted present). Through the tab menu (`menu_choose`): no `--resume`, no `--continue`, live run, mode `New`, exactly one `claude@personal: new conversation; the old one stays on claude@work`, the link left as found, the transcript kept. Mutation proof: `reachable` looking in `history_dirs["claude"]` (the shared folder) -> the test FAILED (argv had `--resume|<ID>|`).
2. [minor] fixed — the second half of `menu_switch_without_an_id_starts_new_on_the_chosen_account`: comment now says what decides (a known id with no transcript in any history, since that tab was opened without one); the misleading `shared = false` line removed (the flag no longer decides; the unshared-target case is finding 1's test).
3. [minor] fixed — `history::holds(history, tool, id, root)` first looks at claude's folder for the tab's root by name (`claude_project(root)`: every char other than an ASCII letter/digit -> `-`, one per UTF-16 unit; `None` past 200 chars, which claude hashes, or a non-UTF-8 path) — one lstat pair, no listing; only on a miss the bounded listing (`MAX_PROJECTS`) runs, as before. `switch::reachable` passes the session's `root` (the folder the run starts in, mod.rs `spawn_kind_in`). Naming checked against the round-0 real claude 2.1.340 probe folders (`/…/.ai-dev-team/…` -> `-…--ai-dev-team-…`). Test `ai::history::tests::holds_looks_in_the_folder_of_the_root_first`: names (dots, underscores, é, emoji, too long -> None); found with a listing cap of 0 (`holds_bounded(…, 0)`) in the root's folder; another root's folder not found at cap 0 but found by `holds`; a long root found by the listing; the root's folder as a symlink not followed. Mutation proof: without the root-folder lookup -> FAILED at history.rs:726 (`Some(false)` vs `Some(true)`).
- Reviewer's "uncertain" (stale same-id copy after a CLASH) not filed and not changed.

### Files changed (round 1)
- crates/vr-ide/src/ai/history.rs (`PROJECT_NAME_MAX`, `claude_project`, `holds(…, root)` -> `holds_bounded`, unit test updated + new test)
- crates/vr-ide/src/ai/switch.rs (`to_account` keeps `root`; `reachable(…, root)`; doc)
- crates/vr-ide/src/ai_switch_tests.rs (new menu test; comment of the existing test)
- README.md unchanged: its Switch text ("the conversation's transcript is in that account's history") still holds.

### Red (round 1, mutations, before D-WS2-41)
```
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=<target> cargo test -p vr-ide --lib -- ai_switch_tests::menu_switch_to_an_account ai::history::tests::holds_
test ai::history::tests::holds_looks_in_the_folder_of_the_root_first ... FAILED
test ai::history::tests::holds_finds_a_claude_transcript_by_id_in_any_project_folder ... ok
test ai_switch_tests::menu_switch_to_an_account_that_keeps_its_own_history_starts_new_with_one_notice ... FAILED
panicked at crates/vr-ide/src/ai/history.rs:726:9:  left: Some(false)  right: Some(true)
panicked at crates/vr-ide/src/ai_switch_tests.rs:3357:5:  ARGV:--settings|…|--base|--resume|0f8e2c1a-7b3d-4e5f-9a1b-2c3d4e5f6a7b| ACCT:personal
test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 3254 filtered out
```
Mutations (from copies qa-artifacts/BUG-ACCSW/{switch,history}.rs.r1): switch.rs `reachable` -> `holds(app.ai.history_dirs.get(tool)?, …)`; history.rs `if false && claude_project(root)…`. Restored with cp, `cmp` identical. The same compile built the round-1 tests and code (only those two lines differed), so the tree compiles; it was not compiled again after the restore.
unverified: tree not compiled since the restore of the two mutated lines (green not run, D-WS2-41).

## Tests for the gate
To run at the gate (green expected for all):
- `ai_switch_tests::menu_switch_to_an_account_that_keeps_its_own_history_starts_new_with_one_notice` — finding 1, AC-3 (red proven above).
- `ai::history::tests::holds_looks_in_the_folder_of_the_root_first` — finding 3 (red proven above).
- `ai::history::tests::holds_finds_a_claude_transcript_by_id_in_any_project_folder` — updated to the new signature (passed in the red run).
- `ai_switch_tests::menu_switch_without_an_id_starts_new_on_the_chosen_account` — finding 2 (comment + removed flag line).
- QC S1..S4 paths: `menu_switch_keeps_the_conversation_the_new_account_can_open`, `menu_switch_without_a_reachable_transcript_starts_new_with_one_notice` and the rest of `ai_switch_tests`.
Commands (to run at the gate, each through run-heavy, CLAUDE*/CODEX*/VR_IDE* scrubbed):
```
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-ACCSW/target cargo test -p vr-ide --lib -- ai_switch_tests ai::history:: ai::team_native_tests::team_start_account_switch ai::plugin_installs_tests::an_account_switch ai::plugin_installs_extra_tests place_audit
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-ACCSW/target sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/BUG-ACCSW/target cargo test -p vr-ide --test remote_guard
```
Expected: related run 146 passed / 0 failed (round 0: 144 + 2 new); guard exit 0; remote_guard 25 passed.

## New states (round 1)
None: no thread, job or cached value. The root-folder lookup is one more synchronous name lookup before the existing bounded listing; a hung history folder blocks it as the listing (and `share_history`) already would.

## Self-review (round 1, COST-31)
- `claude_project` output holds only `[A-Za-z0-9-]`, so `history.join(name)` cannot leave the history folder; the id stays gated by `valid_session_id`.
- Same symlink rule on both paths (root folder and listing): a linked project folder or transcript counts as absent -> New + notice, never a refused `--resume`.
- A root claude names differently (a hashed long name, a different cwd) only falls back to the listing: no behaviour lost versus round 0.
- Rows updated in the Rule compliance table above (each ID once): BASE-3, BASE-4, BASE-10, BASE-22, BASE-25, BASE-38, BASE-46, BASE-51, COST-9, COST-38 (moved from n-a), AC-3.

DONE
