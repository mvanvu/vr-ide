# FU-AUTOSW auto account switch on a usage limit decides carry-over with switch::reachable
- Worktree: .worktrees/auto-switch (branch team/auto-switch, base ff5be26 = BUG-ACCSW reviewed)

Progress:
- started; reading inputs (04_dev_BUG-ACCSW.md, review_BUG-ACCSW.md, decisions.md D65)
- read: move_on decides the id from s.shared before choose; choose->take requires the target shared (share_history); open_team writes no transcript (team switch tests would start New after the change)
- copies of switch.rs / ai_switch_tests.rs kept in qa-artifacts/FU-AUTOSW/*.orig (diff base)
- code: move_on decides the id with `switch::reachable` after `choose`; docs/comments of `Pending::id`, `on_limit`, `run` updated
- tests: 2 auto-path tests (AC-1/AC-2, AC-3) + `Env::open_team` writes the transcript as `Env::open` does
- README (Switching accounts at a limit) updated; capabilities.md line 147 extended
- rustfmt --edition 2024 on the 2 changed .rs files; no cargo command (D-WS2-41)
- self-review, rule table written

## Root cause
`switch::move_on` (the automatic switch at a usage limit) took the conversation along only when
`AiSession::shared` was true: `s.session_id().filter(|_| s.shared)`. That flag is set once at the
tab's first start (`ai::spawn_kind_in` -> `share_history`) and never refreshed, so:
1. A transient "not shared" at that start (account held elsewhere during its first migration,
   etc.) dropped the conversation at every later limit switch although a later start had linked
   the history and the new account could open the transcript (AC-1 broken).
2. With the flag true but the transcript not reachable from the target (not written yet), the
   switch passed `--resume <id>`; claude exits "No conversation found", leaving a dead tab (AC-3).
BUG-ACCSW fixed exactly this for the manual switch (`to_account` -> `reachable`); the automatic
path was left on the flag (its Out-of-scope note).

## Fix
- `crates/vr-ide/src/ai/switch.rs` `move_on`: the id is decided after `choose` has taken the
  target (and `take` -> `share_history` has linked its history): 
  `id.filter(|id| reachable(app, &tool, to.as_deref(), id, &root).unwrap_or(was_shared))`.
  Same `reachable` / `history::holds` as the manual switch (BASE-16, no second mechanism). The
  fallback (`None`: codex, no state folder) is the old rule: the start-time flag (the target is
  always shared on this path, `take` refuses an unshared one with `Skip::NotShared`).
- Not carried -> unchanged existing path: `run` starts `StartMode::New`, the one auto notice gets
  `; new conversation, the old one stays on claude@work`, nothing is typed (Shown::Ready `fresh`).
- Tab, name, folder, place: unchanged `run` path (same `TermTab::replace`, `root`, `place_of`).
- Docs: `Pending::id`, `on_limit`, two comments in `run`.
- `AiSession::shared` keeps readers: the `None` fallback of `to_account` and `move_on` (codex), so
  it is not removed (no dead state). `Pending::shared` still feeds it after a switch.
- `README.md` "Switching accounts at a limit": new bullet on when the conversation goes along;
  the stale "Nothing is switched … when the conversation id is not known yet" clause removed
  (the code switches to a new conversation then: `no_session_id_switches_to_a_new_conversation`).

## Files changed
- crates/vr-ide/src/ai/switch.rs (move_on decision, docs)
- crates/vr-ide/src/ai_switch_tests.rs (2 tests; `Env::open_team` writes the transcript)
- README.md (Switching accounts at a limit)
- main tree team file: .ai-dev-team/capabilities.md line 147 (switch.rs entry)

## Tests added
- `ai_switch_tests::a_limit_switch_keeps_the_conversation_the_new_account_can_open` (AC-1, AC-2):
  tab on work with id + transcript, `shared = false` (stale flag), named `fix`; the real limit
  event (`e.limit`) -> run on personal with `--base|--resume|<ID>|`, no `--continue`; one tab, same
  serial, root, `tab.place()`, session id, label `fix@personal`; a "switched from claude@work to
  claude@personal" notice and none with "new conversation"; continue prompt typed.
- `ai_switch_tests::a_limit_switch_without_a_reachable_transcript_starts_new_with_one_notice`
  (AC-3): flag true (asserted), transcript removed; the limit event -> no `--resume`, no
  `--continue`, no id in argv; run live, mode New, same serial/root; exactly one notice with
  "new conversation", starting "switched from claude@work to claude@personal" and ending
  "; new conversation, the old one stays on claude@work"; log `start work, got work limit,
  start personal` (nothing typed).
- Fake: `Env::open_team` now writes `<shared>/-proj/<id>.jsonl` for an id, as `Env::open` does
  since BUG-ACCSW (a conversation under way has its transcript). Without it the team-tab limit
  tests (`a_team_tab_switches_with_the_plugin_dir_and_resumes_without_the_first_prompt`, the busy
  retry ones) would start New under the new rule.

## Red -> green (by reading; D-WS2-41: no cargo command)
- Test 1 on the old code: `move_on` -> `s.session_id().filter(|_| s.shared)` with `shared = false`
  -> id None -> argv has no `--resume|<ID>|` -> fails at `argv.contains("--base|--resume|<ID>|")`.
  New code: `reachable(personal)` lists `accounts/personal/projects` (linked to the shared
  folder) -> `-proj/<ID>.jsonl` -> Some(true) -> resumed.
- Test 2 on the old code: flag true -> id kept -> `--resume <ID>` -> fails at
  `!argv.contains("--resume")`. New code: `holds` finds no `<ID>.jsonl` -> Some(false) -> New.
- `codex_*` tests: `holds` -> None for codex -> fallback `was_shared` = old behaviour.

## Tests for the gate
To run at the gate (all green expected; the two new ones red on ff5be26 as above):
- `ai_switch_tests::a_limit_switch_keeps_the_conversation_the_new_account_can_open` (AC-1, AC-2)
- `ai_switch_tests::a_limit_switch_without_a_reachable_transcript_starts_new_with_one_notice` (AC-3)
- every other `ai_switch_tests` test (auto path regression: `switches_to_next_working_account_and_resumes`,
  `no_session_id_switches_to_a_new_conversation`, `switch_resumes_own_session_id_with_two_tabs`, the
  `a_team_tab_*` tests with the `open_team` transcript, `codex_*`, the `menu_switch_*` tests)
- `ai::history::` (unchanged `holds`), `place_audit` (scans switch.rs/history.rs)
Commands (each through run-heavy, CLAUDE*/CODEX*/VR_IDE* scrubbed as for BUG-ACCSW):
```
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FU-AUTOSW/target cargo test -p vr-ide --lib -- ai_switch_tests ai::history:: ai::team_native_tests::team_start_account_switch ai::plugin_installs_tests::an_account_switch ai::plugin_installs_extra_tests place_audit
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FU-AUTOSW/target sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'
$TEAM_BIN/run-heavy.sh env CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FU-AUTOSW/target cargo test -p vr-ide --test remote_guard
```
Expected: related run = BUG-ACCSW's 146 + 2 new = 148 passed / 0 failed; guard exit 0; remote_guard 25 passed.
unverified: tree not compiled since the first edit of this task (D-WS2-41); every `pass` below that
depends on a run is proven at the gate.

