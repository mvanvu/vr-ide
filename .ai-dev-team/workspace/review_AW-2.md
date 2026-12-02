# Review AW-2 — CHANGES_REQUESTED (1 major, 3 minor)

Scope: `git diff c6f37ae..8e10b3b` in worktree `.claude/worktrees/aw2` (commits 41877fe, 8e10b3b). Code + security in one pass.
Tools used: Read, Bash (git diff/grep, run-heavy.sh for the targeted tests, rustc for a scratch copy of the pure detector in `qa-artifacts/AW-2-review/det.rs`).

Tests run once (targeted, `qa-artifacts/AW-2-review/tests.log`): `cargo test -p vr-ide --lib -- away` 52 passed; `--test away_hook` 4 passed; `cargo test -p vr-config` 45 + 32 + 8 passed. No failures.

Security: SECURE for the Stop hook. Hook input is size-capped (1 MiB), parsed as JSON. Anything it cannot read gets no opinion. The transcript is read only from an absolute path, with O_NOFOLLOW, regular files only, and only the last 512 KiB. The session key is limited to `[A-Za-z0-9_-]{1,128}` and falls back to `unknown`. The hook writes only `ai-away`, `ai-away.stops` and `ai-away.lock` next to the absolute state path. Writes are 0600, go through a temp file and rename, and do not follow links. The output is a fixed JSON string with no input echoed, so nothing can leak. The dialog answerer sends only Esc (`next`), never a choice key, so it cannot approve. `starts_word` avoids `Not now`/`None`. The trust dialog (where Esc exits claude) is left alone. When the user returns, the hook checks `on` before the cap and again under the lock, so leftover counts in the stops file cannot block them. Auto away is turned off by the first Key/Paste/Mouse event in `handle_event` (the only input path), before the key is handled. A key restarts the idle clock, so auto away cannot fire while the user is typing in that window. Away mode the user turns on is kept (`auto` is false).

## Findings

[major] crates/vr-ide/src/ai/away_stop.rs:62-108 (ASK_EN, ASK_VI, OPTION_CUES) — the detector blocks ordinary statements
Scenario: the user is away. A session ends a finished turn with a plain report. I compiled the shipped `asks_the_user` unchanged and ran it:
- `Tôi đã chạy lại test và xác nhận build xanh.` → `Phrase("xác nhận")`
- `Test xác nhận lỗi đã hết.` → `xác nhận`
- `Đã thêm tính năng bạn muốn vào màn hình chính.` → `bạn muốn`
- `Không cần chờ bạn, tôi đã merge.` → `chờ bạn`
- `I updated your call to parse() and all tests pass.` → `your call`
- `I was not sure which one to use, so I picked the newer API.` → `which one`
- `Done. I picked option 2:\n1. Faster\n2. Simpler` → `Options`

This user's sessions all reply in Vietnamese (global CLAUDE.md), and "xác nhận" (confirm) is a routine word in status reports. So most finished turns while away get blocked up to 3 times per 10 minutes. Each block forces another turn with NUDGE_STOP ("continue with the next ready task now", "the run's decisions file"). In an ordinary non-team session that wording pushes the model into work nobody asked for. The "kept asking after 3 nudges" warning then fires for a session that never asked. The same detector drives the screen fallback (`ask_nudge`), which types the nudge into idle sessions.

Fix: match an ask phrase only in the last sentence, or only where the sentence reads as a question:
- `xác nhận` only after `vui lòng`, `xin`, `hãy`, `bạn`, or before `giúp`/`nhé`/`không`.
- `bạn muốn`, `bạn chọn`, `bạn quyết` only with a question particle in the same sentence (`không`, `chưa`, `nào`, `gì`, `nhé`, `ạ`, `?`) or at the start of the sentence.
- `chờ bạn`, `đợi bạn`, `hỏi bạn` not after `không cần` or `không phải`.
- `which one` and `should i` only in a sentence that ends with `?` or starts with them.
- `your call` only at the end of a sentence (`it's your call.`).
- Options: no match when the cue word sits in a past-tense statement (`picked`, `chose`, `đã chọn`) in the line above the list.

