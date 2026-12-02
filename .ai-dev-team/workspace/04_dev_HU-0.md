# HU-0 — auto clear and resume of a claude session (developer notes)

Worktree: `.claude/worktrees/hu-0` (branch `team/hu-0`, base master 2a8cc8a). Nothing staged or
committed. Second developer: picked up the previous developer's uncommitted `ai/auto_clear.rs`,
`ai/mod.rs` and `ai/spawn.rs` work, checked it against the brief and its scope change (general
feature for every claude session, `VR_IDE_HANDOFF`, context-fill trigger), and finished it.

## What it does

- Every local claude run gets `VR_IDE_HANDOFF=<state>/ai/handoff/<vr-ide pid>-<32 hex>`, a new name
  per run. The folder is made 0700, checked to be a real folder (not a link) of this uid, and
  tightened to 0700 if loose; it is unusable (no env var) otherwise. Inherited `VR_IDE_HANDOFF`
  is removed with the other `VR_IDE_*` variables. Files of ended runs are removed when the run
  ends (prune on every pass); files of ended vr-ide processes are swept at the first claude start.
- Trigger (event loop, after `switch::tick`): hand-off file present + no output for 20 s + claude's
  idle input box (`switch::start_screen` == Ready, the same read the account switch uses) + no user
  key/paste/mouse in the tab for 20 s + no account switch or clear under way + for a team leader
  no live native workers (`orch tools().live_agents()`; a viewer vr-ide = unknown = refused) + not
  cleared in the last 10 min.
- Context fill: claude's indicator under the input box (`Context left until auto-compact: N%`,
  `Context low (N% remaining)`, `N% context left`) at or under `ai_auto_clear_context_left`
  (default 15, 0 = never) on an idle session types one request line asking the session to write
  its hand-off to `$VR_IDE_HANDOFF`; the clear follows when the file appears. No file within 15
  min: one notice, no clear; at most one request per 10 min.
- Action: file opened O_NOFOLLOW|O_NONBLOCK, fstat regular + own uid + <= 1 KiB, read, then
  unlinked whatever it was (a link is removed, not its target) before anything is typed;
  `/clear` + Enter; when claude printed after it, went quiet and shows the idle box again (30 s
  max), the resume line (control and bidi chars dropped, whitespace collapsed; empty: default
  line, team leader: `Read .vr-team/workspace/02_tasks.md and continue the run from its hand-off
  line.`) + Enter; one notice `<who>: context cleared and resumed`. User input after `/clear`
  leaves the resume line untyped. A login/dialog screen after `/clear`: notice, nothing typed.
- Command `ai.clear_context` "AI: Clear Context Now" (`ctrl+f5`, global and `[ai]`): same at once,
  ignoring the setting, idle time and rate limit, still requiring the input box and no running
  workers; refused with a notice per reason.
- Remote: `// place: local-only`. `tick` does nothing in a remote window; the place table refuses
  the command ("Clearing an AI session's context is not available in an SSH workspace yet").
  Remote sessions never go through `start_run`, so they get no `VR_IDE_HANDOFF`.

## Settings

| key | default | range |
|---|---|---|
| `ai_auto_clear` | `true` | bool |
| `ai_auto_clear_context_left` | `15` | 0..=50 (0 never asks) |

## Key (USER-5)

