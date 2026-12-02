# Review R25: vr-ide AI sessions in an SSH window run on the server

Reviewer: read-only code + security review. Branch team/r25 (aba78c0, master db2c6f4 merged), `git diff master...HEAD` (16 files, +1497/-41).

## Verdict: APPROVE (0 blocker, 0 high, 1 medium deferred to R29b, 3 low, 1 info)

## Tests (worktree, CARGO_TARGET_DIR=target-rev, via run-heavy.sh, target-rev deleted after)
- `cargo test -p vr-ide --lib -- remote_ai ai place_audit`: 601 passed, 0 failed, 2 ignored (the two `remote_ai_child_*` tests, run by their parents under strace).
- `cargo test -p vr-ide --test remote_guard`: 7 passed, 0 failed.
- Merge check: `git merge-tree --write-tree master HEAD` clean; master is an ancestor of HEAD.
- The two flaky team_cleanup tests: the diff does not touch `ai/team.rs`, `ai/team_tests.rs` or `ai_switch_tests.rs`.

## What was checked (pass)
- Local account data: `spawn_kind` sends a remote window to `remote::spawn` before `share_history`, account hold, team copy, change tracker or usage files. The session has `usage_file: None`, `changes: None`, `auto_switch = false`, so `read_usage`, `roll_over`, `review::refresh` find nothing. `limits::check` and `switch::tick` return early in a remote window. The picker (`build_remote`), tab menu, completion and welcome block read no `state_dir`/accounts there. `/ai <tool> @acct`, `/ai usage`, `/ai autoswitch` are refused (slash guard and `open_tool`). Delete on a picker row is refused.
- Tool lookup: `Remote::try_which(&["claude","codex"])` only, a fixed list. It runs on a `vr-ide-ai-which` thread, bounded by `CALL_DEADLINE`, with at most one call in flight. The server's paths become booleans and are never shown. A failure reason is sanitized. The answer comes in through `picker::sync` → `remote::poll`.
- argv/env on the wire: `Program::Agent { Claude|Codex, args }` uses only the `ai_tools` args and continue args (the local `command` is ignored). Env goes through `vr_remote::pty::filter_env` (the locale/colour allow-list). `dir` is a workspace root (a server path, never canonicalized locally, `start_folder`). Resume becomes Continue, and "Choose earlier" is not offered.
- Restart: Enter on a lost or exited session → `remote::restart` with `again_mode` (continue args). While the link is down it shows one "not connected" notice and nothing starts. A team tab restarts as a plain session.
- Local-only entry points in a remote window: palette `ai.changes/keep/revert/start_team`, `team.board`, `/team` (place_table). AI bar `±N` click (`bar_action` → `place_allows`). Tab menu (no usage, accounts, switch or remove rows, one info row). Completion offers no `@account`. The welcome accounts block is empty.
- USER-7: every change to `limits::check`, `switch::tick` and `tab_menu` is gated on `app.is_remote()`, so local windows keep the same code path. Remotely the session uses the server's own login, so there is nothing to switch.
- i18n: 13 new `[remote_ai]` keys, the same set in en.toml and vi.toml. Host text comes from the validated target or a sanitized host. Tool names are validated or sanitized.

## Findings

1. **Medium (deferred, rider for R29b)**: `crates/vr-ide/src/ai/restore.rs:15-23` (`capture`). A `--session` window that turns remote keeps reporting its AI sessions, and each has `folder` = server path (`s.root`). AC-R20/SEC-R9 say no server path is stored as an AI session folder. R24 already skips remote terminals (`session.rs:829`, `tab.is_remote()`). Reopened by a later local `vr-ide --session` whose roots hold the same path, that entry would start a local agent there. The dev notes hand the session file's remote section to R29b. Fix: in `capture`, filter out `s.tab.is_remote()` (or every session while `app.is_remote()`). Make sure R29b's row covers it and adds a test.
2. **Low**: `crates/vr-ide/src/ui/ai_view.rs:985`. The status bar shows a remote session's folder with `git::home_relative(&s.root)`, which uses the local `HOME`. When the server home differs from the local one, the `~` abbreviation is wrong or missing. Fix: in a remote window use `home_relative_to(&s.root, <server home>)`, as `git.rs:666` does.
3. **Low**: `crates/vr-ide/src/ui/ai_view.rs:229-247`. The "connection lost — Enter to restart (…)" and "[exited N] enter: start again (…)" lines of a remote session use `spawn::command_line`, which begins with the local `tool.command` (possibly an absolute local path). The server actually runs `claude`/`codex` by name. Only the screen shows it and nothing crosses the wire, but the line is misleading. Fix: in a remote window show `tool.name` followed by `spawn::args(tool, mode)`.
4. **Low**: `crates/vr-ide/src/ai/remote.rs:373`. `place::not_available(lang, "The AI team")` has no entry in `place::not_available` (`place.rs:29-44`), so Vietnamese gets the English feature name. The `AI_TEAM`/`TEAM_BOARD` guards already have the same gap, and this branch is unreachable in practice (`ai.start_team`/`/team` are guarded, and `build_remote` sets `team: false`). Fix: add `place.f_ai_team`/`place.f_team_board` keys in en and vi and map them.
5. **Info**: `ai/remote.rs:45-52`. The words in `ai_tools.args`/`continue_args` from settings are sent to the server as written. The row asks for this, and they are user-configured words, not secrets. A user who puts a local path there (e.g. `--mcp-config /home/me/...`) sends that path. No change needed. A line in the docs would help.

## Quick pass (ca6adee)
Verdict: APPROVE. All four fixes are confirmed and nothing regressed.
- F1 fixed: `restore::capture` now filters out `s.tab.is_remote()`, the same rule R24 applies to terminals. Test `remote_ai_session_file_keeps_no_server_session` covers it.
- F2 fixed: new `ai_view::folder_text` shortens a path with the server's `info().home` (absolute home only, sanitized). It is used in the status bar, the picker header and the folder step. Test `remote_ai_status_uses_the_server_home_and_hides_local_paths` covers it.
- F3 fixed: in a remote window the lost/exited line shows `tool.name` plus the args, never the local `command` path. The same test covers it.
- F4 fixed: `place.f_ai_team` added in en and vi and mapped in `not_available`. Test `remote_ai_team_refusal_is_translated` covers it. The `TEAM_BOARD` label is still English, a pre-existing gap outside R25.
- Tests (target-rev, deleted after): lib `remote_ai ai place_audit session`: 649 passed, 1 failed, 2 ignored. The one failure is `ai::team::tests::team_cleanup_removes_unused_old_dirs_and_keeps_used_and_current`, one of the two known flaky tests; neither commit touches team.rs or team_tests.rs. `--test remote_guard`: 7/7 passed. The merge with master is clean.