Formatter: `rustfmt --edition 2024 crates/vr-ide/src/ai/switch.rs crates/vr-ide/src/ai_switch_tests.rs`
(only my lines changed: `git diff --stat` 3 files, 124+/13-).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| can the target open the conversation | BUG-ACCSW (`switch::reachable`, `history::holds`), capabilities.md line 168 | reused `reachable` as is; no new lookup |
| new-conversation notice | switch.rs `run` auto branch | reused the existing AC-20 suffix |
| test fake | `ai_switch_tests::Env::{open, transcript, limit, switched, switched_late}`, `squeeze`, `boxed` | reused; `open_team` given the transcript line `open` has |

## New states
None: no thread, job or cached value. `reachable` runs once per limit switch on the UI thread,
after `take` (which already does file-system work there via `share_history`); bounded as in BUG-ACCSW.

## Self-review (COST-31)
- Order: `reachable` after `choose` so it sees the history `take` just linked/migrated; looking
  before would answer for an entry not yet linked.
- Fallback for `None` is `was_shared` (= old `s.shared`, target shared by `take`): codex keeps its
  behaviour; claude never hits it with a state folder (choose needs one).
- AC-3: an unreachable id never reaches `--resume`; `run` then starts New and the auto branch adds
  the suffix once; `Shown::Ready` types nothing for `id.is_none() && !here`.
- `wait_over` to another account goes through `move_on`: same decision. `here` (own account) keeps
  the live run, no new start: unaffected.
- Reviewer's "uncertain" stale same-id copy: on this path the target is always the shared link
  (take refuses others), so `holds` looks at the shared history only; not applicable here.
- BASE-13: the code only lists names; nothing is moved or deleted. The test removes only its own
  fixture transcript in its tempdir.
- Nothing found to fix.