Checked every section of `crates/vr-config/defaults/keymap.toml`, `docs/keymap.md` and the
REMOVED_V2 lists (vr-config and vr-ide tests): `ctrl+f5` is a deliberately removed key, so it is
not used. `shift+f6` is bound nowhere, sits next to `f6` (AI: Show Changes), arrives in the window
and from a legacy terminal (ESC [ 17 ; 2 ~), no desktop takes it, and claude needs no F keys.

| Command | Title | Key | Sections |
|---|---|---|---|
| `ai.clear_context` | AI: Clear Context Now | `shift+f6` | global, `[ai]` |

vr-config/tests/config.rs: the key added to KEYSET_V2, the `[ai]` repeat list, KNOWN and the
`[ai]` table test.

## Files

- new `crates/vr-ide/src/ai/auto_clear.rs`, `crates/vr-ide/src/ai/auto_clear_tests.rs`
- `crates/vr-ide/src/ai/mod.rs` (module line, command row, `AiPanel.auto_clear`, env + run
  registration in `start_run`, typed/mouse hooks), `crates/vr-ide/src/ai/spawn.rs` (`HANDOFF_ENV`)
- `crates/vr-ide/src/event_loop.rs`: one call `auto_clear::tick` after `switch::tick` (outside the
  listed files; disclosed — no PTY core, main.rs or session.rs change)
- `crates/vr-ide/src/place_table.rs`, `crates/vr-ide/src/place.rs` (one refusal name each;
  disclosed)
- `crates/vr-ide/src/place_audit_tests.rs`: `ai/auto_clear.rs` added to LOCAL_STATE with its
  reason (its disk calls are the hand-off files in vr-ide's own state dir; local-only)
- `crates/vr-ide/src/i18n/en.toml`, `vi.toml` (`[auto_clear]`, `cmd.ai.clear_context`,
  `place.f_ai_clear`)
- `crates/vr-config/src/settings.rs`, `defaults/settings.toml`, `defaults/keymap.toml`,
  `tests/config.rs`
- docs: `README.md` (section "Clearing a session's context (auto-clear)"), `docs/keymap.md`,
  `docs/team.md`; `assets/team/vr-team/skills/dev-team/SKILL.md` Phase 0 item 7 (leader writes
  its hand-off line to `$VR_IDE_HANDOFF` at a clean stop point)

## Tests (`ai::auto_clear::tests`)

Pure: every blocking case (auto and command), resume-line sanitization, context indicator parse
from captured screen samples (auto-compact, Context low, short form, boxed, quoted-in-transcript
ignored, malformed), hand-off read (ok, symlink refused and removed with target kept, too big,
folder, gone), folder perms (0700, loose tightened, link refused, file refused, sweep).
With a fake claude script: env var path and folder perms, gemini gets none; full flow and
injection order (`/clear` first, file already gone when it arrives, sanitized line after);
output / typing / setting off block; key press records typing; input after `/clear` skips the
resume line; rate limit; symlinked hand-off refused; context fill ask then clear; context fill
timeout notice; command with default line; command refused without the input box and for a
non-claude tool; viewer leader refused; orchestrator leader without workers cleared with the team
line; ended run loses its file; remote window refused.

Not covered by a test: a leader with live native workers end to end (needs a running worker in
`ToolEnv`); covered by the pure `blocked` case `Workers::Running` and the `workers()` reading.

## USER-13 (vr-ide code decides)

| Part | Who decides / acts |
|---|---|
| When to clear | vr-ide: hand-off present + idle + ready box + no typing + no workers + rate limit, all read by code (`blocked`) |
| Detecting a full context | vr-ide reads claude's indicator off the PTY screen (`context_left`) and compares it with the setting; the model is not asked to notice |
| Asking for a hand-off | vr-ide types the request itself when the threshold is crossed; the model only writes the text |
| What the model does | writes one line of resume text to `$VR_IDE_HANDOFF` (the only thing code cannot decide) |
| Validating that text | vr-ide: no link, regular own file, <= 1 KiB, sanitized to one line, default line when empty |
| Typing `/clear` and the resume line | vr-ide, into the PTY, after deleting the file; waits for the box itself |
| Team leaders | vr-ide checks the orchestrator's live workers itself; a viewer is refused by code |
| No hand-off | vr-ide times out (15 min), shows one notice, never clears blindly |

## Fix round 1 (review CHANGES_REQUESTED)

1. Unsent draft: new `input_empty(rows)`. The lowest prompt row between two rules must hold
   nothing after the prompt mark, and every row down to the next rule must be blank. A typed or
   pasted draft (`[Pasted text …]`) shows there. `Facts.empty` → `Block::Draft` blocks the
   automatic clear, the hand-off request (`ask` goes through the same `blocked`) and the command
   (new notice `auto_clear.cmd_draft`). After `/clear`, the resume line also waits for an empty
   box. The unsent text is read off the screen, not from `limit_watch.typed_text`, because that
   field cannot see a draft cleared with ctrl+u / ctrl+c / esc and would then block forever. The
   screen is what claude will send. Known limit: claude's dim placeholder suggestion in an empty
   box (row text only, no attributes) reads as a draft and only delays the clear, it never
   sends text. Tests: `the_input_box_is_empty_only_without_a_draft` (screen samples),
   `a_draft_in_the_input_box_blocks_clear_and_ask` (fake claude draws a draft box at the
   threshold with a hand-off present: no request, no clear, command refused; empty box: clear
   runs), plus a `Block::Draft` row in the pure table.
2. Warning loops: new `Tab.failed` stamp. It is set on a refused hand-off (not own file / too
   big), a failed `/clear` write (also sets `cleared`) and a failed request write (also sets
   `asked_last`). `step` skips the tab while `failed` is under `EVERY`, so there is at most one
   warning per 10 min. A folder at the path is never removed (`remove_file` only). Test:
   `a_folder_at_the_handoff_path_warns_once_per_period` (one warning across 10 polls, the
   folder and its file kept, a second warning after EVERY, nothing typed). The failed-write
   paths have no test: a live PTY master cannot be made to fail a write from a test.
3. Live worker through `workers()`: `orch/tools.rs` gets a `#[cfg(test)]` list in `AgentBook`
   that `ToolEnv::live_agents` appends (test builds only) and `add_live_for_test` /
   `clear_live_for_test`. Production code is unchanged. A real worker needs a git worktree, the
   team copy and the MCP server, which is too much for this module's tests. Test:
   `a_leader_with_a_running_worker_waits` (Runtime::for_test orchestrator, one live worker:
   `workers()` == Running, the hand-off waits, the command says workers run, nothing typed; the
   worker gone: cleared). This is a change in `orch/tools.rs` (disclosed).

## Verify (all through run-heavy.sh, CARGO_TARGET_DIR=target-hu0)

- `cargo test -p vr-ide --lib`: 2145 passed, 0 failed, 13 ignored (an earlier full run under a
  loaded machine had 2 unrelated timing failures, `ai_limit_without_a_reset_is_recorded_for_an_hour`
  and `blame_column_tests::a_file_over_the_cap_says_too_large_once`; both pass on rerun and in the
  clean full run)
- `cargo test -p vr-config`: 36 + 30 + 8 passed
- `cargo test -p vr-ide --test remote_guard --test team_content`: 11 + 3 passed
- `cargo fmt --all -- --check`: clean; `cargo clippy -p vr-ide -p vr-config --all-targets -- -D
  warnings`: clean
- Fix round 1: lib 2149 passed / 0 failed / 13 ignored; vr-config config 30 passed;
  remote_guard 11 passed; fmt clean; clippy -D warnings clean (vr-ide, vr-config, all
  targets). `target-hu0` removed with `cargo clean --target-dir`.
