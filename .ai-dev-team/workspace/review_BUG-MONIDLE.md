# Review BUG-MONIDLE (code + security) — commit e91a27b, base 6001fbf

Tools available: Read, Bash (read-only git/grep), Write (this file only), Skill, SendMessage, SubagentHandback.
Static review only (D-WS2-41: no cargo).

## Findings

[blocker] crates/vr-ide/src/orch/runtime/monitor.rs:987 / :1033 — the crate does not compile: `leader` is shadowed in `run_tick`
Scenario: `run_tick` takes the new parameter `leader: Option<Leader>` (line 983), then `let (board, feature, leader) = { … v.leader.clone() }` (987) rebinds `leader` to the view's `Option<String>`. The `Tick { …, leader, … }` shorthand (1033) then hands an `Option<String>` where `Option<Leader>` is expected → E0308. The build, every test and the gate fail. The tree was not compiled after the fix (the notes say so).
Fix: rename the local, e.g. `let (board, feature, session) = …;` with `leader_session: session.as_deref()`, so `leader` stays the parameter.

[major] crates/vr-ide/src/orch/runtime/monitor.rs:537 — native vs prose is decided by "is there a pin", not by the watched tab, so a native run can lose its verifier gates
Scenario: a native leader's claude process ends (or is between sessions during an account switch). The MCP `on_end` calls `drop_pin` (runtime.rs:327), but the tab keeps `team_grant` until it is closed or restarted. `runtime::tick` still picks that tab as the native leader. `latest_pinned_run()` is then None, so `prose_pin()` reads that native run's record and the tick runs as `Leader::Prose`. The verifier gates are skipped, and a scan starts and takes a slot while a ready review/QC row of that native run waits. That breaks "a scan never blocks a task". Before this change nothing started in this state. The brief requires the native path to stay unchanged.
Fix: let `runtime::tick` say which kind of tab it picked (e.g. `set_monitor_leader(session, run, native: bool)` → `View.native`). In `Ctx::step`, a native tab uses its pin with `Leader::Native` and gets `Hold::NoRun` without one, as before. Only a prose tab uses `prose_pin()` with `Leader::Prose`. Add a mon_run or runtime test with a native tab and no pin → no scan.

[major] crates/vr-ide/src/orch/runtime.rs:1430-1445 — the change in which tab is picked (root cause item 2) has no test
Scenario: the runtime test calls `o.set_monitor_leader(...)` and `o.set_monitor_source(...)` directly (monitor_tests.rs:1387, `prose_leader`). Nothing runs `runtime::tick(app)`. If `team_grant.is_some() == native` goes back to `team_grant.is_some()`, or the `set_monitor_source` line is removed, every new test stays green, but the user's bug comes back.
Fix: add an app-level test using the `team_native_tests` / `usage_leader_tests` harness. A prose team tab (team, no grant, run id + session id) in the served folder must reach the monitor's view (run, leader session, source). A native tab must win over a prose tab of the same folder.

[minor] crates/vr-ide/src/orch/runtime/monitor.rs:676-698 + i18n en.toml:1153 — the NoRun line can give the wrong reason, and a refused run record goes unreported
Scenario: a prose tab is open, but its run record is missing or refused (`run_record::read` Err → `.ok().flatten()?`), or the window has no plugin source yet. The view says "no team leader tab found for this folder" even though the tab is there. The error is dropped without a notice, and the record is read again on every tick.
Fix: have `prose_pin` return why it found no pin, and show that reason in the status (e.g. "the leader tab's run record cannot be read (…)"), with one notice per run id. Cache a refused result per run id.

[minor] crates/vr-ide/src/i18n/en.toml:1161 (vi same key) — "retried at the next due slot" is shown when no retry will happen
Scenario: the second failed attempt reaches `ATTEMPTS`. `failed()` → `skip()` commits the input, and the step is `Ended(stage, Failed)`. The line still promises a retry.
Fix: in `record`, map an end that skipped the input (no pending input left after `ended`) to the skipped wording, or add a `skipped` flag to `Status`.

[minor] docs/team.md:318-320, ~411 — BASE-20 gaps
Scenario: "The Monitor view" does not list the "Starting: the first check comes within seconds" line or the "the monitor did not start in this window" line. Line 320 is left unwrapped (about 120 columns) inside a section wrapped at 100.
Fix: list both states and re-wrap the paragraph.