Add the seven lines above to `turns_that_only_report_are_let_end`. Make NUDGE_STOP say what to do without team words, or add a second sentence ("if no task is left, stop").

[minor] crates/vr-ide/src/ai/away.rs:1168-1183 (`user_input`) — another window can turn auto away back on as soon as the user returns
Scenario: window A turned auto away on, and the user then types in window B. In B, `set_mode(false)` writes the state file before `touch(INPUT_MARK)`. A can sync in between, `load` "off", then find no new mark in `input_elsewhere`. Its stale `input_at` (more than 10 minutes old) makes `auto_tick` switch auto away straight back on. The user sees "away on (auto)" and "away off" flicker, and B's next key has to end it again. The window is narrow but nothing stops it.
Fix: in `user_input`, touch the mark (and set `marked_at`) before `set_mode(app, false, false)`. Or, in `load`, set `input_at = now` when the file goes from `auto` on to off.

[minor] crates/vr-ide/src/ai/away.rs:1177, 1204 — typing in a remote window does not count as being at the machine (uncertain how often a remote and a local window are open together)
Scenario: the user works in an SSH workspace window for 10 minutes or more while a local window has a claude session running. Remote windows neither write nor read `INPUT_MARK` (`filter(|_| !app.is_remote())`). So the local window turns auto away on: its permission prompts are refused and its questions nudged while the user is active in vr-ide. The amendment says "no user input to vr-ide".
Fix: let a remote window touch the local mark (it lives in the local state folder, not on the server). If the remote fence forbids that, write the limitation in docs/commands.md and add a test.

[minor] crates/vr-ide/src/ai/away.rs:1652 (`hooked`) — uncertain: double cap if claude re-reads `--settings` hooks
Scenario: AW-1's design allows claude to re-read a running session's settings file. If claude 2.1.334 also reloads hooks, a session started before away gets the Stop hook but counts as not `hooked`. After the hook's 3 blocks let the stop through, the screen fallback nudges 3 more times: 6 forced turns, counted twice in `stopped` and `passed`.
Fix: confirm from the bundle whether hooks are snapshotted at start. If they are reloaded, treat every session whose settings file `applied` holds `true` as hooked.

## Rule check AW-2
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff only touches away mode, its settings, docs, i18n and tests |
| BASE-2 | pass | Stop input/output contract matches the notes; away_hook test asserts `{"decision":"block","reason":NUDGE_STOP}` |
| BASE-3 | pass | red logs cited in notes; tests assert behaviour (e.g. cap, back-to-user no output) |
| BASE-4 | pass | notes "Commands run"; my targeted rerun green |
| BASE-6 | pass | English comments, no history comments |
| BASE-9 | pass | bounded reads, O_NOFOLLOW, absolute paths, regular files, 0600 temp+rename (away_stop.rs, away.rs write_private/touch) |
| BASE-10 | pass | related set run; my rerun 52 + 4 + 85 passed |
| BASE-16 | pass | reuses with_lock / write_private / Watch / idle; no duplicate found |
| BASE-22 | pass | settings next to ai_auto_clear*, flag next to --ai-away-hook |
| BASE-23 | pass | notes Entry paths; main.rs early exit like the other hooks |
| BASE-32 | fail | D174 says the detector catches a question to the user; it also blocks plain statements (major finding 1) |
| BASE-35 / USER-13 (project CLAUDE.md) | pass | auto away on/off, cap, block, nudge and dialog Esc are all decided in code; the model only gets the fixed reason |
| USER-9 | pass | `input_restarts_the_idle_clock_and_the_users_own_away_stays`; load keeps `auto=false` for manual away |
| USER-11 | pass | every fixture shape detected and answered with Esc only (`ai_away_dialog_tests.rs`, `next`) |
| USER-19 | pass (with finding 1) | Stop hook + screen fallback catch asking turns; false positives filed separately |
| USER-16 | n-o | the evidence in the notes (`CARGO_PROFILE_DEV_DEBUG=0`) has nothing to do with the rule; it does not apply to a single task |

