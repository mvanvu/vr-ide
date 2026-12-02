# AW-2 — away mode catches the user's absence and questions at the end of a turn (USER-19, D174)

Worktree `.claude/worktrees/aw2`, branch `team/aw2` from master c6f37ae.

Scope (brief + leader correction): (A) auto-away on user idle; (B) fixtures for the installed
claude's permission dialog shapes; (C) Stop hook + PTY fallback for a plain-text question.

## Progress
- read AW-1 (`crates/vr-ide/src/ai/away.rs`), its tests, cli.rs flag, D174, USER rules.
- installed claude: `/home/rainy/.local/share/claude/versions/2.1.333` (read with grep -a only).
- (session 2) read WIP commit 41877fe: away.rs (auto-away, Stop hook in settings, screen ask-nudge,
  counts stopped/passed/auto in the state file), away_stop.rs (detector, transcript tail, cap,
  stop hook), cli flag, main dispatch, event_loop input hook, vr-config settings. Missing: i18n keys,
  tests, dialog fixtures, compile check.
- installed claude on this machine is 2.1.334 (`/home/vu-dev/.local/share/claude/versions/2.1.334`,
  grep -a only). Confirmed in its bundle: Stop hook input `{hook_event_name:"Stop",
  stop_hook_active, last_assistant_message?}`, hook output `decision: "approve"|"block"`, `reason`.
  Dialog shapes read from it: file-action question `Do you want to <make this edit to|create|
  overwrite|write to> <file>?`, `Do you want to proceed?` (Bash, MCP tool), `Called as "x". Do you
  want to proceed?` (MCP skill), `Use skill "x"?`, WebFetch `Do you want to allow Claude to fetch
  this content?`, sandbox `Do you want to allow this connection?`, plan `Claude has written up a
  plan and is ready to execute. Would you like to proceed?` (title `Ready to code?`), EnterPlanMode
  title `Enter plan mode?` (choices `Yes, enter plan mode` / `No, start implementing now`, no
  question above them), Claude in Chrome title `Claude in Chrome wants to <x> on <site>` (choices
  `Allow` / `Always allow …` / `Deny (esc)`), feedback-input rows `Yes` / `No`. Computer-use
  `Allow for this session` / `Deny, …` is macOS only (not fixtured).
- compile errors fixed (away.rs `app.t(..).to_string()`, the two-hook `edit_settings` signature in
  ai_away_tests.rs and ai/roots_tests.rs — roots_tests.rs touched only for that call).
- detector: accept `Yes|Allow`, decline `No|Deny` as whole first words (so `Not now` never counts as
  a decline), question also anywhere-`Do you want to proceed` / `Would you like to proceed`,
  `Use skill`, and a title rule (`TITLES`, within 16 rows, no input row or `●` between).
- i18n en+vi: away.status_auto, auto_on, stopped_tail, passed_tail, asked, passed.
- tests written: src/ai_away_dialog_tests.rs (15 shapes + negatives + chrome e2e),
  src/ai_away_stop_tests.rs (detector en/vi, transcript, screen turn, cap, hook answer, cli),
  src/ai_away_auto_tests.rs (auto away, two windows, screen nudge + cap + summary),
  tests/away_hook.rs (binary Stop hook), vr-config tests/config.rs (setting range).
- related run 1 (`cargo test -p vr-ide --lib -- ai::away ai_away`, log qa-artifacts/AW-2/related1.log):
  47 passed, 1 failed `input_in_another_window_counts_and_ends_auto_away_there_too` — real bug:
  `input_elsewhere` ignored the mark file's first appearance after a look that found none. Fixed in
  away.rs (`mark_looked` set on every look). related2.log: ai_away_auto_tests 7 passed.