## Confirmed (no finding)
- Perl incident: `git show e91a27b -- ai/monitor_tab.rs` = one line replaced (`pin: o.monitor_pin()`) plus one comment line. Worktree clean.
- Hold::NoRun returns after a running stage's poll/end and before `saved`/`collect_pass`/`persist`. The cursor and the pending attempts are untouched (the test asserts `cur == default`).
- Hourly cap across restarts: `starts` stays in the store. The HourlyCap `due` comes from the same filtered list. Status lives in memory only and shows "Starting" until the first tick.
- Prose pin: `RunId::new` (16 hex), `run_record::read` (no-follow handles, regular file of this euid, 128-byte cap, Oid parse). Records are never replaced under the same id (rename_noreplace), so the per-id cache cannot go stale. The snapshot comes through the window's `PluginSource::snapshot_for` (owner-checked, as native).
- The stage is spawned exactly as for a native run (`Worker::spawn_monitor`, `WorkerEnv.run = pin`), with the same tools and folders. Redaction (`mon_digest::write`) applies to every digest line, prose transcripts included. The approve path uses `monitor_pin()`, `monitor_identifiers()` and `mon_validate` as before. The PR lane key is the tab's run id (D-WS2-8/D-WS2-42).

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/orch/mon_run.rs | read |
| crates/vr-ide/src/orch/runtime.rs | read (diff + start_monitor, board feed, drop_pin, orphan_leaders) |
| crates/vr-ide/src/orch/runtime/monitor.rs | read |
| crates/vr-ide/src/orch/runtime/monitor_tests.rs | read |
| crates/vr-ide/src/ai/monitor_tab.rs | read (diff; indicator) |
| crates/vr-ide/src/ui/orch_monitor.rs | read |
| crates/vr-ide/src/ui/tests/orch_monitor_tests.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| docs/team.md | read |
| Callees followed: ai/run_record.rs, ai/team_start.rs (obtain/new_run/plugin_source), ai/mod.rs (pin_workers, close, restart grant), orch/tools.rs (latest_pinned_run, drop_pin), mon_digest redaction | read |

## Rule check BUG-MONIDLE
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | fail | The scheduler logic is right (prose leader, no gates, 30 min / done / high lead; mon_run test), but nothing runs while the build is broken (blocker above). The native-tab fallback also misclassifies (major above). |
| AC-2 | pass | `status_line`/`status_text` give one line for every Step/Hold and for no runtime / no monitor / starting. Off → header only. The wrong-reason case is minor (above). |
| AC-3 | pass | `a_prose_path_run_is_scanned…` drives the real MonitorLoop + MonRun with FakeClock, a markdown board and leader + subagent transcripts. The mon_run tests use FakeClock with prose fixtures. |
| BASE-3 | pass | Runtime prose test red on base logic (timeout at monitor_tests.rs:157). The mon_run/view mutation reds are listed for the gate, not yet run. |
| BASE-16 | pass | MonRun, collector, view, run_record and harnesses are reused. No parallel monitor. |
| BASE-20 | pass (minor gap) | Monitor intro, cadence and view status line are updated. Two states are missing and one line is unwrapped (minor). |
| USER-13 | pass | Tab pick, gates, pin and due times are decided in code. The kind should follow the tab, not the pin (major above). |
| USER-21 | pass | Fixtures and notes use neutral names (acme_shop, PROSE_SESSION). No other project is named. |

CHANGES_REQUESTED

## Round 1 — commit b561474 (re-review)

Read only that round's diff (`git show b561474`, 9 files: mon_run.rs, runtime.rs, runtime/monitor.rs, runtime/monitor_tests.rs, ui/orch_monitor.rs, ui/tests/orch_monitor_tests.rs, i18n en/vi, docs/team.md — all read). I also followed the callees and helpers the new tests use (Runtime::for_test/step, app_tests::test_app, AiSession::new, TermTab::fake, team_start::leader_grant, MonitorLoop::take_notices, plugin_fixture::pinned, Usage).

