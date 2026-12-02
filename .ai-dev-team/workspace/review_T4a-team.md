# Review T4a (team) — "AI: Start Team" launch

Scope: `git -C .claude/worktrees/team-t4a show 490840b` (code + security + design QA of the command, notices, picker title). Targeted run: `run-heavy.sh cargo test -p vr-ide --lib -- ai_team` → 12 passed.

## Findings

[minor] crates/vr-ide/src/ai/spawn.rs:124 (`kind_args`) — the first prompt can be swallowed by a variadic option in the user's `ai_tools.claude.args`
Scenario: settings `args = ["--add-dir", "/data"]` (or `--allowedTools`, `--mcp-config`, all `<values...>` in claude's CLI) → argv `... --add-dir /data /vr-team:dev-team` → claude reads the prompt as a second directory. The team starts with `--plugin-dir` loaded (guard active) but `/vr-team:dev-team` never runs. Depends on the user's config (`uncertain`: the default claude entry has no args).
Fix: push `--` before `TEAM_PROMPT` (still the last word, SEC-T11 holds), and add an argv test with a variadic option in `args`. Or state the limit in docs/commands.md.

[minor] crates/vr-ide/src/app_workspace.rs:489 and ai/mod.rs `add_account` (about line 1480) — the team picker loses its team flag on two paths outside the diff
Scenario: (a) the team picker is open and a workspace replace removes its folder → it is rebuilt with `Picker::build` (team=false). The title changes to "New session …", every tool is listed, and Enter starts an ordinary claude. (b) `+ Add account…` in the team picker → the picker closes with "pick claude@x in the AI panel", which then opens the ordinary picker. Neither path adds the flag to a session, so there is no security impact. The user just has to run /team again.
Fix: (a) `Picker::build_for(.., p.team)` at app_workspace.rs:489. (b) accept as-is, or say "then run /team" when the picker was a team picker.

[minor] crates/vr-ide/src/ai/team_start.rs:142 (`launch`) — no feedback while the copy check waits
Scenario: another vr-ide's cleanup holds the lock → the user presses Enter in the team picker and nothing visible happens for up to 2 s, then the Busy notice appears. Pressing again gives "already starting", so nothing is lost. EASE only.
Fix: `app.info(app.t("team.starting"))` in `launch` (en/vi), or a "starting…" title on the picker while `team_start` is `Some`.

Checked with no finding:
- argv: two OsString elements spliced at 0, then `--settings` in front. The path comes only from `ensure_locked` in `finish`. The prompt is added only for `Start::Mode(New)`. `TEAM_TOOL` is an exact match on "claude", so codex/gemini/"Claude" get nothing (the test covers these).
- Lock lifetime: `drop(lock)` runs after `spawn_kind` returns on Ok and on every Err (`team_tool` Err, account hold `?`, `start_program` `?`). On Err from ensure or a disconnect there is no lock. If the window quits, `Pending` drops → rx drops → the buffered `TeamLock` drops. The fd is CLOEXEC (team.rs:173), so the child does not inherit it. The 50 ms loop poll keeps the time the lock is held after the answer short. Nothing stores the path or the lock.
- The UI thread never blocks: `ensure_locked` runs on the "team-ensure" thread, `try_recv` in `background_pass`. A second request is refused in `start` and `launch` ("already").
- SEC-T14: no new account-folder access. `named_accounts`, `account_env` and `share_history` are existing paths shared with `/ai`.
- LocalOnly in remote windows is correct: `/ai` sessions run on the server there, and the copy is local. Enforced by `place.rs:177`.
- T4b seams: switch.rs and `restart` pass `Kind::Ordinary`. The code shows no crash path (the plain start_program flow, the name field only). A team tab switched or restarted today keeps the label "team" but loses `--plugin-dir`. This is acceptable only because T4b is next: T4a must not ship in a release without T4b.
- i18n en/vi complete for every new key. The palette snapshots changed only by the new row. docs/commands.md and docs/keymap.md rows are present. No key binding (USER-5). Notice texts are sanitized (`sanitize` on TeamError details, names, command).
- Design QA (TUI title): "Start Team" / "Start Team in <~path>" / "Start Team: choose a folder" reuse the existing left-shortening and theme styles. The path goes through `home_relative`, which sanitizes it. The title says what Enter starts.

## Files read
- crates/vr-ide/src/ai/mod.rs — read
- crates/vr-ide/src/ai/picker.rs — read
- crates/vr-ide/src/ai/spawn.rs — read
- crates/vr-ide/src/ai/switch.rs — read
- crates/vr-ide/src/ai/team_start.rs — read
- crates/vr-ide/src/ai_team_tests.rs — read
- crates/vr-ide/src/commands/slash.rs — read
- crates/vr-ide/src/event_loop.rs — read
- crates/vr-ide/src/i18n/en.toml, vi.toml — read
- crates/vr-ide/src/lib.rs — read
- crates/vr-ide/src/place_table.rs — read
- crates/vr-ide/src/slash_tests.rs — read
- crates/vr-ide/src/ui/ai_view.rs — read
- ui/snapshots/*palette*.snap (2) — read (only the new row)
- docs/commands.md, docs/keymap.md — read
- Followed: ai/team.rs (ensure_locked, TeamLock flags), app_workspace.rs:480-490, place.rs:177, git.rs home_relative, accounts::validate

## Rule check T4a
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | scope T4a only, T4b left as TODO(T4b); notes with progress, reuse table and red proofs (red.log, 5 mutations, RESTORED); files outside the list justified |
| COST | pass | related run plus whole crate via run-heavy (crate2.log exit 0), guard once (guard.log exit 0) |
| REAL | pass | TUI title only; reuses picker rendering, shortening, theme |
| EASE | pass | one action in the common case; every failure is one notice naming the cause; minor finding 3 (no "starting" feedback) |
| AC-T1 | pass (launch part) | slash_team_starts_claude…, replay.log argv `--plugin-dir <state>/team/<hash>/vr-team` + prompt once; skill load is T6 |
| AC-T2 | pass (launch part) | the_team_picker_lists_only_claude_and_starts_the_team_on_the_account (`team@work`, own CLAUDE_CONFIG_DIR via account_env) |
| AC-T7 | pass | slash_ai_claude_gets_no_plugin_dir_and_no_prompt, ordinary_argv_is_unchanged, replay `/ai claude` |
| USER-5 | pass | no key added; keymap.md row says palette or `/team` |
| USER-7 | pass | replay.py on the worktree debug build with a fake claude (replay.log) |
| SEC-T8 | pass | kind_args two elements, path only from ensure_locked in finish, not stored |
| SEC-T10 | pass | Kind::Ordinary at spawn_started, switch.rs, restart; tests above |
| SEC-T11 | pass | prompt only for Start::Mode(New) (team_argv_resume_and_continue…); minor finding 1 is a config-dependent parse issue, not a resend |
| SEC-T12 | pass | team_tool exact "claude" plus PATH resolve; tests without claude / not on PATH / other names |
| SEC-T14 | pass | grep on the diff and reading the code: no new account-folder access |

APPROVED