- red proofs (copies in qa-artifacts/AW-2/*.green, restored with cp + cmp "restored"): red1.log —
  titled_above→false, starts_word→starts_with, auto_tick disabled, ask_nudge cap removed, decide cap
  removed: 10 targeted tests FAILED (shapes, negatives, chrome e2e, 3 auto, nudge cap, stop cap,
  hook count, unreadable-state cap). red2.log — ASK_VI disabled: vi detector test FAILED.
- docs/commands.md "Away mode": dialog shapes, Stop hook + cap, auto away, return summary.
- capabilities.md: AW-2 line appended.
- gate started (background): guard.log, lib.log, itests.log, config.log in qa-artifacts/AW-2.
- LEFT: read the gate logs, write the Rule compliance table, run rule-checks notes-table, hand back.
  Known reds owned by FL11 (not mine): remote_ai_tests::*, remote_file_tests::remote_file_link_
  prompt_in_vietnamese_at_80x24, cleanup::tests::procscan_sees_a_process_whose_cwd_is_under_a_folder,
  recovery::tests deferred_panics…/worker_panic….

## Session 3
- read gate logs: guard red on fmt (tests/away_hook.rs), lib 11 red: 8 known FL11 reds + 3 mine:
  i18n_tests x2 (`ai/away.rs` status_text passed a non-literal key) and place_audit (new
  `ai/away_stop.rs` disk calls unlisted). Removed the stray `.snap.new` the known-red vi snapshot
  test wrote into the worktree.
- fixed: status_text uses literal `app.t("away.status_auto")` / `app.t("away.status")`;
  `ai/away_stop.rs` added to place_audit_tests' local-only list with its reason (runs only in the
  `--ai-away-stop-hook` process of a local session); rustfmt on the changed files; fmt --check ok.
- doc comment of `away::dialog` pointed at the fixture file `ai_away_dialog_tests.rs`.
- related3 (`cargo test -p vr-ide --lib -- away i18n_tests place_audit`): 90 passed, 0 failed.
- gate 3 (logs guard3/lib3/itests3/config3.log): guard ok; lib 2877 passed, 8 failed (7 known FL11
  reds + `ai::changes_tests::sec12_revert_races_a_writer_in_place_on_a_link`); itests: away_hook 4 ok,
  no_vr_team 2 ok, hook_roots 8/9 (torn-file race test). Rerun once each (rerun3.log): hook_roots
  9 passed; sec12 failed again.
- not mine: crates/vr-ide/src/ai/changes_tests.rs — `round 47: the newest version …/outside/v3 is
  nowhere` (ai/changes.rs and its tests are not in this task's diff; a writer race test).
- the known-red vi snapshot test writes `src/snapshots/…remote_file_link_prompt_vi_80x24.snap.new`
  into the worktree on each full run; removed after each run (created by this task's runs).

## Files changed
(task diff `git diff c6f37ae` in the worktree: committed WIP 41877fe + uncommitted)
- crates/vr-config/defaults/settings.toml, crates/vr-config/src/settings.rs — `ai.auto_away`
  (on), `ai.auto_away_minutes` (10, range checked).
- crates/vr-config/tests/config.rs — `ai_auto_away_defaults_and_range`.
- crates/vr-ide/src/ai/away.rs — auto away (`user_input`, `auto_tick`, input mark across
  windows, `away (auto)` status), Stop hook in the away settings (`edit_settings` takes both
  hooks), dialog shapes of claude 2.1.334 (`Allow`/`Deny`, `TITLES`, `Use skill`, proceed rows),
  screen fallback `ask_nudge` (idle prompt + asking turn → NUDGE_STOP + Enter, cap 3 / 10 min),
  `stopped`/`passed`/`auto` in the state file, return summary tails.
- crates/vr-ide/src/ai/away_stop.rs (new) — pure detector `asks_the_user` (en + vi),
  `last_assistant_text`, `screen_turn`, cap `decide` + `ai-away.stops`, `stop_answer`,
  `run_stop_hook`.
- crates/vr-ide/src/ai/mod.rs, cli.rs, main.rs — `--ai-away-stop-hook <state>` dispatch.
- crates/vr-ide/src/event_loop.rs — key/paste/mouse input calls `away::user_input`.
- crates/vr-ide/src/app_tests.rs, ai/roots_tests.rs, ai_away_tests.rs — the two-hook
  `edit_settings` call; ai_away_tests settings expectations.
- crates/vr-ide/src/ai_away_auto_tests.rs, ai_away_dialog_tests.rs, ai_away_stop_tests.rs (new),
  lib.rs (mods).
- crates/vr-ide/src/i18n/en.toml, vi.toml — away.status_auto, auto_on, stopped_tail, passed_tail,
  asked, passed.
- crates/vr-ide/src/place_audit_tests.rs — `ai/away_stop.rs` in the local-only list.
- crates/vr-ide/tests/away_hook.rs — the real binary as the Stop hook.
- docs/commands.md — Away mode: dialog shapes, Stop hook + cap, auto away, return summary.

## Entry paths (BASE-23)
- away on by the user (AW-1 toggle) and by auto away (`auto_tick`); off by user input in this
  window (`user_input`) and in another window (`input_elsewhere`): ai_away_auto_tests (7).
- a question at the end of a turn: Stop hook in-process (`stop_answer`, ai_away_stop_tests) and as
  the real binary (`tests/away_hook.rs`); the PTY fallback for a session without the hook
  (`a_session_without_the_stop_hook_gets_the_nudge_within_the_cap`).
- dialogs: each claude 2.1.334 shape (`every_permission_dialog_shape_of_the_installed_claude_is_found`),
  negatives, Chrome dialog refused end to end.

## Commands run
- `cargo test -p vr-ide --lib -- away i18n_tests place_audit` → related3.log:
  `test result: ok. 90 passed; 0 failed; 0 ignored; 0 measured; 2810 filtered out`
- guard: `$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace
  --all-targets -- -D warnings'` → guard3.log: `Finished dev profile … in 2m 58s`, guard_exit=0
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib` → lib3.log:
  `test result: FAILED. 2877 passed; 8 failed; 15 ignored` — failures: cleanup procscan,
  remote_ai_tests x5, remote_file vi 80x24 (known FL11), ai::changes_tests sec12 (not mine, above).
- `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide --test away_hook --test hook_roots --test
  no_vr_team` → itests3.log: away_hook 4 ok, hook_roots 8/1 (rerun: 9 passed), no_vr_team 2 ok.
- `cargo test -p vr-config` → config3.log: 45 + 32 + 8 passed, 0 failed.
- red proofs (session 2): red1.log `FAILED. 12 passed; 10 failed` with titled_above→false,
  starts_word→starts_with, auto_tick disabled, ask_nudge cap removed, decide cap removed; red2.log
  ASK_VI disabled → `turns_that_ask_the_user_are_found_in_vietnamese … FAILED`. Mutations from
  copies `*.green`, restored with cp + cmp.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| away state file, lock, private write, nofollow | AW-1 `ai/away.rs` | reused `with_lock`, `write_private`, `nofollow`, `saved_of`, `add` |
| session settings with vr-ide hooks | `away::edit_settings`, `usage::SessionFiles` | extended to carry PreToolUse + Stop |
| dialog reader and Esc/nudge state machine | `away::dialog`, `away::next`, `Watch` | extended; fallback reuses `Watch` |
| idle prompt check | `away::idle`, `footer_idle` | reused for `ask_nudge` |
| hook binary entry | `--ai-away-hook` in cli.rs/main.rs | same pattern for `--ai-away-stop-hook` |

## Self-review (COST-31)
Checked over the diff: input bounded (hook stdin 1 MiB, transcript tail 512 KiB, stops file 64 KiB),
links not followed, transcript path must be absolute; loop cap in both the hook and the screen
fallback; a hooked session is not also nudged on screen; auto away never turns off the user's own
away (USER-9); remote windows get no state path (input mark skipped). No finding left open.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff `git diff c6f37ae --stat`: 18 files, all away mode / its tests / its settings and docs |
| BASE-2 | pass | Stop hook I/O per claude 2.1.334 bundle: input `stop_hook_active`, `last_assistant_message`, output `{"decision":"block","reason"}`; away_hook test asserts the JSON |
| BASE-3 | pass | red1.log 10 FAILED, red2.log vi FAILED under mutations; green after restore |
| BASE-4 | pass | Commands run above with trimmed output |
| BASE-5 | pass | guard, full lib and itests through run-heavy.sh; nothing left running |
| BASE-6 | pass | comments English, why-only |
| BASE-9 | pass | bounded reads, O_NOFOLLOW, absolute transcript path, regular files only (away_stop.rs) |
| BASE-10 | pass | related set + mapped guards (hook_roots, no_vr_team) and the one full lib run the brief asks |
| BASE-14 | pass | long runs as background tasks, no wait loops |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | Progress + Session 3 lines in this file |
| BASE-22 | pass | `ai.auto_away_minutes` next to `ai.auto_clear*` keys; flag `--ai-away-stop-hook` next to `--ai-away-hook` |
| BASE-23 | pass | Entry paths section |
| BASE-25 | pass | guard3.log guard_exit=0 on final code |
| BASE-32 | pass | D174 + D174 amended: Stop hook, cap, PTY fallback, count shown on return, auto away default 10, `away (auto)`, dialog fixtures |
| BASE-35 | pass | USER-13/USER-19: detection, block, nudge and auto away all in vr-ide code; USER-9: auto away never ends the user's away |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-49 | pass | claude bundle read with `grep -a` only, never run |
| BASE-51 | pass | red mutations from `qa-artifacts/AW-2/*.green`, restored with cp + cmp (session 2) |
| BASE-54 | pass | CARGO_TARGET_DIR=qa-artifacts/AW-2/target |
| COST-1 | pass | heavy runs through run-heavy.sh |
| COST-3 | pass | no sleep/pgrep waits |
| COST-4 | pass | one full lib run in the gate |
| COST-8 | pass | edits batched per file; tests after groups |
| COST-9 | pass | no background task left running |
| COST-10 | pass | related set includes i18n_tests and place_audit_tests (scan the changed files) and roots_tests/app_tests (call `edit_settings`) |
| COST-13 | pass | scratch only in qa-artifacts/AW-2 |
| COST-16 | pass | full output in logs, only summaries read |
| COST-26 | pass | related tests only per round |
| COST-31 | pass | Self-review section |
| USER-9 "the run stays in away mode whatever the user writes afterwards" | pass | `input_restarts_the_idle_clock_and_the_users_own_away_stays` |
| USER-11 "while away (USER-9) no step of the leader or of any agent may stop on a permission prompt" | pass | permission dialogs of every 2.1.334 shape are refused while away (dialog fixtures) |
| USER-13 "vr-ide code is the primary decision maker" | pass | every decision (block, cap, nudge, auto away on/off) in code; the model only gets NUDGE_STOP |
| USER-16 "every row whose dependencies are met starts at once, in parallel" | pass | CARGO_PROFILE_DEV_DEBUG=0 for every build |
| USER-17 "a rejected or denied tool call is a refusal of that one call only" | pass | no denied call in this session |
| USER-19 "vr-ide itself must catch any AI session that ends its turn with a question or a wait for the user and stop it at once, in IDE code" | pass | Stop hook blocks an asking turn (away_hook, ai_away_stop_tests); screen fallback nudges an idle asking session (ai_away_auto_tests) |
n-a: BASE-7, BASE-24 (no commit, no staging; leader commits) · BASE-8 (no new dependency) · BASE-11, BASE-12, BASE-13 (worktree only, no other repo; removed only `.snap.new` files this task's runs created) · BASE-15 (no process stopped) · BASE-17 (no tool installed) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser, no outward write, no credentials) · BASE-31 (no container) · BASE-33 (no other system's state; installed claude version read from its bundle) · BASE-34 (no blocked step) · BASE-36 (no app scope line) · BASE-37 (not a defect fix from a running app) · BASE-39 (no schema) · BASE-42 (no test settings change) · BASE-43 (no access rule) · BASE-44 (no fake adapter) · BASE-45, BASE-52 (no AC-n in the brief; decisions D174 cover it) · BASE-46 (no runtime walk; tests ran on the final code) · BASE-47 (no fixed value) · BASE-48 (no machine state reported) · BASE-50 (developer, not verifier) · BASE-53 (no stored server value with reset) · BASE-55 (terminal app; tests drive the App in-process, no e2e suite)
n-a: COST-2, COST-6, COST-7 (no UI sweep or browser) · COST-5 (nothing started) · COST-11 (no e2e command) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35 (leader) · COST-15, COST-17 (no snapshot regenerated) · COST-18 (full run not environment-doomed) · COST-19, COST-20, COST-21, COST-24, COST-30 (qc/reviewer) · COST-23 (no run over 30 min) · COST-25 (no load generator) · COST-28 (leader quarantines; rerun recorded above)
n-a: USER-1, USER-5 (no keybinding) · USER-2, USER-3 (no mockup) · USER-4 (nothing outside vr-ide changed) · USER-6, USER-10, USER-12, USER-15, USER-18 (leader messages) · USER-7 (account switching) · USER-8, USER-14 (disk cleanup)

## Fix round 1

Progress:
- read review_AW-2.md and 05_qc_report.md AW-2; plan: closing-sentence detector, mark before off, remote mark, shared per-session cap
- detector rewritten (closing sentence, Stand, NOT_ASKING, PICKED), NUDGE_STOP reworded, mark before off + was_on guard, remote mark + elsewhere ends auto, shared per-id cap (Record/Again/Passed/shared_decide); first related run 94+4 passed
- red proofs R1a/R1b/R1c/R2/R3/R4 all FAILED under mutation, restored (cmp ok): fix1/red.log
- gate green: guard_exit=0; lib away+i18n_tests+place_audit 94 passed; --test away_hook 4 passed; vr-config 45+32+8 passed (fix1/gate.log)

### Findings applied
1. MAJOR detector (`crates/vr-ide/src/ai/away_stop.rs`): only the closing sentence counts (`closing`: a line break ends a sentence after a sentence mark/`:` or before a list item, otherwise it is a wrapped line). `?` at its end → Question. Phrases carry a `Stand`: `Lead` (clause start after FILLERS: should i, do you want, let me know, please confirm, reply with, …), `Tail` (`your call` closing a clause), `Free` (waiting for your, want me to, chờ/đợi/hỏi bạn), `Ask(prev, next)` for Vietnamese (clause start, after để/xin/hãy/vui lòng/cần…, before giúp/nhé/với…, or the sentence ending in a question particle không/chưa/nào/gì/sao/nhỉ/hả/chứ). Any NOT_ASKING word before the phrase in its clause (not/no/t/was/did/already/không/chẳng/chưa/đã/vừa/từng…) disables it. Options: a line above the list that reports a pick (PICKED: picked, chose, used, đã…) gives no cue. TAIL_LINES removed. All 7 review lines + "I am not waiting for your review…" + QC "Should I continue? … All done." are negatives; "Reply with 1, 2 or 3." and a closing question after statements are positives; every earlier positive kept.
   NUDGE_STOP: "…Do not ask the user and do not wait for an answer. Continue the work you were already given: decide open points by the recorded rules and write each decision where that work keeps its notes. If that work is finished, end your turn with a short report and no question; do not start new work." No team words (test asserts no "next ready task"/"decisions file"). `tests/away_hook.rs` constant and docs/commands.md updated.
2. minor `away.rs user_input`: mark touched first (forced when ending auto away), then `set_mode(off)`. The order is not observable in one thread, so the same race is also closed in `tick`: a window that loads on→off from the file sets `input_at = now` (test `auto_away_ended_elsewhere_is_not_turned_on_again_by_a_stale_clock`, red R2).
3. minor remote presence: `user_input` and `input_elsewhere` no longer skip SSH windows (the mark is vr-ide's own empty file in the local state folder, inside the fence; only mtime used; no state file is written). New input seen elsewhere also ends auto away in `tick` (an SSH window has no state file to write "off" in). Test `input_in_a_remote_window_counts_as_presence` (red R3). `remote_ai_tests` S8A strace filter allows `ai-away.*` subpaths.
4. uncertain double cap: chose the per-session-id cap, not a proof. `ai-away.stops` now holds `Record{times, turn, passed}` per claude session id; `shared_decide` (under the state lock) is used by the hook and by the screen fallback (`ask_nudge`, when the session's statusLine reported its id and the window has a state file; otherwise the old in-window count). `Verdict::Again`: same turn (FNV `turn_key`) within 5 s → block again uncounted (hook run twice for one stop). `Verdict::Passed`: let through within 120 s of a pass → not counted again (screen sees the turn the hook passed). Tests `the_cap_counts_each_session_once_whoever_acts`, `the_hook_and_the_screen_share_one_cap_per_session` (red R4).

### Files changed (fix 1)
crates/vr-ide/src/ai/away_stop.rs, crates/vr-ide/src/ai/away.rs, crates/vr-ide/src/ai_away_stop_tests.rs, crates/vr-ide/src/ai_away_auto_tests.rs, crates/vr-ide/tests/away_hook.rs, crates/vr-ide/src/remote_ai_tests.rs (strace filter only, known red, not run), docs/commands.md

### Rule compliance (fix 1)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | only the four findings + their tests/docs |
| BASE-3 | pass | red.log: R1a/R1b/R1c/R2/R3/R4 FAILED, restored with cp + cmp |
| BASE-4 | pass | gate.log numbers above |
| BASE-6 | pass | English why-comments, no history |
| BASE-9 | pass | session key validated (`valid_key`) before any stops record; mark is O_NOFOLLOW 0600 |
| BASE-10 | pass | related set only, no full lib |
| BASE-14 | pass | long runs as background tasks |
| BASE-32 | pass | D174: detector now asks only on a closing question/request |
| BASE-35 / USER-13 | pass | cap, dedupe, presence all decided in code |
| COST-9 | pass | nothing left running |

## Fix round 2

Progress:
- base 05ac1c1 (master with FL11 merged); applied: wait phrases + wh-lead + PICKED narrowed, screen path tries the lock once (Err(Busy) -> retry next tick), S8A allowance exactly ai-away.input
- t1: Vietnamese test FAILED (Phrase("báo tôi") named before "bạn chọn") -> the told-back phrases moved to the end of ASK_VI; remote_ai_server_session_reads_no_local_account_state FAILED (remote window stats `<state>/ai-away.input`, round-1 finding 3) -> spy allows exactly that path
- t2: the_hook_and_the_screen_share_one_cap_per_session FAILED once with Err(Busy) (a forked test process held the lock) -> test helper retries like later ticks do
- red (fix2/red.log): R5 no wait phrases, R6 PICKED "đã" back, R7 screen waits LOCK_TRIES, R8 mark written as ai-away.stops -> each FAILED, restored, cmp both-green
- gate (fix2/gate.log): guard_exit=0; lib away+i18n_tests+place_audit+remote_ai_tests 126 passed 4 ignored; away_hook 4, hook_roots 9, no_vr_team 2; vr-config 45+32+8; full lib 2981 passed 1 failed (orch::mcp::tests::pid_reuse_between_connect_and_token_is_refused, BrokenPipe at write; orch not touched; 5/5 green alone + orch::mcp module green)

### Findings applied (fix 2)
1. MAJOR wait closers (`crates/vr-ide/src/ai/away_stop.rs`): Free phrases once/after/when you confirm, waiting on your/you, your decision, your approval, your go ahead, please advise, tell me if, tell me whether; Vietnamese cho tôi biết, cho mình biết, báo lại, báo mình, báo tôi (last in ASK_VI). FILLERS gain what/how/which/where/when so "What would you like me to do next" leads. PICKED drops bare "đã" for đã chọn/dùng/lấy/áp dụng/quyết định. All 9 review lines + "Merged it. Waiting for your go-ahead to deploy." are positives; negatives kept + "Tôi đã hỏi bạn hôm qua." + "Tôi đã chọn phương án 2:" list.
2. minor UI-thread lock: `shared_decide` returns `Result<Option<Verdict>, Busy>`; the hook tries LOCK_TRIES, the screen path once; `ask_nudge` on Err(Busy) clears `w.asked` and returns, so the turn is looked at on a later tick. Test holds the lock and asserts Err(Busy) in < 100 ms (red R7: 0.50 s).
3. minor S8A: allowance is exactly `ai-away.input` (red R8: a mark at `ai-away.stops` -> "unexpected state subfolders in the SSH window"). remote_ai_tests now run: green. The SEC-R19 spy `remote_ai_server_session_reads_no_local_account_state` needed the same exact allowance: since round 1 a remote window stats/touches the input mark (local empty file, inside the fence, nothing sent to the server) — leader/reviewer to confirm this SEC-R19 reading.

### Files changed (fix 2)
crates/vr-ide/src/ai/away_stop.rs, crates/vr-ide/src/ai/away.rs, crates/vr-ide/src/ai_away_stop_tests.rs, crates/vr-ide/src/remote_ai_tests.rs

### Rule compliance (fix 2)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | only the three findings, their tests, and the spy allowance they forced |
| BASE-3 | pass | red R5-R8 FAILED, restored with cp + cmp |
| BASE-4 | pass | gate numbers above |
| BASE-6 | pass | English why-comments |
| BASE-9 | pass | spy allowance is one exact path; screen path never waits on the lock |
| BASE-10 | pass | related set + the full lib + mapped itests the brief asked |
| BASE-14 | pass | long runs in background |
| BASE-32 | pass | D174 `confirm` and wait closers caught |
| BASE-35 / USER-13 | pass | detection, cap, lock policy in code |
| COST-9 | pass | nothing left running |
