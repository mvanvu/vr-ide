# AW-1 Away mode — developer notes

Worktree `.claude/worktrees/aw-1` (branch `team/aw-1`, from master 2a8cc8a). Not committed (the
leader commits).

## What was built

- `crates/vr-ide/src/ai/away.rs` (new): the away state (`App::away`), the toggle command
  `ai.away` "AI: Away Mode", phrase detection, the state file `<state>/ai-away`
  (`{"on":bool,"denied":n}`, 0600, temp + rename, read without following a link, ≤ 4 KiB), the
  settings edit, the PreToolUse hook (`run_hook`, `hook_answer`), dialog detection on the screen
  and the PTY fallback state machine (`next`), the loop tick and the status-bar text.
- Settings: every claude session vr-ide starts while away gets in vr-ide's own `--settings`
  file `permissions.defaultMode = "dontAsk"` and
  `hooks.PreToolUse = [{matcher: "AskUserQuestion|ExitPlanMode", hooks: [{type: command,
  command: "'<exe>' --ai-away-hook '<state>/ai-away'"}]}]`. Other keys (statusLine, the team
  leader's allow list) stay. Off removes exactly these again (tested: off(on(x)) == x).
- Hook: `vr-ide --ai-away-hook <state file>` (main.rs dispatch before everything else, like the
  statusLine helper; cli.rs parses exactly two arguments with an absolute path). It reads the
  away state on every call: denies `AskUserQuestion` / `ExitPlanMode` with the brief's reason
  (`permissionDecision: "deny"` JSON on stdout), says nothing for any other tool, and says nothing
  once away is off. Always exit 0.
- Running sessions: their settings files are rewritten in place on every toggle (and kept in step
  by the tick), through `usage::rewrite_settings` (same private-folder / name / regular-file rules
  as the report, temp + rename).
- PTY fallback: every loop pass, while away, each running claude session's screen is read at most
  every 250 ms. A permission dialog ("Do you want to …?" / "Would you like to proceed?" with
  numbered `Yes…` and `No…` choices) or the AskUserQuestion widget (`Type something.` choice with
  `Chat about this` or `Esc to cancel`) gets Esc (claude's "No, and tell Claude what to do
  differently (esc)" / cancel). Once the dialog is gone (300 ms settle) vr-ide types the away
  line (`away::NUDGE`), and after another 300 ms, only if no dialog shows, Enter. Rate limit: one
  refusal per session per 2 s; a dialog still there after 3 Esc presses is left alone until it
  goes. One warning notice per away period; every refusal is counted in the state file.
- Off: settings restored for all running sessions, new sessions start without the keys, notice
  "Away mode off: N prompts were refused while you were away".
- Toggle sources: the command / key, and the user's own typed lines in an AI tab (keys and pastes,
  through `send_typed`): "treo máy" on; "ngưng treo máy" (also "ngừng"), "tôi quay lại", "tôi ở
  máy" off. Lower case, Vietnamese marks folded (precomposed and combining), words matched as a
  whole sequence anywhere in the line; off phrases win. Any other text keeps the state (USER-9).
- Global: the state file is shared by every vr-ide window; each window re-reads it when its
  stamp changes (at most once a second) and follows it.
- Status bar: ` AWAY ` (vi ` TREO MÁY `) at the bar's right end in the warning colour while on.
- i18n: `cmd.ai.away` and a new `[away]` section in en.toml and vi.toml.
- Docs: docs/keymap.md (global and `[ai]` rows), docs/commands.md "Away mode".

## Key (USER-5)

Checked every keymap: `crates/vr-config/defaults/keymap.toml` (global, editor, explorer,
palette, terminal, ai), the removed-key lists in `crates/vr-config/tests/config.rs`
(ctrl+f2..f5 were removed by the user, so not reused) and app_tests. `ctrl+f10` is bound
nowhere, is not a desktop key (GNOME takes no ctrl+F-key), and reaches the window. It is bound
global and repeated in `[ai]` so it works from a focused AI session (where the user types).

| Command | Title | Key | Context |
|---|---|---|---|
| `ai.away` | AI: Away Mode | `ctrl+f10` | global, repeated in `[ai]` |

Place table: `("ai.away", Any)` (a state flag of this vr-ide; a remote window's sessions get the
screen fallback).

## Verified against claude 2.1.332 (installed binary, strings only; no claude was run)

- `dontAsk`: "'dontAsk' - Don't prompt for permissions, deny if not pre-approved." and
  `defaultMode` accepts `dontAsk`.
- Permission prompt choices: `{label:"Yes",value:"yes"}`, the "Yes, and don't ask again …"
  entries, `"No, and tell Claude what to do differently " + "(esc)"` → Esc is No.
- AskUserQuestion widget rows: "Type something.", "Chat about this", "Review your answers",
  "Submit answers"; footer "… Esc to cancel".
- Settings reload: the `--settings` file is the `flagSettings` source; the change detector's path
  list skips it (`for(let p of ws){if(p==="flagSettings")continue;…}`) and its content is pinned
  at start (`flagSettingsFilePinnedContent`). So claude does NOT reload a rewritten `--settings`
  file: the in-place rewrite only helps a re-read, and running sessions are covered by the hook's
  per-call state check (question denial follows the toggle at once) and the PTY fallback. A
  running session started without away keeps prompting for permissions in its UI; the fallback
  answers those. A session started while away keeps `dontAsk` after away turns off until it is
  restarted (calls that are not pre-approved are denied, not asked); the hook stops denying
  questions at once.

## USER-13 (vr-ide code decides)

- Refusing: vr-ide's settings (`dontAsk`) and vr-ide's own hook binary decide; the model is never
  asked to refuse.
- Answering on screen: vr-ide reads the screen, decides it is a dialog, presses Esc itself; the
  decision function (`away::next`) can only emit Esc while a dialog shows (property test).
- Injecting the away line: vr-ide types it and presses Enter itself, after checking no dialog
  shows; the model only reads it.
- Toggling: vr-ide detects the user's phrases in its own input path; nothing relies on the model
  noticing "treo máy".
- Counting and reporting: vr-ide counts refusals in its state file and shows the summary.

## Remote windows

AI sessions of an SSH workspace run on the server (`ai/remote.rs`: no usage files, no settings
path vr-ide can write, and the hook binary is not on the server). They get the PTY fallback only
(the screen is local), and one warning per away period says so (place marker). Tested with a
session marked remote.

## Files touched

- new: `crates/vr-ide/src/ai/away.rs`, `crates/vr-ide/src/ai_away_tests.rs`,
  `crates/vr-ide/tests/away_hook.rs`
- `crates/vr-ide/src/ai/mod.rs`: 3 lines only — `pub mod away;`, `away::on_prepared(app, &files)`
  in `usage_files` (the new settings file gets away's keys before the tool starts), and
  `away::typed(app, bytes)` in `send_typed`. HU-0 also edits this file; the merge is by line.
- `crates/vr-ide/src/ai/spawn.rs`: not touched.
- `crates/vr-ide/src/ai/usage.rs`: `rewrite_settings` (new fn only).
- `crates/vr-ide/src/main.rs` (hook dispatch), `cli.rs` (`AI_AWAY_HOOK_FLAG`, `ai_away_hook`),
  `app.rs` (`away` field), `event_loop.rs` (tick call), `commands/registry.rs` (group),
  `place_table.rs` (row), `ui/status_bar.rs` (right-end mark), `lib.rs` (test module),
  `i18n/en.toml`, `i18n/vi.toml`, `crates/vr-config/defaults/keymap.toml`,
  `crates/vr-config/tests/config.rs`, `docs/keymap.md`, `docs/commands.md`.
- Not touched: session.rs, the PTY core (vr-term), spawn.rs, the user's settings files.

- Also: `place_audit_tests.rs` (`ai/away.rs` on LOCAL_STATE, with its runtime check), the two
  Vietnamese palette snapshots (`palette_vi_80x24`, `palette_vi_40x12`: the new command row
  "AI: Chế độ treo máy  ctrl+f10" sorts first among the AI commands).

## Remote window and SEC-R19

The strace spy `remote_ai_server_session_reads_no_local_account_state` forbids any access under
the local state folder from a remote window, so in a remote window away mode has no state path:
it is kept in that window's memory only (toggle, status bar and the screen fallback work; other
windows do not see that window's toggle). Local windows share the state file.

## Tests

- `ai_away_tests.rs` (14, fake claude scripts / fake PTYs): phrases on/off with case and marks;
  typed lines toggle, other text keeps away on, state file 0600, a second App on the same state
  folder (restart) is away, another window follows the file; command toggle + status text; the
  phrase typed into an AI tab (paste + Enter) toggles; settings JSON carries dontAsk and the hook
  only while away and off restores it exactly; new and running sessions' settings files get and
  lose the keys; hook answer denies AskUserQuestion / ExitPlanMode with the reason and allows
  others; state file bounded and not following links; dialog detection on captured samples
  (boxed Bash prompt, ruled edit prompt, plan prompt, AskUserQuestion widget) and on non-dialogs
  (limit dialog, replies, idle box, scrolled-off prompt); never-Yes property test (40 000 random
  steps: only Esc or nothing while a dialog shows) and the Esc → line → Enter sequence with the
  rate limit and the 3-Esc give-up; end to end on a fake claude in a PTY: the bytes it gets are
  exactly Esc + the away line + Enter, one notice, count 1 in the state file, off summary says
  1; without away nothing is sent; a remote session gets the fallback and one place notice.
- `tests/away_hook.rs` (2): the real binary as the hook: denies while the state file says on,
  silent for other tools, garbage and when off or missing.
- Results: `cargo test -p vr-ide --lib` 2138 passed, 0 failed (13 ignored);
  `cargo test -p vr-config` 36 + 29 + 8 passed; `--test remote_guard` 11 passed;
  `--test away_hook` 2 passed; `cargo fmt --all --check` clean; `cargo clippy -p vr-ide -p
  vr-config --all-targets -D warnings` clean. One run saw
  `ai_switch_tests::a_late_switch_answer_leaves_a_switch_in_another_phase_alone` time out while
  every heavy slot was busy; it passed alone and in the next full run (load flake, not AW-1).

## Fix round 1 (review CHANGES_REQUESTED, leader decisions, USER-13)

1. `dialog()` is stricter: a choice row under claude's select cursor `❯` is required, and the
   dialog must be the bottom block: no input box row (`❯ `, `> text`) and no `? for shortcuts`
   below its first choice. Trailing blank rows are ignored (claude draws from the top).
   NOT_DIALOGS gained the reply-text samples ("  Do you want to keep the old API?" with
   `1. Yes` / `2. No`, with and without the input box under it, and with a `❯` in the reply).
2. Restart after off: `on_prepared` records the settings files whose tool started with away's
   keys (`started_away`). When away goes off (this window's toggle or another window's, seen by
   the sync), each such running local session is planned for a restart (`restarts`). At its
   idle point, by the account switch's rules (quiet ≥ 1 s, `switch::start_screen` = Ready,
   input box empty, no dialog, no "esc to interrupt", no switch under way, conversation id
   known) vr-ide hangs the run up, kills it after `switch::END_WAIT`, gives up with a notice
   after `KILL_WAIT`, and once it exited starts it again through `restart_in` (made
   `pub(crate)` in ai/mod.rs, one word) or a team tab's copy check, i.e. by id with
   `--resume <id>`; the new settings file has no away keys. The off notice names how many
   restart (`away.off_restart`). Away on again before that drops the plan.
3. State writes: `update_state` takes `<state>/ai-away.lock` (flock, 150 ms bounded), re-reads
   the file and writes from its values. A refusal (`add_denied`) only adds to `denied`; `on` is
   written only by a toggle or a phrase (`set`). A window whose write found the file saying
   another `on` drops its stamp so its next sync reads and follows the file. The off summary
   counts every window's refusals.
4. Hook: `state_of` tells Missing (off), Read, Unreadable (a link, not a regular file,
   > 4 KiB, bad JSON, no `on`). The hook denies the question tools on Unreadable (fails
   closed); a window keeps its own state on Unreadable.
5. Phrases count only as the whole typed line (folded: case, marks, punctuation, spaces).
   Negative tests: "đừng treo máy", "máy bị treo", "làm treo máy", "ok, treo máy nhé",
   "tôi quay lại rồi", "sao ngưng treo máy vậy". Real remote-window test: `become_remote` with
   vr-remote's testkit; the toggle and the phrase work, the state file is never created.
6. The away line is not typed again when the input box already holds it (`input_text` reads the
   boxed prompt row, not the conversation above). Right before Enter the screen is read again
   and Enter is skipped (Esc first) if a dialog shows; the comment at that spot names the
   remaining gap (between that read and the write; after Esc claude waits at its input box with
   no turn running, so nothing of its own opens a dialog then).

New tests: `a_remote_window_keeps_away_mode_in_memory_only`,
`two_windows_share_the_count_and_never_undo_a_toggle`,
`an_unreadable_state_file_leaves_a_window_as_it_was`, `the_input_box_text_is_read`,
`sessions_started_away_restart_on_their_conversation_once_away_is_off` (fake idle claude: the
away-started tab restarts with `--resume <id>` and clean settings, the one started before away
keeps its pid), `a_restart_waits_for_the_conversation_id`; tests/away_hook.rs
`the_hook_denies_questions_when_the_state_file_is_unreadable` (bad JSON, > 4 KiB, a link to an
"off" file, no `on` key).

Round 1 results (machine load 10–14 the whole time, other teams' heavy jobs in both slots):
- `cargo test -p vr-ide --lib -- away`: 20 passed (all AW-1 tests).
- Full `cargo test -p vr-ide --lib`: 2142 passed and 2 failed in the first full run (and
  2138/6 in a second, 521 s long). Every failure except one passed when run again alone:
  team_cleanup_unlinks_a_symlink, agent_views_never_wait, a_team_tab_switches_with_the_plugin_dir,
  a_file_over_the_cap_says_too_large_once, git_never_runs_on_the_ui_thread,
  stall_tick_kills_only_the_silent_child, remote_lifecycle_disconnect_ends_terminals.
- `remote_ai_tests::remote_ai_server_session_reads_no_local_account_state` (the strace spy)
  fails every time now ("waiting for FAKE ready"). It also fails the same way with
  worktree m4's test binary, which has no AW-1 code, so the cause is the environment (strace
  under this load), not AW-1. It passed in round 0. The leader should run it again on a quiet
  machine.
- `--test away_hook` 3 passed; vr-config `config` 29 and `languages` 8 passed;
  `--test remote_guard` passed 10 of 11 twice, a different timing test failing each time
  (home_overlap_sweep once, reports_late_effects_of_a_step at 821 s once); each passed in the
  other run.
- `cargo fmt --all --check` clean; `cargo clippy -p vr-ide -p vr-config --all-targets -D
  warnings` clean.

## Fix round 2 (re-check CHANGES_REQUESTED)

1. `dialog()` works on the choice block that holds the lowest `❯` row: choice rows joined by at
   most 3 rows that are none of blank / question / input row (option descriptions, the rule
   between the widget's choices). The permission question must stand right above that block
   (at most two blank rows between); the Yes / No / Type something checks use only the block's
   choices; the bottom-block rule (no input row) starts at the block. A reply's list, a markdown
   diff's `1. item` rows and an echoed `> prompt` above the dialog no longer hide it. Tests:
   `UNDER_A_LIST`, `MD_EDIT` (an Edit dialog of notes.md whose diff has `1. First item` rows),
   `AFTER_AN_ECHOED_PROMPT`, and the question widget under a reply list.
2. `idle()` also requires claude's footer (the rows under the input box's lower rule) to name
   no background work. claude 2.1.332's pill texts, from the binary: `1 background task` /
   `N background tasks`, `N background agents`, `N background dynamic workflows`,
   `N background commands`, `N teams`, ultraplan. Matched words (lower case): background,
   shell, team, agent, workflow, monitor, ultraplan; a screen without a recognisable box
   counts as busy. Test: `a_restart_waits_while_background_work_runs` (footers
   `1 background task · ↓ to view`, `2 background agents`, `1 shell`: no restart in 2.4 s, the
   plan stays).
3. State writes never block and never write `on` from a refusal: `update_state` tries the
   lock once (non-blocking); a busy lock leaves the write owed (`owed_toggle`,
   `owed_denied`) and `tick` tries again. A refusal adds to the count only when the file reads
   fine (its own `on` kept); an unreadable file is left untouched and the count waits. Until
   this window's own toggle is written, the window follows that toggle, not the file. Test:
   `a_refusal_never_writes_on_and_a_busy_lock_waits_for_a_later_tick` (unreadable file
   untouched, count added later as 5 + 2 = 7 with `on` kept; with another holder of the lock
   `set(false)` returns at once, the file keeps `on` until the lock is free, then holds
   `(false, 7)`).

Round 2 results: `-- away` 22 passed; full `cargo test -p vr-ide --lib` 2144 passed, 2 failed:
`team_cleanup_gives_up_a_hung_scan_and_frees_the_lock` (timing; passed alone) and the strace
spy `remote_ai_server_session_reads_no_local_account_state`, which fails the same way with
m4's binary that has no AW-1 code (see round 1). vr-config 36 + 29 + 8 passed; fmt and clippy
`-D warnings` clean. `--test away_hook` 3 passed, `--test remote_guard` 11 passed.
target-aw1 cleaned with `cargo clean --target-dir target-aw1`.

## Fix round 3 (re-check round 2: point 2 unsafe)

1. The footer check is an allow-list (`footer_idle`, replaces the word list): a session is idle
   only when every row under the input box's lower rule is empty or made of parts (split on
   `·` and wide gaps) each of which is `? for shortcuts`, a mode hint (lower-case words ending
   in ` on`, an optional mode glyph before, optional `(shift+tab to cycle)` after), or a piece
   of vr-ide's own statusLine row (`5h N%`, or exactly the session's reported model). Any
   other row — a pill in any wording, a row left by a narrow panel, a context notice — means
   no restart. No input box at all: not idle. A session still not restarted `RESTART_NOTICE`
   (10 min) after away went off gets one notice (`away.restart_stuck`) naming it and asking
   the user to restart it once its work is done. Tests: `only_a_known_idle_footer_allows_a_restart`
   (known idle shapes pass; `2 subagents running`, `1 job`, `? for shortcuts` + `↓ 2 more`,
   `? for shortcuts · 1 shell`, another model, a context notice block) and
   `a_restart_waits_while_background_work_runs` (fake claude with those footers: no restart;
   one notice at 10 min, none more at 20 min).
