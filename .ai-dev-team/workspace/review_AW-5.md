# Review AW-5 — code + security (round 1 + round 2 diff)

Verdict: **CHANGES_REQUESTED** (1 major, 4 minor). Security: **SECURE** (no finding).
runtime: pending gate (batch mode, COST-38 / USER-20: nothing built or run by the reviewer).

Scope: `git diff ae12f93..498617a` (AW-5) and `git diff 0b024fc..24444ca` (round 2, M9 away refusals), worktree `.claude/worktrees/aw5`.
Tools available: Read, Bash (read-only git/grep/sed/python on scratch copies), Write (this file only), Skill.

## Findings

[major] crates/vr-ide/src/ai/team_cmds.rs:117-121 (with claude_screen.rs:207-221) — a multi-line draft whose first line is empty passes as "empty" and gets typed over
Scenario: the user starts a draft with shift+enter (or ctrl+j) and then types `fix the login test`. claude draws `❯ ` with nothing after it on the prompt row and the text on the next, indented row. The lower rule is within 4 rows, so `input_text` returns `Some("")`, `check` returns `Ok`, and `send` types `/ai-dev-team:hangs-up\r` at the cursor. claude then receives `\nfix the login test/ai-dev-team:hangs-up` as one prompt. The plugin command never runs, the half-written draft is sent, and no notice appears. This breaks "never over a draft" (D202). `input_text` reads only the prompt row. Confidence: high, assuming claude draws continuation rows inside the box, as it does in 2.1.33x. The fixture can show it.
Fix: count the box as empty only when the prompt row is empty **and** every row between it and the lower rule is blank. For example, add a `claude_screen::input_empty(rows) -> Option<bool>` that `team_cmds::check` uses (or have `input_line` return the joined box text). Add a case to `a_draft_or_a_dialog_gets_a_notice_and_nothing` with `agent_text("", "\\n  fix the login test")` expecting `Refused::Draft`. `restart::tick` → `idle()` has the same blind spot, and the same helper closes it.

[minor] README.md:726 — leftover away-mode text
"claude's own mode applies (`dontAsk` in away mode)". vr-ide no longer has an away mode, so the README describes a feature that is gone.
Fix: end the sentence at "claude's own mode applies."

[minor] crates/vr-ide/src/ai/roots.rs:14 — doc line is 137 characters wide
The edit merged two doc lines into one. rustfmt does not wrap comments, so the fmt guard will not catch it, but the rest of the module stays within 100 columns.
Fix: rewrap the paragraph at 100 columns.

[minor] crates/vr-ide/src/ai/run_log_tests.rs (no line, test missing) — nothing tests that old `Switch` lines carrying `"away":true` still parse
The developer says serde ignores unknown fields. That is correct: `Event` is internally tagged and has no `deny_unknown_fields`. But no test proves it. If someone later adds `deny_unknown_fields`, the read path would skip every pre-AW-5 switch line as damaged, and they would silently drop out of the run report.
Fix: add one test that parses a literal pre-AW-5 line with `"away":true` and asserts the `Event::Switch` comes back.

[minor] crates/vr-ide/src/ai/monitor_approve_tests.rs:304 — `rustfmt --check` diff (came in with M9)
The guard runs `cargo fmt --all --check`, so this line, plus the other fmt diffs listed in the notes (orch/runtime, monitor*, watchdog), would turn the batch gate red. AW-5 does not need a round of its own for it. Fold `rustfmt --edition 2024 crates/vr-ide/src/ai/monitor_approve_tests.rs` into the fix round above, or run `cargo fmt --all` once at the batch gate.

