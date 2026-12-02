# Review M5b

(The round-1 verdict file did not survive the machine move; the round-1 findings are taken from the leader's brief and `04_dev_M5b.md` `## Fix round 1`.)

## Re-check round 2

Scope: worktree `.claude/worktrees/m5b`, branch team/m5b, `git diff 1704d23..cdfac3c` (65a5ea2 WIP + cdfac3c). Skills: code-review-checklist, security-review-checklist.

Verdict: **APPROVED M5b** (findings 1-3 closed; finding 4 closed in the tools layer, and its call-site wiring is a safe interim, see m1; finding 5 handled by D172). 3 minor findings below.

### Files read
| File | Status |
|---|---|
| crates/vr-ide/src/orch/tools/monitor.rs | read (whole diff; plus report_findings / monitor_status / new_overrides lock scopes) |
| crates/vr-ide/src/orch/tools/monitor_tests.rs | read (whole diff; plus the 7 tests named in the QC mapping) |
| crates/vr-ide/src/orch/tools.rs | read |
| crates/vr-ide/src/orch/runtime.rs | read |
| crates/vr-ide/src/orch/mon_override.rs | read (diff + `for_leader`, `list`) |
| crates/vr-ide/src/orch/mon_override_tests.rs | read |
| crates/vr-ide/src/ai/mod.rs | caller only: `start_run` 1280-1395, `leader_overrides`, `pin_workers` (not in the diff) |

### Findings

[minor] crates/vr-ide/src/ai/mod.rs:1390 (pin_workers → `o.pin_run`) and 02_tasks.md: the F4 follow-up lives in one log line only
Scenario: the interim is safe. `for_leader` (1283) → spawn → bind → `pin_workers` (1390) all run on the UI thread, so the Monitor view of the same process cannot add an override in that window. Only another vr-ide instance appending within those milliseconds is missed, and the miss is narrow: that override is not listed in this leader's `monitor_status`, but it stays in overrides.md and reaches the next leader start. Nothing is overwritten or lost. This matches the reviewed 1704d23, so the tiny race is acceptable as an interim. Two wider gaps also close only with the wiring. (a) `pin_workers` returns early (no commit, no source, no orch) without any `start_leader_view`. The baseline is then taken at the first `monitor_status`, so every override added between the start and that call is hidden from this leader. (b) A listing that cannot be read at the pin leaves `overrides_at_start` None. The first readable status then takes everything as the baseline, so an override approved while the listing was unreadable is never shown to this leader. The only record of the wiring is board line 1444 ("F4 wiring in ai/mod.rs after M8 merges"), which relies on the leader remembering it (project CLAUDE.md).
Fix: put a board row (after M8, file `ai/mod.rs`) that does three things. Pass `overrides.kept` from `start_run` as `Some(kept)` into `pin_run_with_overrides`, also when `overrides.error` is set (kept is then empty, which is correct). On `pin_workers`' early-return path, still start the leader view with `Some(kept)`. Add a test that a native start hands the prompt's keys to the view.

[minor] crates/vr-ide/src/orch/tools/monitor.rs:316-319 (open_monitor_stage re-open): `init_ok` is carried to whatever session re-opens the same key
Scenario: M6b restarts a monitor session for the same (scan_id, stage) and calls `open_monitor_stage` again. The slot keeps `init_ok = true` from the previous session, so the new session's `report_findings` is accepted before its own init event has been checked. This fails open until `monitor_init` runs for the new session. Keeping `refused` is right (fail closed). The caller (M6b) does not exist yet.
Fix: on re-open, keep `refused` but reset `init_ok` to false (the new session must pass its own init). Alternatively, document re-open as same-session only and have M6b use a fresh key per session. Add one assert to `an_init_before_the_stage_opened_counts_and_a_bad_one_sticks`.

[minor] crates/vr-ide/src/orch/tools/monitor.rs:834: the merge filter compares the stored routing flag, while leader visibility is `leader_run_fix(r)`
Scenario: an open run-fix was stored with `user_item = false`, and a later build's effect lexicon classifies it as a user item (`leader_run_fix` re-checks `is_user_item` at every read). A new leader run-fix with the same rule_ref still matches `r.user_item == a.user_item`. It is then counted as `merged_into` a record the leader cannot see, so the leader is not told. This is unreachable today, because scans are not wired before M6b. Once D172 closes earlier-run run-fixes at run start, it needs a lexicon change within one run.
Fix: filter on effective routing: `leader_run_fix(r) == !a.user_item` (and `r.finding.class == RunFix`).

### Judgement on the open items
- F4 interim: safe until M8 merges (see m1); not a blocker or major. The tools-side change is complete. `Orchestrator::pin_run_with_overrides` → `ToolEnv::pin_run_with_overrides` → `start_leader_view(Some(keys))` keeps the prompt keys, and `fill_baseline` fills only the landed part. `ForLeader.kept` matches the prompt exactly: over-cap entries go to `dropped`, the prompt is still set when the snapshot write fails, and a listing error gives an empty kept and no prompt.
- QC test mapping (`04_dev_M5b.md` § QC tests): checked against the tree. All 8 targets exist and assert what the QC names say. Role refusal: `workers_and_…never_reports`. Once per stage then the draft accepted: `the_monitor_reports_once_…` ("already reported" + `open_draft`). Hostile text: wrapper test plus the new escapes test (CSI, OSC 0, OSC 8, fake JSON). Status without user items: covered. Ack reason empty or zero-width refused: `the_leader_acks_…`. Flag at 2 and not at 1: covered. Overrides baseline: 4 tests. Init check: extra tool, missing report, plugin object and string, team agent, duplicate. The mapping is sound. The round-2 qc re-writes the file anyway.
- Red proofs red1–red5: logs lost, not re-run. I traced each new test statically against 1704d23. F1: the same rule_ref + RunFix filter merges, so `kept` is `merged_into` and the test fails. F2: `baseline()` gave an empty set (not None), so both old and new overrides are listed (2 ≠ 1). F3: 1704d23 has no `init_ok` gate, so the report is accepted. F4: the signature changed; the mutation ignoring the keys re-lists and leader 7 sees 0. Each test is red on the old code and green now. red8 is verified: log FAILED at monitor_tests.rs:1103, and `monitor.rs.orig` is byte-equal to `cdfac3c:…/monitor.rs`.

## Rule check M5b
| Rule | Result | Evidence |
|---|---|---|
| R1-F1 run-fix merge respects routing | pass | monitor.rs:834 `r.user_item == a.user_item`; `a_leader_run_fix_never_merges_into_an_open_user_item`, `a_user_item_never_merges_into_an_open_leader_run_fix` (also same routing still merges); static red trace on 1704d23. Residual: m3 (minor) |
| R1-F2 grant baseline order-free | pass | `GrantView::fill_baseline` (monitor.rs:186-215) fills each missing part; called from `Desk::view` (start_leader_view, monitor_status) and `set_monitor` for every grant; `new_overrides` lists nothing without a baseline (monitor.rs:597-604); tests `a_grant_pinned_before_the_store_came…`, `a_grant_that_asked_for_status_before…`; lock order desk→store only (store never held while taking desk) |
| R1-F3 init check fails closed | pass | `Slot.init_ok` gate (monitor.rs:415-421) before `reported`; Err sticks (`note_init`); early inits kept, Err wins, bounded MAX_STAGES=4 (an evicted one leaves the stage refused); close drops the early entry; tests `a_report_before_a_checked_init_is_refused`, `an_init_before_the_stage_opened_counts_and_a_bad_one_sticks`. Residual: m2 (minor) |
| R1-F4 override baseline = prompt listing | pass (tools layer); call site deferred, safe interim | `ForLeader.kept` (mon_override.rs:854, 872-876); `pin_run_with_overrides` (runtime.rs:372, tools.rs:2505); `start_leader_view(.., Some(keys))`; tests `the_override_baseline_is_the_listing_the_prompt_was_built_from` + kept assert mon_override_tests.rs:439. ai/mod.rs:1431 still `pin_run` (None) = 1704d23 behaviour; m1 |
| R1-F5 run-fix ↔ run tie | pass (n/a code) | D172: M6b/M9 close or mark earlier-run run-fixes; note in 04_dev_M5b.md; no store-model change in the diff |
| SEC-M3 | pass | a report is taken only after a checked Ok init and once per stage (monitor.rs:411-426); a monitor report before init is refused with nothing stored (test) |
| SEC-M8 | pass | a leader run-fix never merges into a user item and the reverse (F1 tests); `wrapped`/`one_line` strip CSI/OSC (new escapes test, red8); user items absent from status (`counts.user_items`) |
| SEC-M13 | pass | hostile text stored byte for byte, shown as one line of data without control chars (escapes test asserts stored == input and no `\u001b`); secret refusal unchanged (M4 `check_finding`) |
| AC-M6 | pass | merge by code with routing; wrapper; ack/flag tests unchanged and green (related1.log 59 passed) |
| AC-M12 | pass | overrides added after the grant start are listed in its next status, independent of call order; prompt-listing baseline in tools; interim pin re-list per m1 |
| AC-M13 | pass | landed notes once per grant; a landing before the store came is not repeated, one after is listed once (`old_and_new` helper asserts `landed: P-2`) |
| BASE-51 | pass | red8 from `fix1/monitor.rs.orig`; orig byte-equal to the committed monitor.rs (`cmp` SAME); worktree status clean at cdfac3c |
| Test/gate evidence | pass | related1.log `59 passed`; escapes-green.log; guard.log `exit=0`; guards-tests.log `9 passed`/`2 passed`; full lib 2804 passed, 9 failures all on the known-red list (rerun: the docker test passed) |

## Re-check round 3

Scope: worktree `.claude/worktrees/m5b`, `git diff cdfac3c..90434ff` (one commit, 90434ff). Skills: code-review-checklist, security-review-checklist. Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

Verdict: **APPROVED M5b**. QC finding 1 (built-in plugins refused) is fixed, and so are m2 and m3 from round 2. No new findings.

### Files read
| File | Status |
|---|---|
| crates/vr-ide/src/orch/stream.rs | read (whole diff; plus `clip`, `MAX_ITEMS`) |
| crates/vr-ide/src/orch/tools/monitor.rs | read (whole diff; plus `open_monitor_stage`, `close_monitor_stage`, `monitor_init`) |
| crates/vr-ide/src/orch/tools/monitor_tests.rs | read (whole diff; plus the `init` helper) |
| crates/vr-ide/src/orch/worker.rs | caller context only: `monitor_claude_args` 499-541 (not in the diff) |
| $TEAM_WS/qa-artifacts/M5b/qc/real_init_event.json, fix2/*.log, reds*.out | read |

### Can a plugin that is not built in pass by spoofing path or source?
- **Where the fields come from.** `path` and `source` are written by the claude CLI's plugin loader. Neither the plugin manifest nor the monitor model sets them. An installed plugin reports its absolute install folder as `path`. A user could name a marketplace "builtin" and get `x@builtin` as `source`, but `path` would still be the cache folder, so the entry is refused. Both fields must match independently, and `source` must equal the entry's own `name` + `@builtin`. Clipping cannot create a false match: when the name is clipped to 256, the 265-byte source it would need cannot survive a 256 clip either.
- **What the launch already removes.** `monitor_claude_args` passes `--setting-sources=` (so the user's enabledPlugins are not loaded), `--strict-mcp-config`, `--tools <read-only>`, no `--plugin-dir` and no `--agent`. Under this argv, the only plugins that can still load are the CLI's own built-ins and managed-policy plugins. A managed-policy plugin comes from a marketplace, carries a real `path`, and is refused (fail closed: the stage stops, nothing is exposed).
- **What else bounds it.** The exact tool set: any plugin MCP tool or extra built-in appears in `tools` and is refused. The absence of Skill, Agent, Bash, Write and Edit means plugin skills and agents cannot be invoked. The tool check does **not** bound hooks or injected context: the CLI runs those outside the tool list. For a spoofed plugin, the path/source check and the argv are the only barrier. Passing it requires the CLI itself to label the plugin built-in, which puts it at the same trust level as the CLI binary. Residual: this relies on CLI internals that are not visible here (`uncertain`, not a finding).
- **Is this the narrowest rule that works?** Yes. A `cc-plugin-` name prefix adds nothing, because the trust anchor is `path`, which the CLI controls, not the name. Pinning the exact five names would refuse every stage on the next CLI release that adds or renames a built-in. That would fail closed, but it would also stop monitoring with no gain against an attacker. Every unknown shape (null, non-list, bare string, non-string field, missing field, overflow past 256) maps to `path: None` and is refused. Tests pin each case, and red1-red5 show each guard is load-bearing.

### Round-2 items
- m2: closed. A re-opened slot takes only `refused`, and `init_ok` starts false (`a_stage_opened_again_needs_its_new_session_init_checked`). Note for M6b, not a finding: re-open must happen before the new session is spawned (or close first). Otherwise the new session's early init can land on the old slot and be dropped by the reset. That fails closed (the report is refused), so it does not open anything.
- m3: closed. `to_leader` is shared by `leader_run_fix` and the merge filter (monitor.rs:858-860), and both sides are compared by effective routing (`a_leader_run_fix_never_merges_into_one_the_leader_cannot_see`).

### Findings
None.

## Rule check M5b (round 3)
| Rule | Result | Evidence |
|---|---|---|
| SEC-M1 (init part) | pass | `cli_builtin` (monitor.rs:150-155) is the only allow path: non-empty name, not `ai-dev-team*`, `path == "builtin"`, `source == <name>@builtin`. `plugins()` (stream.rs:228-257) fails closed on every other shape and on overflow. Tests: real 2.1.334 event passes; 13 negative shapes plus overflow are refused. red-before + red1-5 FAILED (fix2/red-before.log, reds.out, reds2.out). Live denial is still "not verified live" (D178) |
| SEC-M3 | pass | re-open resets `init_ok`, and the refusal stays sticky (monitor.rs:336-340). The new test is refused with nothing stored before a fresh init and accepted after |
| SEC-M8 | pass | a leader run-fix never merges into a record the leader view hides (shared `to_leader`, new test). Earlier user-item and escape tests unchanged (related2.log 73 passed) |
| SEC-M13 | pass | unchanged this round; the escapes test is still green in related2.log |
| AC-M6 | pass | run-fix merge by code with effective routing (monitor.rs:855-861) |
| AC-M12 | pass | not touched this round; baseline tests green (related2.log) |
| AC-M13 | pass | not touched this round; landed-note tests green (related2.log) |
| BASE-51 | pass | `fix2/monitor.rs.fixed` and `fix2/stream.rs.fixed` are byte-equal (`cmp`) to 90434ff; `cmp: both restored` in reds2.out; worktree status clean |
| Gate evidence | pass | related2.log `73 passed; 0 failed`; guard.log finished with no warning (fmt + clippy -D warnings); guards-tests.log `9 passed` / `2 passed` |