## Files read
- crates/vr-config/defaults/settings.toml — read
- crates/vr-config/src/settings.rs — read
- crates/vr-config/tests/config.rs — read
- crates/vr-ide/src/ai/away.rs — read (diff + restarts/sync_settings/next/idle context)
- crates/vr-ide/src/ai/away_stop.rs — read
- crates/vr-ide/src/ai/mod.rs — read (diff; `running`, on_prepared caller)
- crates/vr-ide/src/ai/roots_tests.rs — read
- crates/vr-ide/src/ai_away_auto_tests.rs — read (test list)
- crates/vr-ide/src/ai_away_dialog_tests.rs — read (fixtures, negatives)
- crates/vr-ide/src/ai_away_stop_tests.rs — read (test list, negatives)
- crates/vr-ide/src/ai_away_tests.rs — read
- crates/vr-ide/src/app_tests.rs — read
- crates/vr-ide/src/cli.rs — read
- crates/vr-ide/src/event_loop.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/main.rs — read
- crates/vr-ide/src/place_audit_tests.rs — read
- crates/vr-ide/tests/away_hook.rs — read
- docs/commands.md — read

## Re-check round 2 — fix round 1 (`git diff 8e10b3b..ab39c43`) — CHANGES_REQUESTED (1 major, 2 minor)

Tests (targeted, `qa-artifacts/AW-2-review/tests2.log`): `--lib -- away` 56 passed; `--test away_hook` 4 passed.
Detector probe: the shipped detector source is copied unchanged into `qa-artifacts/AW-2-review/det2.rs`. 38 lines with the expected answer next to each: 26 come out as expected.