### Earlier findings
| # | Status | Evidence |
|---|---|---|
| 1 blocker (type error in run_tick) | fixed | The local is now `session` (`leader_session: session.as_deref()`). The parameter is `leader: Result<Leader, NoRun>` and goes into `Tick.leader` (same type). I re-read every changed function's types: `t.leader.as_ref().copied()` → `Result<Leader, &NoRun>`; `record(.., t.leader.as_ref().err())` gets an `&mut`→`&` reborrow for `store`; the `failed_stage` closure captures only `store` (&) and a Copy value, so it does not clash with `self.failure_text(&mut self)`; `prose_pin`: `Some(c) => c?`, an `Ok(None)` early return, `map_err` then caching `got.clone()` (`NoRun: Clone`); `Status`/`NoRun` derive `Clone, PartialEq, Eq, Debug`; the `runtime::tick` closure returns a 3-tuple and `unwrap_or((None, None, Leader::Native))`. The test helpers exist with the signatures used. Nothing left that I can see would not compile. |
| 2 major (native without pin read as prose) | fixed | The kind now comes from the tab: `View.prose` is set by `set_leader(.., kind)`. `Ctx::step` calls `prose_pin` only for a prose tab. Otherwise only the native pin counts, with `None if named` → `Err(NoRun::Unbound)` → `Hold::NoRun` before collecting. The base behaviour is kept when no tab is named (pin → Native). Test `a_native_leader_tab_without_its_pin_holds…` has a run record and source present, a scan due and no pin → Unbound, no scan, `monitor_pin()` None; it then binds and the verifier gate holds. |
| 3 major (tab pick untested) | fixed | `the_window_hands_the_monitor_its_prose_team_tab…` runs the real `runtime::tick(&mut app)` with fake team tabs. With a native-only pick (mutation 1d) the first `watched()` is `(None, None, Native, true)`, so the assert fails. With the `set_monitor_source` line removed (1e) the 4th element is false and it fails. With a kind-blind pick, the native phase sees the prose tab and fails. The fixture repo is canonicalized (fx), so `Runtime::step` keeps the injected orchestrator. |
| 4 minor (wrong NoRun reason, silent refusal) | fixed | `NoRun::{NoTab, Unbound, NoSource, NoRecord, Unreadable(why)}` goes into `Status.no_run`. Each reason has its own line, and an unreadable record is shown in warning style with the reason sanitized. The refusal is cached per run id and gets one notice (test with a symlinked record; mutation 1g makes notices > 1). A missing record is not cached. |
| 5 minor (retry promised after the skip) | fixed | `failed()` sets `failed_now = (stage, failures >= ATTEMPTS)`. `record` sets `Status.skipped`, which is kept beside later holds and cleared by a normal end or by switching off. The view uses `st_failed_skipped` (no "retried"). The mon_run and view tests assert both cases. |
| 6 minor (docs) | fixed | The monitor intro has the tab-kind rule and is re-wrapped. "The Monitor view" lists Starting, the NoRun reasons, retried vs skipped and both Not-watching lines. No added line is over 100 columns (the long lines at 307/334/409 were already in the base). |

### New findings
[minor] crates/vr-ide/src/orch/runtime/monitor.rs (`prose_pin`, cache `Ctx.prose`) — a transient read error stops scanning of the run for the rest of the session
Scenario: `run_record::read` fails for a passing reason (EMFILE/ENFILE under fd pressure, EIO, a momentary `open_runs` error). That `Err` is cached as `Unreadable` for the run id, and the record is never read again. The prose run is not scanned until vr-ide restarts or the tab's run id changes, even though the record is fine. The status line and one notice do say so, so it is not silent, hence minor.
Fix: keep the one-notice-per-run-id memory, but either read again after a back-off (e.g. once per `PROBE_EVERY` or minute), or cache only the refusals that are final (symbolic link, not a regular file of this user, too long, no commit id, invalid run id).

### Rule check BUG-MONIDLE (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | The prose tab is picked by `runtime::tick` with kind Prose and scanned on the cadence (round 0 tests and the app-level test). The native path is unchanged: a native tab without a pin holds, and with a pin the gates apply (new runtime test). Green still to be shown at the batch gate (D-WS2-41). |
| AC-2 | pass | One line for every Step/Hold, the five NoRun reasons, retried vs skipped, Starting and Not watching. Tests: `orch_monitor_the_no_run_line_names_its_reason…`, `a_refused_run_record_is_named…`. |
| AC-3 | pass | The real MonitorLoop/MonRun and the real `runtime::tick` with an App, a FakeClock and a prose fixture (markdown board, leader + subagent transcripts, run record). |
| BASE-3 | pass | The round 0 base red was captured. Round 1 has one mutation red per finding (1c–1g), written with the expected failure for the gate. Each mutation is checked by reading above (2: timeout on the Unbound status; 3: watched tuple; 4: notice count; 5: skipped flag). |
| BASE-16 | pass | The existing app/runtime harnesses, `run_record::read`, `Shared::notice` and `MonRun::failed` are reused. No new monitor path. |
| BASE-20 | pass | docs/team.md matches the code (tab kind, status list, both Not-watching lines). |
| USER-13 | pass | Tab kind, pick order, hold reason, cache and retry vs skip are all decided in code. The kind follows the tab. |
| USER-21 | pass | Only neutral fixtures (PROSE_SESSION, NATIVE_RUN, acme_shop). |

APPROVED