## Checked, no finding
- Removal is complete. `git grep` finds no `app.away`, `ai::away`, `"ai.away"`, `ai_auto_away`, `dontAsk` writer, away PreToolUse/Stop hook, `AWAY` mark, `[away]`/`[away_place]` keys or `#away-mode` anchor, apart from the retired lists, the grep test and the vr-config test. New sessions get a fresh settings file (`usage::prepare_channel`) with no away keys, and `rewrite_settings` is gone. No commit from AW-1..AW-3 or S8b leaves a non-away file still coupled to away (checked file by file).
- Behaviour kept. `restart.rs` is the old `restarts`/`start_again`/`plan_roots_restart`, minus the away branch and with state on `AiPanel::restarts`. `claude_screen.rs` matches the old code line for line, except for one `pub(crate)` and one import. `auto_clear.rs` is back to the pre-AW-4 code apart from `type_line` being `pub(crate)`. The switch, the run log and the run report lose only the away field, suffix and refused line.
- The shortcuts type a fixed constant plus `\r` through `type_line` into the active session only. They refuse a tab that is not claude, a remote window, an SSH place, a draft (apart from the major above), a dialog, a scrolled-back view or a missing input box. Each refusal gives one notice. The palette entries are `LocalOnly(AI_TEAM)`.
- The retired hook flags match only `<flag> <absolute path>`, exit 0 before anything else loads, read no stdin and open no editor. With no output, claude goes on as if there were no hook.
- `RETIRED_SETTINGS` keys are skipped before the unknown-key warning and never reach `parse`.
- M9: `UserApproval` is still built only in `approve_confirmed`, reached only from `answer_confirm` button 0. `..._without_the_dialogs_yes` stays.
- Tests use temp state and fake PTYs. They are red on ae12f93 (the modules do not exist there). The moved tests match the old ones line for line.
- The vi palette snapshots look right: sorting by `sort_key` puts "AI: Cập nhật plugin nhóm" first and leaves the other 11 rows unchanged.

## Files read
| File | Status |
|---|---|
| crates/vr-config/defaults/keymap.toml | read |
| crates/vr-config/defaults/settings.toml | read |
| crates/vr-config/src/settings.rs | read |
| crates/vr-config/tests/config.rs | read |
| crates/vr-ide/src/ai/auto_clear.rs | read |
| crates/vr-ide/src/ai/away.rs | read (deleted; old file compared with restart.rs / claude_screen.rs) |
| crates/vr-ide/src/ai/away_stop.rs | read (deleted whole file; callers gone) |
| crates/vr-ide/src/ai/away_team.rs | read (deleted; replaced by team_cmds.rs) |
| crates/vr-ide/src/ai/claude_screen.rs | read |
| crates/vr-ide/src/ai/mod.rs | read |
| crates/vr-ide/src/ai/restart.rs | read |
| crates/vr-ide/src/ai/roots.rs | read |
| crates/vr-ide/src/ai/roots_tests.rs | read |
| crates/vr-ide/src/ai/run_log.rs | read |
| crates/vr-ide/src/ai/run_log_tests.rs | read |
| crates/vr-ide/src/ai/run_report.rs | read |
| crates/vr-ide/src/ai/run_report_tests.rs | read |
| crates/vr-ide/src/ai/switch.rs | read |
| crates/vr-ide/src/ai/team_cmds.rs | read |
| crates/vr-ide/src/ai/usage.rs | read |
| crates/vr-ide/src/ai_away_auto_tests.rs | read (deleted whole file) |
| crates/vr-ide/src/ai_away_dialog_tests.rs | read (deleted; compared with ai_claude_screen_tests.rs) |
| crates/vr-ide/src/ai_away_stop_tests.rs | read (deleted whole file) |
| crates/vr-ide/src/ai_away_team_tests.rs | read (deleted; replaced by ai_team_cmds_tests.rs) |
| crates/vr-ide/src/ai_away_tests.rs | read (deleted; compared with ai_claude_screen_tests.rs) |
| crates/vr-ide/src/ai_claude_screen_tests.rs | read |
| crates/vr-ide/src/ai_team_cmds_tests.rs | read |
| crates/vr-ide/src/ai_tests.rs | read |
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/app_tests.rs | read |
| crates/vr-ide/src/cli.rs | read |
| crates/vr-ide/src/commands/registry.rs | read |
| crates/vr-ide/src/commands/slash.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/main.rs | read |
| crates/vr-ide/src/orch/accounts.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/place_table.rs | read |
| crates/vr-ide/src/remote_ai_tests.rs | read |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_40x12.snap | read |
| crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap | read |
| crates/vr-ide/src/ui/status_bar.rs | read |
| crates/vr-ide/tests/away_hook.rs | read (deleted whole file) |
| crates/vr-ide/tests/hook_roots.rs | read |
| docs/commands.md | read |
| docs/keymap.md | read |
| crates/vr-ide/src/ai/monitor_approve_tests.rs (round 2) | read |
| crates/vr-ide/src/ai/monitor_tab.rs (round 2) | read |

