# FR-JUMP Classify a refused jump-host prompt (D-SSH2-53)
Worktree /home/rainy/DEV/vr-ide/.worktrees/fr-jump (branch team/fr-jump from 002706bf).

## Design
- askpass.rs: a request whose token is registered and whose peer is a deeper descendant of the
  registered master (the peer's parent is a ProxyJump ssh below the master, up to `MAX_HOPS`
  levels; the spike S2-1 fact: jump-hop askpass ppid = `ssh -W … jump`, whose parent is the
  master) is reported as `PromptClass::JumpHost`. Its text is never classified, and the server
  closes its stream at once without a reply (SEC-S2-15 unchanged on the wire: the child exits 1):
  the `Replier` it carries has no stream, so `secret`/`confirm` cannot write anything to it
  (structural SEC-S2-19 guarantee, on top of `Grants`).
- Same pid-stability rule as for the master's own child: the parent at accept equals the parent
  when the request is complete. Under hidepid (the askpass child is not dumpable) the parent is
  found by walking the master's children lists, bounded depth and visits.
- `Grants::decide(JumpHost)` → `Refuse(Refusal::JumpHost)`; does not count as a secret prompt.
- registry.rs (user-started attempts): `Refusal::JumpHost` → `Fail::NeedsInput { jump: true }`.
- connector.rs (automatic restarts): one arm added because the `Refusal` match is exhaustive;
  it maps to `LoginStop::NeedsInput` as before (the jump flag cannot cross `LoginStop`, which is
  vr-remote's; see Out-of-scope).

## Failure cases
- a secret handed to a jump-host prompt: test askpass_tests.rs::a_jump_hosts_prompt_is_reported_and_closed_without_a_reply (secret() on its replier writes nothing), askpass_tests.rs::grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own; flow_err_tests.rs::a_jump_hosts_prompt_is_refused_and_the_row_says_why (secret count 0)
- a jump refusal shown as Idle or as a wrong-password row: test flow_err_tests.rs::a_jump_hosts_prompt_is_refused_and_the_row_says_why (fail == NeedsInput{jump:true}, row text, S5 jump body)
- the master's own prompt misclassified as jump: test askpass_tests.rs::the_masters_own_child_is_never_a_jump_prompt (real /proc and fake tree), attempt_tests.rs::a_prompt_from_below_the_masters_child_is_a_jump_host_prompt (direct child stays Password)
- a test passing with the classification stubbed: attempt_tests.rs test uses the real AskpassServer and real /proc (grandparent registered as master); askpass tests use the server's admit path; red proof by mutation (BASE-51)
- unrelated process with the token (not a descendant): test askpass_tests.rs::a_peer_whose_parent_is_not_the_master_gets_no_reply (kept), askpass_tests.rs::a_peer_far_below_the_master_or_outside_it_is_closed
- pid reuse between accept and admit (jump shape): test askpass_tests.rs::a_jump_peer_whose_parent_changes_after_accept_is_closed
- hidepid (peer stat hidden): test askpass_tests.rs::under_hidepid_a_jump_hosts_child_is_found_below_the_master
- size/time limits: n-a: unchanged (request ≤ 8 KiB, 5 s read limit apply before admit)

## Progress
- step 1: read brief, S2-19d notes (out-of-scope finding, F16 test), S2-1 ppid facts, UI spec F16/S5 jump_body, SEC-S2-15/16/19.

- step 2: askpass.rs (JumpHost class + Refusal, Replier with Option stream, parent_below/runs_below,
  admit), registry.rs arm, connector.rs arm; first cargo check started (before tests).
- step 3: tests written: askpass_tests.rs (6 new + 1 comment fix), attempt_tests.rs (3 new),
  flow_err_tests.rs (F16 jump test, `// FR-JUMP` note removed).

## Left
- cargo check; related tests; red proof by mutation; clippy; rustfmt; rule table.

## Continue 1
- c1: read notes and the WIP diff (askpass.rs, registry.rs, connector.rs, 3 test files). `cargo check -p vr-ide --all-targets` (run-heavy): no errors, no warnings. registry/connector ignore `refuse()`'s error, so a jump replier's NotConnected is harmless.
- c2: related tests (run-heavy, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FR-JUMP/target): `cargo test -p vr-ide --lib -- ssh_conn::` → `test result: ok. 309 passed; 0 failed; 2 ignored; 0 measured; 1803 filtered out; finished in 12.85s` (the 2 ignored: live Secret Service tests). All 10 new tests ok (log: qa-artifacts/FR-JUMP/test1.log).
- c3: red proofs (BASE-51; backup qa-artifacts/FR-JUMP/backup/{askpass.rs,registry.rs}, restored by cp, `cmp` equal for both after each round; worktree `git status` shows only the untracked `dist` that was there before):
  - Round 1 = A (askpass.rs admit: the jump branch's `.then_some(…JumpHost)` → `.and(None)`, classification stubbed) + B (registry.rs `Refusal::JumpHost` → `NeedsInput { jump: false }`): 7 FAILED — askpass_tests: a_jump_hosts_prompt_is_reported_and_closed_without_a_reply, a_peer_far_below_the_master_or_outside_it_is_closed, a_jump_peer_whose_parent_changes_after_accept_is_closed, under_hidepid_a_jump_hosts_child_is_found_below_the_master (A); attempt_tests: askpass_questions_report_a_prompt_from_below_the_masters_child_as_a_jump_hosts (A, real AskpassServer + real /proc), a_jump_hosts_prompt_is_refused_unread_and_needs_input_for_the_jump_host (B); flow_err_tests: a_jump_hosts_prompt_is_refused_and_the_row_says_why (B). 96 passed (log red1.log).
  - Round 2 = C (poll keeps the jump client's stream: `Some(client.stream)`) + D (admit: every peer with a parent → JumpHost, the master's own child included) + E (parent_below walks one level only, the old hidepid behaviour): 11 FAILED — a_jump_hosts_prompt_is_reported_and_closed_without_a_reply panics at askpass_tests.rs:560 (the canary secret was written: `unwrap_err` on Ok) = C; the_masters_own_child_is_never_a_jump_prompt `left: ["JumpHost","JumpHost","JumpHost"] right: ["Other","OtherBuild","Password"]` = D (plus 8 existing master-path tests red under D); under_hidepid_a_jump_hosts_child_is_found_below_the_master `left: None right: Some(JumpHost)` = E (log red2.log).
  - grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own and the_masters_own_unknown_prompt_is_not_a_jump_hosts were written with their code by the first agent; Grants' JumpHost arm is the only path to `Refusal::JumpHost`, and B proves its registry consumer; the_masters_own_unknown_prompt test guards against a NotAsked → jump:true mapping (registry arm separate; not mutated separately).
- c4: `rustfmt --edition 2024 --check` on askpass.rs askpass_tests.rs attempt_tests.rs connector.rs flow_err_tests.rs registry.rs: rc 0, no diff (nothing to reformat). `cargo clippy -p vr-ide --all-targets -- -D warnings` (run-heavy): `Finished dev profile [unoptimized] target(s) in 5.59s`, rc 0 (log clippy.log).
- c5: `cargo test -p vr-ide --test remote_guard` not run: dev-common.txt says no remote_guard per task (runs at merge, D173), overriding the original brief's command line.
- capabilities.md: the FR-JUMP line (l.335) was already added by the first agent; checked, accurate.

## Files changed
- crates/vr-ide/src/ssh_conn/askpass.rs, registry.rs, connector.rs (one arm, exhaustive match)
- tests: crates/vr-ide/src/ssh_conn/askpass_tests.rs (6 new + TreeProc fake + 1 comment fix), attempt_tests.rs (3 new), flow_err_tests.rs (F16 jump test; `// FR-JUMP` note removed)
- actions.rs not touched: the S5 jump body (`ssh_conn.jump_body`) and row text already exist and are chosen by `Fail::NeedsInput { jump: true }` (ssh_dialogs.rs).

## Out-of-scope findings (for the leader; not fixed here)
- Automatic reconnects (connector.rs) map `Refusal::JumpHost` to `LoginStop::NeedsInput`, which has no jump flag (`LoginStop` is vr-remote's): a jump-host prompt during an auto-reconnect shows the generic `server asked for input` S5 body, not the jump-host one. The user's own Connect/Retry then shows the jump body. Adding a flag needs a vr-remote contract change (supervisor `FailReason::Login(LoginStop)`), not in this task's files.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| parent walk under hidepid | askpass.rs `parent_of` + `ProcView` | extended in place (`parent_below`), no new trait |
| fake /proc tree | askpass_tests.rs `FixedProc`-style fakes, capabilities.md | new `TreeProc` (per-pid parents + children lists); recorded in capabilities.md |
| jump row / S5 text | ssh_dialogs.rs, i18n ssh dialogs | reused `Fail::NeedsInput { jump: true }` and `ssh_conn.jump_body` (S2-15) |
| flow rig | flow_err_tests.rs World (S2-19d) | reused (`rig.ask`, `until`, `confirm`) |

## Self-review
- SEC-S2-19: the jump replier has no stream (`Option::None` set in `poll` before the `Prompt` leaves the server), so no caller can write a secret or `yes` to a jump-host prompt; Grants also refuse it and do not count it as the one grant.
- The jump prompt's text is never matched or read (admit returns before the version/prompt checks); the master's own child path is unchanged (parent == master).
- Pid reuse: the same stable-parent rule as the master path (parent at accept == parent at admit); a parent outside the master's tree (walk up to pid ≤ 1, ≤ 8 hops) is closed unreported.
- Hidepid: bounded walk (8 levels, ≤ 256 children lists per master) — bounded cost per accept.
- Registry: `refuse()`'s `NotConnected` error is ignored (`let _ =`), as for every refusal.

## Tests for the gate
- askpass_tests: a_jump_hosts_prompt_is_reported_and_closed_without_a_reply, the_masters_own_child_is_never_a_jump_prompt, a_peer_far_below_the_master_or_outside_it_is_closed, a_jump_peer_whose_parent_changes_after_accept_is_closed, under_hidepid_a_jump_hosts_child_is_found_below_the_master, grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own
- attempt_tests: a_jump_hosts_prompt_is_refused_unread_and_needs_input_for_the_jump_host, the_masters_own_unknown_prompt_is_not_a_jump_hosts, askpass_questions_report_a_prompt_from_below_the_masters_child_as_a_jump_hosts
- flow_err_tests: a_jump_hosts_prompt_is_refused_and_the_row_says_why

## Failure cases — status
All `test` lines above pass; red proven by mutations A–E (c3).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | the stored password still goes only to the master's own Password prompt: grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own (JumpHost does not use up the one grant), the_masters_own_child_is_never_a_jump_prompt; secret never in argv/env/logs unchanged (jump text never read) |
| USER-13 "vr-ide code is the primary decision maker" | pass | classification decided by code from /proc parents (askpass admit), mapping by registry code; no model or user choice; round 1: the master's own prompt replaces the jump verdict in code, no second classifier on jump text (D-SSH2-64) |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | tests use placeholders only (`dev@box.example`, `host.example`, `/home/dev/.ssh/id_ed25519`, pids 4242/4300) |
| USER-22 "remove everything means everything" | pass | the `// FR-JUMP` placeholder note removed from flow_err_tests.rs; nothing retired left |
| BASE-3 | pass | reds by mutation A–E with the expected assertion messages (c3); round 1: new tests red before the code (r2) and by M1, M2, M3, M4b (r5) |
| BASE-16 | pass | ## Reuse table; capabilities.md FR-JUMP line; round 1: one /proc fake (TreeProc), FakeProc removed |
| BASE-38 | pass | rustfmt only on the files changed (round 0: 6, round 1: 6 .rs files), --check rc 0 |
| BASE-51 | pass | backup qa-artifacts/FR-JUMP/backup/, restored by cp, cmp equal for askpass.rs and registry.rs (and vi_dialogs.toml in round 1) after each round |
| COST-26 | pass | related set only: `cargo test -p vr-ide --lib -- ssh_conn::` (309 passed), round 1 `-- ssh_conn:: ssh_dialogs` (351 passed) + clippy; remote_guard left to the merge (dev-common, D173) |

Threat-model and REAL lines (not rule-pack IDs):
- SEC-S2-17 pass: a jump prompt does not use up the host-key question: grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own (`AskHostKey` after JumpHost); jump prompt text never parsed or shown
- SEC-S2-19 pass: no secret to a jump-host prompt: replier without stream (a_jump_hosts_prompt_is_reported_and_closed_without_a_reply, C red), `secret:` count 0 in flow_err ::a_jump_hosts_prompt_is_refused_and_the_row_says_why and attempt ::a_jump_hosts_prompt_is_refused_unread_…; ≤ 1 grant per attempt kept; no retry (plans == 1) Round 1: the jump stream stays open until refuse, and `send` refuses every write to it (M2 red: canary secret written).
- REAL pass: askpass_tests and attempt ::askpass_questions_report_… run the real AskpassServer over a real unix socket and real /proc (grandparent as master); flow test runs the real registry, attempt worker, dialogs and explorer row; only ssh/askpass client/keyring faked Round 1: the S5 jump body no longer calls every jump prompt a password (D-SSH2-64 generic text, en + vi; fits 80×24: ssh_dialogs_tests ::the_jump_host_details_fit_80x24_in_both_languages).

## Left
- nothing; ready for review. Code is the WIP commit 3df4e7a9 unchanged (this round only compiled, tested and proved it; worktree clean apart from the pre-existing untracked `dist`). Nothing committed by me.

## Fix round 1
Review $TEAM_WS/review_FR-JUMP.md (CHANGES_REQUESTED, 2 major + 2 minor); worktree HEAD ffabdf44 (the WIP reworded). Target dir was removed: rebuilt.

Plan per finding:
1. [major] registry.rs on_question: a master's own prompt (class != JumpHost) proves the jump connection is up, so a recorded `NeedsInput { jump: true }` verdict is cleared before the decision; the master's later failure (Rejected(Password), NeedsInput{jump:false}) then shows.
2. [major] D-SSH2-64: `ssh_conn.jump_body` generic in en + vi (UI spec l.589 text); no classifier on jump text. ssh_dialogs_tests other_classes case + flow_err F16 assertion updated; new fit test 80×24 en + vi.
3. [minor] askpass.rs: a JumpHost `Replier` keeps its stream until `refuse` or drop, so connector.rs `answer()` records its verdict before the client sees the close; every write goes through `send`, which refuses to write for a jump replier (secret/confirm → NotConnected, refuse → close without writing).
4. [minor] askpass_tests.rs: FakeProc removed; its uses become `TreeProc::boxed(stats, &[], children)`.

Failure cases (round 1):
- jump refusal masks the master's rejected password: test attempt_tests.rs::a_jump_refusal_gives_way_to_the_masters_own_failure (JumpHost → Password granted → AuthFailed ⇒ Rejected(Password); JumpHost → Other ⇒ NeedsInput{jump:false})
- a jump refusal with no master prompt after it still shows the jump text: test attempt_tests.rs::a_jump_hosts_prompt_is_refused_unread_and_needs_input_for_the_jump_host (kept)
- a jump client closed before the verdict is recorded (restart thread): test askpass_tests.rs::a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written (client sees no EOF after poll; EOF and 0 bytes after refuse/secret/confirm)
- a secret or `yes` written to a jump client now that it keeps its stream: same test (secret canary → NotConnected, 0 bytes read), plus flow_err/attempt `secret:` count 0
- jump body too long for 80×24 in vi: test ssh_dialogs_tests.rs::the_jump_host_details_fit_80x24_in_both_languages

### Progress (round 1)
- r1: read review, registry on_question/outcome/set_verdict, connector answer(), askpass Replier/poll, FakeProc/TreeProc, ssh_dialogs.rs:569, i18n en/vi jump_body, UI spec l.589, D-SSH2-64.
- r2: tests first (attempt_tests ::a_jump_refusal_gives_way_to_the_masters_own_failure; askpass_tests ::a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written replaces ::a_jump_hosts_prompt_is_reported_and_closed_without_a_reply, + helper `still_open`; ssh_dialogs_tests ::the_jump_host_details_fit_80x24_in_both_languages; ssh_dialogs_tests other_classes case text and flow_err F16 body assertion moved to the D-SSH2-64 text); FakeProc removed, its 5 uses are `TreeProc::boxed(stats, &[], children)`, TreeProc + JUMP moved next to MASTER.
- r2 red run (`cargo test -p vr-ide --lib -- ssh_conn::askpass ssh_conn::attempt ssh_conn::flow_err_tests::a_jump ssh_dialogs_tests::`, log r1-red.log): 141 passed, 4 FAILED for the right reasons — stays_open… at askpass_tests.rs:587 (`still_open` false: poll closed the jump client); gives_way… `left: Some(NeedsInput { jump: true }) right: Some(Rejected(Password))`; F16 flow and other_classes (old "asked for a password" text). The fit test passed on the old text (guard; red by mutation below).
- r3 code: registry.rs on_question clears a `NeedsInput { jump: true }` verdict when a prompt of the master itself (class != JumpHost) arrives (Attempt.verdict doc updated); askpass.rs `Replier { stream, jump }` — the stream stays open until `refuse` (jump: shutdown, no byte) or drop; `send` is the only write and returns NotConnected for a jump replier, so `secret`/`confirm` write nothing; poll passes the stream with `jump`; module + JumpHost docs updated. connector.rs unchanged: its "verdict before refusal" order now holds (answer() sets LoginStop then refuse() closes). i18n en/vi jump_body = UI spec l.589 text / vi in the input_body tone ("máy trung gian", "cửa sổ dòng lệnh", "khóa hoặc agent").
- r4 green (log r1-green.log): `cargo test -p vr-ide --lib -- ssh_conn:: ssh_dialogs` → `test result: ok. 351 passed; 0 failed; 2 ignored` (2 ignored: live Secret Service tests).
- r5 red proofs (BASE-51; backup qa-artifacts/FR-JUMP/backup/{askpass.rs,registry.rs,vi_dialogs.toml}, restored by cp, `cmp` equal for all three after each round):
  - Round 1 = M1 (registry `if false && q.class != PromptClass::JumpHost`) + M3 (refuse's jump branch off, so refuse goes to send) + M4a (vi sentence repeated 60×): 2 FAILED — gives_way… `left: Some(NeedsInput { jump: true }) right: Some(Rejected(Password))` = M1; stays_open… at askpass_tests.rs:595 (`refuse().unwrap()` on NotConnected: a jump refusal no longer closes cleanly) = M3. M4a gave no red: the repeated sentence keeps the same last 12 chars, which stay on screen — a bad mutation, not a weak test; redone as M4b (log r1-mut1.log).
  - Round 2 = M2 (send's jump guard `if false && self.jump`) + M4b (120 unique filler words inserted mid vi body): 3 FAILED — stays_open… at askpass_tests.rs:600 (the canary secret was written: `unwrap_err` on Ok) and attempt ::askpass_questions_report_… at attempt_tests.rs:1006 (real server: `secret` is_err false) = M2; the_jump_host_details_fit_80x24_in_both_languages "Vi: scrolls" = M4b (log r1-mut2.log).
- r6: rustfmt --edition 2024 on askpass.rs (+ its `#[path]` askpass_tests.rs), attempt_tests.rs, registry.rs, flow_err_tests.rs, ssh_dialogs_tests.rs; `--check` clean. en/vi toml not formatted by rustfmt (no formatter in the profile for i18n).
- r7 final (logs r1-final.log, r1-clippy.log, r1-dialogs.log): `cargo test -p vr-ide --lib -- ssh_conn:: ssh_dialogs` → `ok. 351 passed; 0 failed; 2 ignored`; clippy first run flagged a needless borrow (`contains(&body)`, ssh_dialogs_tests.rs:778) → fixed; `cargo clippy -p vr-ide --all-targets -- -D warnings` → `Finished dev profile … in 20.06s`, rc 0; `cargo test -p vr-ide --lib -- ssh_dialogs` after that fix → `ok. 41 passed; 0 failed`.
- capabilities.md FR-JUMP line updated (Replier that never writes and only closes; verdict replaced by the master's own failure; TreeProc with empty `parents`).

### Replies per finding
1. [major] jump refusal masks the master's failure — fixed: registry.rs on_question clears `NeedsInput { jump: true }` on a prompt of the master itself; test attempt_tests ::a_jump_refusal_gives_way_to_the_masters_own_failure (Rejected(Password) and NeedsInput{jump:false} cases); red before the code and by M1.
2. [major] every jump prompt called a password — fixed per D-SSH2-64: en jump_body = UI spec l.589 text, vi translated in the input_body tone; no classifier on jump text; F16 flow assertion + ssh_dialogs_tests other_classes case updated; fit 80×24 en + vi test added (red by M4b). Without a terminal at hand to run the binary, the 80×24 fit is shown by the test's TestBackend draw (no scroll marker, body tail on screen) in both languages.
3. [minor] verdict before refusal on the restart thread — fixed: the jump client stays open until `refuse`/drop (askpass_tests ::a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written: open after poll, 0 bytes after refuse/secret/confirm); connector.rs answer() sets LoginStop before refuse(), so its comment holds again; no write path: `send` refuses a jump replier (red by M2).
4. [minor] TreeProc duplicates FakeProc — fixed: FakeProc removed, its 5 uses are `TreeProc::boxed(stats, &[], children)`; one fake left.

### New states (round 1)
- A jump `Replier` holding an open client stream. Quit / attempt ended / stale attempt: the `Prompt` is refused or dropped, which closes the stream (no write). Cancel/Esc: no dialog is ever opened for it. Error halfway: `refuse`'s shutdown error is ignored (`let _ =`) and the drop still closes. Second request: each prompt has its own stream. A call that never returns: `refuse` on a jump replier only calls shutdown (no blocking write, no read). Holders: registry on_question and connector answer() refuse it in the same call that receives it, so it is never kept across steps.

### Files changed (round 1)
crates/vr-ide/src/ssh_conn/registry.rs, ssh_conn/askpass.rs, ssh_conn/askpass_tests.rs, ssh_conn/attempt_tests.rs, ssh_conn/flow_err_tests.rs, ssh_dialogs_tests.rs, i18n/ssh/en_dialogs.toml, i18n/ssh/vi_dialogs.toml. connector.rs and ssh_dialogs.rs unchanged.

### Left (round 1)
- nothing; ready for re-review. Not committed (leader commits).

## Quick pass 1 (merge fallout)
- `run-heavy cargo test -p vr-ide --lib snapshot_details_every_class`: failed on the jump-class S5 golden (expected, D-SSH2-64 text).
- Regenerated once (INSTA_UPDATE=new, force pass); accepted only the jump-class snapshots (assertion_line header dropped to match the old files):
  - crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_needs_input_jump_en_80x24.snap
  - crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_needs_input_jump_vi_80x24.snap
  New text fits the box at 80x24, no cut, vi included. No other golden or product code changed.
- `cargo test -p vr-ide --lib` via run-heavy: exit 0, 2121 passed, 0 failed, 12 ignored.
- `cargo test -p vr-ide --test remote_guard` via run-heavy: exit 0, 25 passed, 0 failed (614s), no flake rerun.
DONE FR-JUMP