## Out-of-scope issues noticed
- orch/accounts.rs (team workers' account switch) has its own history rule ("Its transcript is in
  that account's own folder: --resume elsewhere …", line ~518); not looked into further (orch/ is
  another task's).
- README codex section still says `codex@work: session id not known; not switching accounts`; not
  checked against code here (codex out of scope).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: switch.rs, ai_switch_tests.rs, README.md; no roots.rs / orch/ edit; orch note under Out-of-scope |
| BASE-2 | pass | no contract change: `move_on`/`on_limit` signatures, notices and `Pending` shape unchanged |
| BASE-3 | pass | two new tests fail on ff5be26 by reading (Red -> green section: argv asserts); green at the gate (D-WS2-41) |
| BASE-4 | pass | no run output exists (no cargo, D-WS2-41); commands + expected counts in `## Tests for the gate` |
| BASE-5 | pass | no heavy command run; the gate commands go through `$TEAM_BIN/run-heavy.sh` |
| BASE-6 | pass | comments in English, say why (order after `choose`, fallback); no bug history |
| BASE-9 | pass | id still gated by `session_id()` (`valid_session_id`) and `holds`; read-only lookup |
| BASE-10 | pass | related set only + mapped guard/remote_guard, listed for the gate |
| BASE-11 | pass | no stash/checkout/reset/branch switch; work only in .worktrees/auto-switch |
| BASE-13 | pass | the change only reads names; no transcript or account data moved/deleted (test removes its own tempdir fixture) |
| BASE-16 | pass | reused `switch::reachable` / `history::holds` (Reuse table); no second mechanism |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first, progress line per step |
| BASE-20 | pass | README "Switching accounts at a limit" updated (new bullet, stale clause removed); `shared` flag kept: still read by the `None` fallback (searched `grep -rn "\.shared"`) |
| BASE-22 | pass | tests named like neighbours (`a_limit_*`, `menu_switch_*_starts_new_with_one_notice`) |
| BASE-23 | pass | automatic entry paths: `on_limit` -> `move_on` and `wait_over` -> `move_on` (one decision point); test drives the real limit event (`e.limit`); manual path covered by BUG-ACCSW tests |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard command listed exactly as written for the gate |
| BASE-32 | pass | D65 kept (new conversation + one notice when it cannot go along); SEC-31 (never `--continue`) asserted |
| BASE-35 | pass | USER rows below hold |
| BASE-38 | pass | `rustfmt --edition 2024` on the two changed .rs files only |
| BASE-46 | pass | no compile in this task; `unverified: tree not compiled` stated above the gate list |
| BASE-54 | pass | scratch only in qa-artifacts/FU-AUTOSW (the two .orig copies) |
| COST-8 | pass | edits batched per file; grep-first reads |
| COST-9 | pass | nothing started; nothing left running |
| COST-10 | pass | related set includes test files naming the changed code (ai_switch_tests, team_native_tests, plugin_installs(_extra)_tests, place_audit) |
| COST-13 | pass | throwaway files only in qa-artifacts/FU-AUTOSW |
| COST-26 | pass | related tests only in the gate list |
| COST-31 | pass | Self-review section |
| COST-37 | pass | gate commands use run-heavy with the task's target dir |
| COST-38 | pass | batch gate (D-WS2-41): no cargo; tests for the gate listed |
| USER-13 "decisions are made in code" | pass | carry-over decided by `reachable` in code; nothing asked |
| USER-20 "builds per D-WS2-41" | pass | no cargo command run |
| USER-21 "no names of the user's other projects/hosts" | pass | names used: work, personal, fix, -proj |
| AC-1 | pass | `a_limit_switch_keeps_the_conversation_the_new_account_can_open` (stale `shared=false`, argv `--resume|<ID>|`) — green at the gate |
| AC-2 | pass | same test: one tab, same serial, root, place, label `fix@personal` |
| AC-3 | pass | `a_limit_switch_without_a_reachable_transcript_starts_new_with_one_notice`: no `--resume`/`--continue`, live run, mode New, exactly one notice |
n-a: BASE-7 (no commit asked) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-12 (nothing written to another repository) · BASE-14, BASE-15 (no long or background command started) · BASE-21 (no secret in any output) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared database, app data or container) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser session, outward write or credential) · BASE-33 (no other system's state relied on) · BASE-34 (no guard or permission denial on a task step; one read of a persisted tool-output file under the accounts folder was refused and not retried — the same notes were read directly from $TEAM_WS) · BASE-36, BASE-55 (no app scope or screen change) · BASE-37 (not verified live: no claude login in a throwaway HOME; real-limit path replayed by the fake agent through `e.limit`) · BASE-39 (no schema) · BASE-42 (no test-runner setting changed) · BASE-43 (no access rule) · BASE-44 (no client fake adapter) · BASE-45 (ACs from the brief) · BASE-47 (no computed value fixed) · BASE-48, BASE-49 (no third-party behaviour newly relied on; BUG-ACCSW's claude 2.1.340 probe stands) · BASE-50 (not a verifier) · BASE-51 (no mutation or experiment on a project file; red by reading) · BASE-52 (no request closed by a decision) · BASE-53 (no stored last-known value) · COST-1 (no heavy command run) · COST-2, COST-5, COST-6, COST-7 (no UI check, browser or audit) · COST-3 (no polling) · COST-4, COST-18 (no full run) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-16 (no long output produced) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-28 (no flake) · COST-30 (reviewer rule) · COST-39 (no run-heavy run, no leaked process)

DONE