2. The question above the choice block may be wrapped: up to 4 rows directly above it
   (after at most two blank rows) are joined before the check. Rows that start a question or
   end in `?` never join a choice block, so a diff's numbered rows above a wrapped question
   stay a block of their own. Tests: `NARROW_EDIT` (a long .md path in a 40-column panel,
   question over three rows under a diff with numbered rows) and `NARROW_BOX` (wrapped inside
   a box).
3. A failed state write (retried every tick) warns at most once per `WARN_GAP` (10 min). Test:
   `a_failed_state_write_warns_at_most_once_per_ten_minutes` (lock path is a folder: toggles,
   ticks and a refusal give one notice; the window follows its own toggle).

Round 3 results: `-- away` 24 passed; away_hook 3, remote_guard 11, vr-config 36 + 29 + 8
passed; fmt and clippy `-D warnings` clean. Full lib (609 s under load) 2139 passed, 9 failed;
8 of those passed when run again (switch timing, blame, git UI-thread timing, orch
heavy/watchdog, remote_lifecycle, syntax budget). The 9th is the strace spy
`remote_ai_server_session_reads_no_local_account_state`, an environment issue (see round 1).
target-aw1 cleaned.

## Fix round 4

`mode_hint` now accepts only claude 2.1.332's mode indicators (`indicator:"…"` in the binary)
followed by ` on`: accept edits, auto mode, bypass permissions, don't ask, manual mode, plan
mode. Any other `… on` text (`ultracode on`, `command on`, `runs on`) blocks the restart.
Test rows were added to `only_a_known_idle_footer_allows_a_restart`. `cargo test -p vr-ide
--lib away`: 24 passed; fmt clean; target-aw1 cleaned.

## Not done / held

- `target-aw1` was removed in round 1 with `cargo clean --target-dir target-aw1` (6.0 GiB).
- No real claude was started (rule): the settings reload finding comes from the 2.1.332 binary's
  strings, and the on-screen dialog wording from its strings plus the repo's captured texts.
  A live check of the Esc + line on a real claude is left for the leader's real-build check.