## Rule check AW-5
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | Diff limited to the D202/D203/D207 scope (removal map plus shortcuts plus M9 refusals) |
| BASE-3 | fail | Tests cover each entry path, but the draft check has no case for a draft whose first line is empty (major above). The old-log-line parse has no test (minor) |
| BASE-16 | pass | Reuses `auto_clear::type_line`, the screen readers (moved, not copied) and `place_table` AI_TEAM. No duplicate found |
| BASE-20 | pass | Removal map in the notes matches the diff. Non-away code moved, not deleted |
| BASE-22 | pass | `ai/<name>.rs` and `src/ai_*_tests.rs` follow their neighbours |
| BASE-23 | pass | Palette, `/team hangs-up`/`iam-back`, typed lines and every refusal path tested (`ai_team_cmds_tests.rs`) |
| BASE-2 / BASE-9 | n-o | No data-access or security-default code in the diff |
| COST-1 | pass | One `cargo check` per round through run-heavy (check.log, check_r2.log named in the notes) |
| BASE-42 | n-o | No test-parallelism setting changed |

## Re-check (fix round 1, `git diff 24444ca..9d2bd2b`, D208)
Verdict: **APPROVED**. Security: **SECURE**. runtime: pending gate (nothing built or run).

| Finding | Status | Evidence |
|---|---|---|
| [major] team_cmds.rs: draft with an empty first line | fixed | claude_screen.rs:207-239: `input_box` keeps the old box rule and also returns where the lower rule is. `input_empty` is true only when the prompt row is empty and every row down to the lower rule is `blank` (box sides allowed). It is `None` without a box. team_cmds.rs:100-122: `check` gives `Draft` when the box is not empty and `NoInput` when the box or a dialog is missing. `take_update` still reads only the prompt row. `idle()` uses `input_empty == Some(true)`, so the restart no longer hangs up over such a draft either. Tests: a captured-screen test (`a_draft_below_an_empty_prompt_row_is_not_an_empty_box`), a fake-PTY shortcut case (a third tab with `"\n  fix the login test"` gets `Draft` and nothing is typed) and a roots restart case (same pid, still planned, one start). All three would be red on 24444ca |
| [minor] README.md:726 | fixed | Sentence ends at "claude's own mode applies." |
| [minor] roots.rs:14 | fixed | Rewrapped to ≤100 columns |
| [minor] old-log-line test | fixed | `an_old_switch_line_with_the_away_field_still_reads`: a raw line with `"away":true` reads back as `Event::Switch`, `skipped == 0`. Green on both trees by design, since it guards against a later change |
| [minor] monitor_approve_tests.rs:304 fmt | fixed | The `type Bound` tuple is split as rustfmt does it. Other fmt diffs across the batch: one `cargo fmt --all` at gate 1 (D208) |

Nothing new found. `drawn` can safely run twice: `input_empty` → `input_text` calls it again, and nothing changes. The new tests use temp state and fake PTYs. The `assert_ne!` in the roots test catches a script that no longer contains the prompt row the test edits.

### Files read (round)
| File | Status |
|---|---|
| README.md | read |
| crates/vr-ide/src/ai/claude_screen.rs | read |
| crates/vr-ide/src/ai/monitor_approve_tests.rs | read |
| crates/vr-ide/src/ai/roots.rs | read |
| crates/vr-ide/src/ai/roots_tests.rs | read |
| crates/vr-ide/src/ai/run_log_tests.rs | read |
| crates/vr-ide/src/ai/team_cmds.rs | read |
| crates/vr-ide/src/ai_claude_screen_tests.rs | read |
| crates/vr-ide/src/ai_team_cmds_tests.rs | read |

### Rule check AW-5 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| BASE-3 | pass | The three new draft tests are red on 24444ca. The old-line parse test is a regression guard |
| BASE-1 | pass | Fix limited to the five findings (D208) |
| BASE-16 | pass | `input_empty` shares `input_box` with `input_text`; no second box parser |
| COST-1 | pass | One `cargo check` through run-heavy (check_f1.log in the notes) |