### Round-1 findings
| # | Status | Evidence |
|---|---|---|
| 1 major, false positives | closed | All 7 round-1 lines are now let through. More statements are let through as well: a `?` quoted mid-text, "Should I worry? No, it is fine.", "Tôi đã hỏi bạn hôm qua.", "Như bạn muốn, …", "Kết quả đã được xác nhận.", "Nothing is waiting for your input now.". Lines that do ask are still blocked: "Bạn muốn tôi làm gì tiếp?" (with and without `?`), "Anh xác nhận giúp em nhé.", "chờ/đợi bạn …", "Your call.", and option lists with a cue. Only 3 contrived lines are still caught by mistake ("The rule says: should I see a question I decide.", "I went with:\n1. Option A…\n2. Option B…", "Bạn muốn gì cũng được, tôi đã làm xong."). Each costs at most one capped block, so I file none of them. |
| 1 NUDGE_STOP | closed | The new wording names no team file or task, says "if that work is finished, end your turn with a short report and no question; do not start new work", and holds no digit. `away_hook.rs` and the docs match it. |
| 2 minor, race when the user returns | closed | `user_input` touches the mark before `set_mode(off)`. `tick` also sets `input_at = now` when the file goes from on to off. Test `auto_away_ended_elsewhere_is_not_turned_on_again_by_a_stale_clock`. |
| 3 minor, input in a remote window | closed | SSH windows now touch and read the local mark (vr-ide's own empty 0600 file, O_NOFOLLOW, only its mtime is used). A new mark seen in another window ends auto away in `tick`. Test `input_in_a_remote_window_counts_as_presence`. |
| 4 uncertain, double cap | closed | The hook and the screen fallback now share one per-session-id record (`shared_decide`). Test `the_hook_and_the_screen_share_one_cap_per_session`. |

The `ai-away.stops` record is sound:
- Reads stop at 64 KiB; a larger file starts over empty.
- At most 64 sessions are kept, and ids pass `valid_key` (`[A-Za-z0-9_-]{1,128}`) before any record is made.
- Read, decide and write all happen under the state lock; the write is 0600 through a temp file and rename.
- A record in the old format fails to parse and starts over empty. It cannot grow without bound.
- `Again` re-blocks uncounted only within 5 s of the last counted block, so the time limit bounds it.
- `Passed` keeps a pass from being counted twice within 120 s.
- A session that keeps asking still gets at most 3 counted blocks per 10 minutes.

### New findings

[major] crates/vr-ide/src/ai/away_stop.rs:266-331 (ASK_EN, ASK_VI) — common ways of ending a turn to wait for the user are not caught, including D174's `confirm`
Scenario: the user is away, and a session ends its turn with one of these lines. The probe returns `None` for each: "Ready to merge once you confirm.", "Waiting on your review before merging.", "I need your decision on the schema before I continue.", "Tell me if you want the old behaviour back.", "Please advise.", "What would you like me to do next", "Cho tôi biết nếu cần sửa gì.", "Bạn xem rồi báo lại giúp mình nhé.", and "Hai phương án đã sẵn sàng, bạn chọn một:\n1. Giữ\n2. Bỏ". The last one is missed because `đã` in PICKED drops the line above the list.
Neither the Stop hook nor the screen nudge acts, so the session sits idle until the user returns. That is the stall USER-19 forbids. D174 names `confirm` as a trigger, but the detector now accepts it only as `please/can/could you confirm` at the start of a clause. Most of these lines were already missed before this round, but USER-19 says "any … question or a wait".
Fix: add these phrases as `Free`, still turned off by NOT_ASKING:
- English: `once you confirm`, `after you confirm`, `when you confirm`, `waiting on your`, `your decision`, `your approval`, `your go-ahead`, `please advise`, `tell me if`, `tell me whether`.
- Vietnamese: `cho tôi biết`, `cho mình biết`, `báo lại`, `báo mình`, `báo tôi`.

Also:
- Let `would you like` / `do you want` lead after a wh-word (`what`, `how`, `which`, `where`, `when`).
- Take `đã` out of PICKED, or count it only when no cue word (`chọn`, `phương án`, `which`, `prefer`) follows it in the same line.
- Add each line above to the positive tests.

[minor] crates/vr-ide/src/ai/away_stop.rs:669-720, called from `away.rs:1820` (`ask_nudge` → `shared_decide`) — the screen fallback can now pause the UI thread on another process's lock
Scenario: the screen fallback runs inside `tick` on the UI thread. While a Stop hook holds the state lock (it fsyncs two files under it), `shared_decide` retries up to `LOCK_TRIES × LOCK_PAUSE` = 50 × 10 ms. The window can freeze for up to 0.5 s per asking session. Until now the UI thread only tried the lock once ("the UI thread never blocks on another window").
Fix: pass the try count as a parameter (1 for the screen path; on a busy lock, use the in-window count or retry on the next tick). Keep 50 tries for the hook process only.

[minor] crates/vr-ide/src/remote_ai_tests.rs:1651 — the remote guard test now allows every `ai-away.*` path
Scenario: the S8A strace guard should allow a remote window only the new input mark. `starts_with("ai-away.")` also lets through `ai-away.stops`, `ai-away.lock` and `ai-away.tmp*`. A future change that writes those from a remote window would pass the guard unseen. The notes also say this test is "known red, not run".
Fix: allow exactly `ai-away.input` (and `ai-away` as before).

### Rule check AW-2 (round 2)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the diff covers only the four findings, their tests and docs (+ the S8A filter) |
| BASE-2 | pass | Stop output unchanged; `Again` blocks with the same JSON |
| BASE-3 | pass | red log in the notes: `fix1/red.log`, with R1a-R4 failing under mutation; new tests assert behaviour |
| BASE-4 | pass | notes gate numbers; my rerun 56 + 4 passed |
| BASE-6 | pass | English comments that say why, no history |
| BASE-9 | pass | `valid_key` before any record, stops file size bound, O_NOFOLLOW, 0600 temp file + rename, mark is a fixed local path |
| BASE-10 | pass | only the related tests were run |
| BASE-32 | fail | D174 names `confirm` as a trigger, and "Ready to merge once you confirm." is missed (major finding) |
| BASE-35 / USER-13 | pass | cap, dedupe, presence and detection are all decided in code; the model gets only the fixed reason |
| USER-9 | pass | the user's own away still stays (`input_restarts_the_idle_clock_and_the_users_own_away_stays`) |
| USER-19 | fail | common closing waits are let through, so the session stays idle while away (major finding) |

### Files read (round 2)
- crates/vr-ide/src/ai/away.rs — read (diff)
- crates/vr-ide/src/ai/away_stop.rs — read (diff)
- crates/vr-ide/src/remote_ai_tests.rs — read (diff)
- crates/vr-ide/src/ai_away_stop_tests.rs, ai_away_auto_tests.rs, tests/away_hook.rs, docs/commands.md — read (only the test names and assertions in the notes and the diff stat)

## Re-check round 3 — fix round 2 (`git diff 05ac1c1..HEAD`, commit eaa0a52) — APPROVED (1 minor follow-up)

Tests (targeted, `qa-artifacts/AW-2-review/tests3.log`): `--lib -- away remote_ai_tests` 88 passed, 4 ignored; `--test away_hook` 4 passed. Four `remote_ai_tests` cases are `#[ignore]`d, so the strace spies (including the edited SEC-R19 spy) did not run here. I judged that edit by reading it.
Detector probe: `qa-artifacts/AW-2-review/det3.rs`, the shipped source copied unchanged, 53 cases.

### Round-2 findings
| # | Status | Evidence |
|---|---|---|
| major, missed closers | closed | All 9 now block: "…once you confirm.", "Waiting on your review…", "I need your decision…", "Tell me if you want…", "Please advise.", "What would you like me to do next", "Cho tôi biết…", "…báo lại giúp mình nhé.", and the "đã sẵn sàng, bạn chọn một:" list. New closers also block: "waiting on you.", "Let me know your decision.", "How would you like me to…", "Nếu có lỗi thì báo mình nhé.", "…báo lại nha.". These still pass: the 7 round-1 reports, "Tôi đã hỏi bạn hôm qua.", the "Tôi đã chọn phương án 2:" list, "Tôi đã báo lại cho team…", "Đã báo lại kết quả cho QC.", "No need to tell me if it fails…". |
| minor, UI waits on the lock | closed | `shared_decide` tries once on the screen path (`tries = 1` when `!hook`) and returns `Err(Busy)`. `ask_nudge` then resets `w.asked = None`, so the same turn is looked at again next tick and the nudge is never lost. The hook process keeps 50 tries. |
| minor, S8A allowance | closed | The allowance is exactly `ai-away` and `ai-away.input` (`remote_ai_tests.rs:1679`). |

### SEC-R19 judgement (asked by the developer): acceptable
SEC-R19 forbids local env, credentials or local paths crossing the wire, and any read of `~/.claude`, `~/.codex`, `<state>/accounts` or `<state>/ai-login` for a remote window. The presence mark is none of these:
- It is vr-ide's own empty file at a fixed name in `<state>`, opened 0600 with O_NOFOLLOW. No content is read, only its mtime is set and stat'ed.
- Nothing about it is sent to the server. It is not an account folder and holds no secret.

The spy's exception (`l.replace("\"<state>/ai-away.input\"", "")`) is tight. It removes only that exact quoted path, so the same line still fails on any other state path, and `ai-away.input.tmp` or `ai-away.stops` would still fail. The mark does not need to move. One condition: the remote window must stay limited to stat and touch of this file, with no lock, no record and no state write. The S8A allowance above enforces that.

### New finding (minor, does not block)
[minor] crates/vr-ide/src/ai/away_stop.rs:103-109 — `your decision` / `your approval` (Free) block plain reports that mention a past decision
Scenario: while away, a session ends its turn with "Implemented as per your decision in D174.", "Recorded your decision in decisions.md and merged.", "Merged after your approval this morning." or "This follows your decision from yesterday.". The probe returns `Phrase("your decision"/"your approval")` for each, so the session is blocked once and writes one more short report (under the new NUDGE_STOP). The cap bounds it at 3 blocks. A similar, less common line: "When you confirm nothing, the default applies, so I used it." (`when you confirm`).
Fix: make these phrases ask only with a wait word before them in the clause (`need`, `waiting for`, `pending`, `until`, `before`, `for`, `on`), or at the end of the clause (`Stand::Tail`). Add the four lines to the negative tests.

### Rule check AW-2 (round 3)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the diff covers only the round-2 findings and their tests |
| BASE-3 | pass | `fix2/red.log` cited in the notes; new positive and negative test lines |
| BASE-4 | pass | my rerun 88 + 4 passed |
| BASE-9 | pass | screen path never blocks; mark is an O_NOFOLLOW 0600 empty file; spy exception matches one exact path only |
| BASE-32 | pass | D174 `confirm` is now caught ("once/after/when you confirm", "please/can/could you confirm") |
| BASE-35 / USER-13 | pass | detection and lock handling are decided in code; a busy lock only defers to the next tick |
| SEC-R19 | pass | judgement above; the spy still fails on every other state, `.claude` and `.codex` path (spy not run here: ignored) |
| USER-19 | pass | the closers missed in round 2 now block; the false positives left are bounded by the cap (minor) |

### Files read (round 3)
- crates/vr-ide/src/ai/away.rs — read (diff)
- crates/vr-ide/src/ai/away_stop.rs — read (diff)
- crates/vr-ide/src/remote_ai_tests.rs — read (diff + spy context 700-760)
- crates/vr-ide/src/ai_away_stop_tests.rs — skipped: I checked the detector directly with the probe instead

## AW-3 — single verifier (`git -C .claude/worktrees/aw3 diff 7f4c3bb..HEAD`, commit b17a36b) — CHANGES_REQUESTED (1 major, 1 minor uncertain)

Tests (targeted, `qa-artifacts/AW-2-review/tests4.log`): `--lib -- away` 57 passed; `--test away_hook` 5 passed. That includes the new test where another process holds the lock (the test takes about 5 s).
Detector probe: `qa-artifacts/AW-2-review/det4.rs`, the shipped source copied unchanged, 60 cases (`det4.out`).

### (1) `your decision` / `your approval` as `Stand::Wait`
These now come out as expected:
- Let through: "Implemented as per your decision in D174.", "Recorded your decision in decisions.md and merged.", "Merged after your approval this morning.", "This follows your decision from yesterday.", "Proceeding with your decision from D174.", "I did not need your approval for this change."
- Blocked: "Ready for your approval.", "I need your decision on the schema before I continue.", "Blocked until your decision on the schema.", "The PR needs your approval before merge."
- Every earlier result is unchanged: the 9 closers from round 2 block, the reports let through in rounds 1-3 still pass.

Fails: "Based on your decision, I kept the old API." → `Phrase("your decision")`. One contrived line also fails: "Merged before your approval was needed." (`before` is in WAITS).

### (2) Hook lock: wait up to 5 s, then fail closed
- The hook waits up to 5 s against claude's 60 s default hook timeout. vr-ide writes the Stop entry with no `timeout` of its own. The rest of the hook is bounded: stdin is read up to 1 MiB, the transcript tail up to 512 KiB, plus one JSON parse. Worst case is about 5 s plus milliseconds, so the hook always answers before claude would kill it.
- The screen path still tries once (`Duration::ZERO` deadline, `Err(Busy)` handled as in round 3).
- When the lock stays busy, nothing is counted or recorded: the test shows `stopped` stays 0 and no stops file is made.
- A user who has returned is never blocked by this: `stop_answer` checks `saved_of(state)` before the lock (off → no output).
- Holders of `ai-away.lock` inside vr-ide are only `away::with_lock`. Its callers are `update_state` on the UI thread and `shared_decide`, each a short read plus a 0600 write with fsync. The fd comes from Rust `OpenOptions`, which sets O_CLOEXEC, so no child process inherits it. flock is released when the holding process exits or is killed, including when claude kills a hook at its timeout. vr-ide never suspends itself (no SIGTSTP handling; the TUI runs raw). So in normal use nothing in-process holds the lock for long.

### Findings

[major] crates/vr-ide/src/ai/away_stop.rs:349 (`Stand::Wait` → `after.is_empty()`) — a past decision cited at the start of a sentence still blocks; this is one of the cases the brief names
Scenario: while away, a session ends with "Based on your decision, I kept the old API.". `asking_phrase` splits clauses at `,`, so "Based on your decision" is a clause with the phrase at its end, and `Wait` accepts it. The session is blocked and has to write another report. Opening a sentence with "Based on your …" / "Per your …" / "Following your …" is common in reports to the user. The cap bounds the cost to at most 3 forced turns, but this is the case AW-3 was opened to fix.
Fix: accept the end-of-clause position only in the last clause of the closing sentence, or only when nothing but a sentence mark follows. Alternatively, never count it when a citation word comes before the phrase in the clause (`based`, `per`, `following`, `with`, `after`, `as`, `by`, `under`). Add "Based on your decision, I kept the old API." and "Per your approval, I merged." to the negative tests. Optional: drop `before` from WAITS, or require a wait verb before it ("Merged before your approval was needed.").

[minor, uncertain] crates/vr-ide/src/ai/away_stop.rs:800-806 (`Err(Busy) => true`) — while the lock is held for good, failing closed is not bounded by the cap
Scenario: this needs a holder that never releases the lock: a vr-ide process stopped from outside (`kill -STOP`, a debugger) or stuck in I/O inside `write_private`. In that state, while away, every asking stop waits 5 s and is blocked uncounted. The model asks again and is blocked again, with no upper limit, burning turns all night. The cap's "never loop for ever" promise does not hold on this path. It is not reachable in normal use (see above), hence uncertain.
Fix (cheap, deterministic): fail closed only when the input has `stop_hook_active == false`. When `stop_hook_active` is true (this stop follows a block) and the lock is busy, let the stop through. That limits the busy path to one uncounted block per real stop. Add a test that sends `stop_hook_active: true` while the lock is held and expects no output.

### Rule check AW-3
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the diff covers only the Wait stand, the lock deadline and their tests |
| BASE-2 | pass | Stop output on the busy path is the same block JSON; `away_hook` test asserts it |
| BASE-3 | pass | new tests: the busy-lock hook test (block, uncounted, no record) and positive/negative lines for Wait |
| BASE-4 | pass | my rerun 57 + 5 passed |
| BASE-9 | pass | busy path writes nothing; the off check comes before the lock; lock fd is CLOEXEC |
| BASE-32 | fail | the brief's acceptance line "Based on your decision…" must be let through, and it is blocked (major) |
| BASE-35 / USER-13 | pass | lock wait, fail-closed and detection are all decided in code |
| USER-19 | pass | closing waits still block, and fail-closed keeps a busy lock from letting a question through |

### Files read (AW-3)
- crates/vr-ide/src/ai/away_stop.rs — read (diff)
- crates/vr-ide/tests/away_hook.rs — read (diff)
- crates/vr-ide/src/ai_away_stop_tests.rs — skipped: I checked the detector directly with the probe instead
- callers of `with_lock` / the lock file across crates — grep only

## AW-3 re-check (`git diff b17a36b..ff8f686`, D185) — CHANGES_REQUESTED (1 major)

Tests (foreground, targeted): `--lib -- away` 58 passed; `--test away_hook` 5 passed.
Detector probe: `qa-artifacts/AW-2-review/det5.rs`, the shipped source copied unchanged, 69 cases (`det5.out`). 62 come out as expected. The 5 known contrived false positives from earlier rounds are unchanged.

### Earlier AW-3 findings
| Finding | Status | Evidence |
|---|---|---|
| major, "Based on your decision, I kept the old API." blocked | closed | These are let through: "Based on your decision, I kept the old API.", "Per your approval, I merged.", "Following your decision, the schema stays.", "As agreed, with your approval the release went out.", "Proceeding with your decision from D174.". These still block: "Ready for your approval.", "I need your decision on the schema before I continue.", "As you can see, waiting for your approval.", "With that done, I need your approval.", "With the schema done, pending your approval.", "So far so good, now your decision.". |
| minor, a stuck lock was not bounded | closed | `Err(Busy) => stop_hook_active != true`. With the lock held for good, a stop is blocked at most once. The stop after it (`stop_hook_active: true`) is let through, uncounted and unrecorded, and the session goes idle, so the loop is bounded. Test `the_hook_lets_a_stop_after_a_block_through_when_the_lock_stays_busy` also shows that once the lock is free, a stop after a block still gets the normal cap. |

### New finding

[major] crates/vr-ide/src/ai/away_stop.rs:371 (`Stand::Wait if !last && before has a CITES word => false`) — the citation exception overrides a waiting word in the same clause
Scenario: while away, a session ends its turn with "Given that I need your decision, I paused here." or "With the migration pending your approval, I stopped here.". Both are plain waits on the user. Each has a CITES word (`given`, `with`) and a WAITS word (`need`, `pending`) before the phrase in a non-final clause. The arm order makes the citation win, so the probe returns `None`. No block, no nudge: the session sits idle until the user returns, which is the stall USER-19 forbids. D185 says the exception is for "a referential lead word", not for a clause that waits.
Fix: check WAITS first. Make the citation exception apply only when no WAITS word stands before the phrase in its clause, e.g. `Stand::Wait if !last && !before.iter().any(|w| WAITS.contains(w)) && before.iter().any(|w| CITES.contains(w)) => false`. Add both lines to the positive tests.

### Rule check AW-3 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the diff covers only the CITES rule, the busy bound and their tests |
| BASE-2 | pass | Stop output unchanged; busy path either blocks with the same JSON or prints nothing |
| BASE-3 | pass | new tests cover the CITES negatives and the busy path after a block |
| BASE-4 | pass | my foreground rerun 58 + 5 passed |
| BASE-9 | pass | busy path writes nothing; the off check comes before the lock |
| BASE-32 | fail | D185 limits the exception to referential lead words, but it also drops clauses that wait (major) |
| BASE-35 / USER-13 | pass | the bound uses claude's `stop_hook_active` field and is decided in code |
| USER-19 | fail | "Given that I need your decision, …" / "With the migration pending your approval, …" are let through (major) |

### Files read (AW-3 re-check)
- crates/vr-ide/src/ai/away_stop.rs — read (diff)
- crates/vr-ide/src/ai_away_stop_tests.rs — read (added lines)
- $TEAM_WS/decisions.md D185 — read

## AW-3 re-check 2 (`git diff ff8f686..4f296c9`, D185 amended) — APPROVED

Tests (targeted, `-- away` and `--test away_hook`): lib 58 passed, away_hook 5 passed. The run was moved to the background after 180 s; I waited for it to finish before writing this verdict.
Detector probe: `qa-artifacts/AW-2-review/det6.rs`, the shipped source copied unchanged, 77 cases (`det6.out`). 72 come out as expected. The other 5 are the known contrived false positives from earlier rounds, unchanged and not filed.

### Previous major (CITES overriding WAITS)
Closed: the citation exception now applies only when no WAITS word stands before the phrase in its clause (`away_stop.rs:372-378`).
- Now block: "Given that I need your decision, I paused here.", "With the migration pending your approval, I stopped here.", "As the release needs your approval, I paused here.", "Given the PR awaiting your decision, I stopped.", "Per the rules, I am blocked until your decision.", "Based on the plan, I need your approval to merge."
- Still let through: "Based on your decision, I kept the old API.", "Per your approval, I merged.", "Per your approval, I merged before lunch.", "Following your decision, I waited for CI and merged.", "After your approval, the deploy ran.", "As you decided, with your approval recorded, I merged.", "Proceeding with your decision from D174.". In "Following your decision, I waited for CI…", `waited` is not in WAITS and stands after the phrase, so it is let through as it should be.

### Regressions
None. Every earlier result is unchanged: the round-1 reports, the 9 round-2 closers, the AW-3 Wait cases, "Ready for your approval.", "As you can see, waiting for your approval.", "With that done, I need your approval.". The busy-lock bound (`stop_hook_active`) is not touched by this diff; its test passes in the run above.

### Rule check AW-3 (re-check 2)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the diff is one guard on one match arm, plus its doc and two test lines |
| BASE-3 | pass | new positive tests for the CITES+WAITS mix |
| BASE-4 | pass | my rerun 58 + 5 passed |
| BASE-32 | pass | D185 as amended: the citation exception holds only without a waiting word |
| BASE-35 / USER-13 | pass | all decided in code |
| USER-19 | pass | the closing waits in the probe block; past citations are let through |

### Files read (AW-3 re-check 2)
- crates/vr-ide/src/ai/away_stop.rs — read (diff)
- crates/vr-ide/src/ai_away_stop_tests.rs — read (diff stat, 9 added test lines)
