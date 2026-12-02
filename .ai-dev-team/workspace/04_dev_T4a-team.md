# T4a "AI: Start Team" launch (team-t4a worktree, base a6888e2)

## Progress
- read board row, spec AC-T1/T2/T7, plan §3, threat model SEC-T8/T10/T11/T12/T14, D100/D103, T3 contract + review.
- code: spawn::Kind + kind_args, start_program kind param (switch.rs/restart TODO(T4b)), ai/team_start.rs, picker team mode, slash /team, i18n [team].
- tests: ai_team_tests 12 pass; fmt applied to own files.
- red proofs red.log (5 mutations red, restored+cmp); replay.log USER-7 pass.

## Summary
Command `ai.start_team` ("AI: Start Team", vi "AI: Khởi động nhóm"), slash `/team [@account]` (a bare name works too).
- Needs the `claude` entry of `ai_tools`, found on PATH (SEC-T12). If it is missing, or not on PATH, or there is no state folder: one notice, nothing is started, and no copy is written.
- Account: as for `/ai claude`. `/team @work` starts directly. With no account, a claude that has accounts opens the AI picker in **team mode**: only claude rows (accounts plus `+ Add account…`), with a title "Start Team …" and no second step. Without accounts it uses claude's own config. Unknown or reserved names are refused like `/ai`.
- Folder: the current workspace root. With 0 or 2+ folders, the same folder step as /ai opens (team picker, `new_only`). `+ Add folder…` keeps the team flag through `PendingAdd.team`.
- The copy check runs off the UI thread: `team_start::launch` starts the thread "team-ensure" running `team::ensure_locked(state)`. `team_start::poll` (event loop, every pass) takes the answer. Ok → `spawn_kind(.., Start::Mode(New), .., Kind::Team { plugin_dir })`, then `drop(lock)` right after the spawn returns. Neither the lock nor the path is stored. Err → one notice per TeamError variant (en/vi). A second request while one is waiting → info "already starting".
- `spawn::kind_args(tool, kind, start, &mut args)`: only a Team kind of the tool named `claude` gets `--plugin-dir <dir>` as two elements in front (then `--settings` goes in front of that). The prompt `/vr-team:dev-team` goes last only for `Start::Mode(New)`. Ordinary sessions, `Start::Id`, Continue and Resume never get the prompt; any tool not named claude gets nothing.
- `start_program(.., kind)`: the signature changed. The switch.rs call site and Enter-restart pass `Kind::Ordinary`, with `TODO(T4b)`.
- The team tab is named "team" (vi "nhóm"), so its label is `team` / `team@work`. This uses the existing `name` field and is not a path (D-less UX choice, noted for review).
- Remote windows: `ai.start_team` and `/team` are LocalOnly("The AI team") in place_table. The copy is on the local disk, so a server claude could not load `--plugin-dir`.
- Key binding: none (palette + slash, like ai.rename/ai.close). The docs/keymap.md row says "(palette, or `/team [@account]`)". USER-5 needs no proposal because no key was added.

## Files changed (repo-relative, worktree team-t4a, vs a6888e2)
- crates/vr-ide/src/ai/team_start.rs (new): command, `/team`, picker opening, off-thread launch, poll, finish, notices
- crates/vr-ide/src/ai/spawn.rs: `TEAM_TOOL`, `TEAM_PROMPT`, `Kind`, `kind_args`
- crates/vr-ide/src/ai/mod.rs: module + COMMANDS row, `AiPanel.team_start`, `spawn_kind`, `start_program(.., kind)`, picker_enter team branch, add-folder team flag, rebuild_picker keeps team, TODO(T4b) at restart
- crates/vr-ide/src/ai/picker.rs: `Picker.team`, `Picker::build_for`, sync keeps team
- crates/vr-ide/src/ai/switch.rs: call site only (Kind::Ordinary + TODO(T4b))
- crates/vr-ide/src/commands/slash.rs: `/team`
- crates/vr-ide/src/event_loop.rs: `team_start::poll` in background_pass
- crates/vr-ide/src/ui/ai_view.rs: team picker title
- crates/vr-ide/src/place_table.rs: rows `ai.start_team`, `team` (LocalOnly)
- crates/vr-ide/src/i18n/en.toml, vi.toml: `cmd.ai.start_team`, `slash.team`, `[team]` section
- crates/vr-ide/src/ai_team_tests.rs (new), crates/vr-ide/src/lib.rs (mod line), crates/vr-ide/src/slash_tests.rs (expected lists), crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap (new palette row, regenerated once)
- docs/commands.md, docs/keymap.md (one row each)
- Not touched: ai/team.rs, ai/team_tests.rs (T3b), tests/team_content.rs (T2), restore.rs, session.rs (T4b)

## Tests added (crates/vr-ide/src/ai_team_tests.rs, 12)
team_argv_new_conversation_has_the_plugin_dir_pair_first_and_the_prompt_last, team_argv_resume_and_continue_keep_the_plugin_dir_but_not_the_prompt, ordinary_argv_is_unchanged, team_argv_never_reaches_a_tool_not_named_claude, slash_team_starts_claude_with_the_plugin_dir_and_the_prompt_once (real copy in a temp state, argv from the echo agent, lock free after the spawn), slash_ai_claude_gets_no_plugin_dir_and_no_prompt, start_team_without_claude_gives_one_notice, start_team_with_claude_not_on_path_gives_one_notice, start_team_while_cleanup_holds_the_lock_gives_one_busy_notice (a real exclusive flock on `<state>/team/.lock`; Busy after 2 s; the second request gets "already starting"; after unlock it starts), slash_team_refuses_extra_words_and_unknown_accounts, the_team_picker_lists_only_claude_and_starts_the_team_on_the_account (AC-T2: two accounts, CLAUDE_CONFIG_DIR per account via the existing account_env), two_folders_ask_the_folder_then_start_the_team_there.

## Commands run (trimmed)
- related: `cargo test -p vr-ide ai team` as written → cargo refuses ("unexpected argument 'team'"), so I ran `cargo test -p vr-ide --lib -- ai team i18n slash place` → `test result: ok. 725 passed; 0 failed; 1 ignored; ... 920 filtered out` (qa-artifacts/T4a-team/related.log). The first run had 4 expected failures (slash list/registry count, place_table row, vi palette snapshot), which I fixed by updating the lists, adding the place rows and regenerating the snapshot once (snap-update.log).
- red proofs: qa-artifacts/T4a-team/red.sh → red.log. Each file was copied, mutated, tested, restored with cp and checked with cmp (`RESTORED`):
  - prompt-on-every-start → team_argv_resume_and_continue… FAILED
  - flag-for-any-tool → team_argv_never_reaches_a_tool_not_named_claude FAILED
  - start-program-ignores-kind → 3 end-to-end tests FAILED
  - picker-starts-ordinary → 2 picker tests FAILED
  - busy-not-shown → busy test FAILED
- USER-7 replay: `python3 qa-artifacts/T4a-team/replay.py target/debug/vr-ide` → replay.log. Debug build of the worktree, throwaway HOME/XDG/VR_IDE_STATE_DIR, a fake claude that logs argv/env/cwd, keys typed into the real `--tui` through a pty:
  ```
  starts: 2
  == /team
  ARG:--settings
  ARG:<T>/state/ai-usage/458035-1-….json
  ARG:--plugin-dir
  ARG:<T>/state/team/0061bef69410212f/vr-team
  ARG:/vr-team:dev-team
  ENV:CLAUDE_CONFIG_DIR=<unset>
  ENV:VR_IDE_vars=0
  CWD:<T>/repo
  == /ai claude
  ARG:--settings
  ARG:<T>/state/ai-usage/458035-2-….json
  ENV:CLAUDE_CONFIG_DIR=<unset>
  CWD:<T>/repo
  state/team: ['.lock', '0061bef69410212f']
  ```
  The copy dir is `dr-x------`. vr-ide quit (`/q!` plus SIGTERM to my own child pid); the leftover check found nothing running.
- SEC-T14 grep: `git diff a6888e2 -- crates | grep '^+' | grep -i 'accounts_dir|accounts/|CLAUDE_CONFIG_DIR|path_of'` → no hits; team_start.rs has no account-folder access.

## Deviations
- The related command as written is not valid cargo syntax; I used the libtest multi-filter form shown above.
- I touched files outside the board list, each one required: event_loop.rs (poll), place_table.rs (required row per command, the test enforces it), ui/ai_view.rs (team picker title), slash_tests.rs + vi snapshot (lists), docs/commands.md.

## Out of scope noticed
- Picker texts outside the team title ("New session", "Choose a folder") are English-only (pre-existing, not i18n'd).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| account parse/validation | ai/mod.rs open_tool, accounts::validate | reused accounts::validate, named_accounts |
| account + folder chooser | ai/picker.rs, picker_enter, FolderStep | extended Picker with `team` + `build_for` (no new picker) |
| spawn path, env, account hold, usage --settings | spawn_started/start_program | reused, added a `kind` parameter |
| off-thread job | place_jobs::run (local windows run inline, so no good), app ws jobs | small mpsc + thread in team_start (as in git.rs/app_workspace.rs), polled in background_pass |
| verified copy + lock | ai/team.rs ensure_locked (T3) | reused per contract |
| fake agent test harness | ai_tests.rs ai_app/script/wait_for/pass | reused |
| pty replay | qa-artifacts/A5/repro.py | adapted into qa-artifacts/T4a-team/replay.py (log file instead of screen model) |
- capabilities.md entry added; waiting for whole-crate + guard (background).

## Whole crate + guard
- Whole crate run 1, `$TEAM_BIN/run-heavy.sh cargo test -p vr-ide` (crate.log): `1638 passed; 1 failed` (`ui::tests::render_palette`). The English palette snapshot shows the new "AI: Start Team" row; it is the same cause as the vi snapshot, which I had already regenerated. I regenerated it once (snap-update2.log) and removed the stray `.snap.new`.
- Whole crate run 2 (crate2.log): lib `1639 passed; 0 failed; 7 ignored`; desktop_cli 3, login_helper 4, remote_guard 7, statusline_helper 4 all ok; `crate exit=0`.
- Guard, exactly as given via run-heavy: `$TEAM_BIN/run-heavy.sh bash -c "cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings"` (guard.log) → `Finished dev profile ... in 55.72s` / `guard exit=0`. After the guard only the .snap file changed (not code).
- Removed a leftover empty `crates/vr-ide/src/ai/mod.rs.new` (from an aborted perl pipeline, never compiled).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (pack) | pass | scope = T4a only (T4b parts left as TODO(T4b) at switch.rs and restart); team.rs/team_tests.rs/team_content.rs untouched; notes from start with progress lines (BASE-19); red proofs with cp/cmp restore, `RESTORED` ×5 (BASE-51, red.log); formatter only on my files (BASE-38: rustfmt on the changed .rs files); guard exact (BASE-25); long runs in background, no sleep/poll loop (BASE-14); stopped only my own vr-ide child pid in the replay, no pkill (BASE-15); no sub-agents (BASE-18); no SDK installs (BASE-17); reuse table (BASE-16); no commits/staging |
| BASE-54 | pass | scratch only in `.ai-dev-team/workspace/qa-artifacts/T4a-team/`; builds in the worktree's own target; tests use tempdirs; the replay uses a throwaway HOME/XDG/VR_IDE_STATE_DIR under qa-artifacts |
| COST (pack) | pass | related run direct (725 tests, 17 s); heavy whole crate via run-heavy (run twice: the first stopped at a snapshot the change was expected to alter); guard once; each snapshot regenerated once (COST-15); no python heredocs, scripts are files (COST-8); nothing left running (replay leftover check: none) |
| REAL (pack) | pass | TUI only, no web screen (overflow-check/SWEEP n-a): the team picker reuses the existing picker rendering and theme styles; the only new visual is the title text (`ui/ai_view.rs`); snapshots updated for the new palette row |
| EASE (pack) | pass | one action in the common case (palette or `/team` → session, no extra steps with one folder and no accounts); with accounts the picker lists only claude and its title says "Start Team" (what Enter does); no second step; every failure is one notice that names the cause and says "nothing was started"; Busy says "try again in a moment"; a repeat while starting says so instead of starting twice |
| AC-T1 | pass (launch part) | slash_team_starts_claude_with_the_plugin_dir_and_the_prompt_once + replay.log (`--plugin-dir <T>/state/team/0061bef69410212f/vr-team`, `/vr-team:dev-team` once, cwd = workspace root). Loading the skill/hook in a real claude is T6 (QC) |
| AC-T2 | pass (launch part) | the_team_picker_lists_only_claude_and_starts_the_team_on_the_account: accounts work/home, the session runs on the chosen account (its CLAUDE_CONFIG_DIR comes from the existing account_env); `/team @work` → `team@work`. Real second account is T6 |
| AC-T7 | pass | slash_ai_claude_gets_no_plugin_dir_and_no_prompt, ordinary_argv_is_unchanged; replay `/ai claude` argv has only `--settings <f>` |
| USER-5 | pass | no key added (palette + slash, like ai.rename/ai.close); docs/keymap.md row says "(palette, or `/team [@account]`)"; default_keymap_obeys_user_5 passes in the crate run |
| USER-7 | pass | replay on the worktree's debug build with a fake claude logging argv/env (replay.py, replay.log): `/team` → `--plugin-dir <state>/team/<hash>/vr-team` + prompt once; `/ai claude` → neither; no real claude, no user account |
| SEC-T8 | pass | `spawn::kind_args` splices `--plugin-dir` and the path as two OsString elements, no shell; path only from `ensure_locked` in `team_start::finish`, never stored in the session or read from settings/env (team_argv_new_conversation…, replay argv lines) |
| SEC-T10 | pass | Kind::Ordinary at every other call site (spawn_started, switch.rs, restart); ordinary_argv_is_unchanged, slash_ai_claude_gets_no_plugin_dir_and_no_prompt |
| SEC-T11 | pass | prompt only for `Start::Mode(StartMode::New)`: team_argv_resume_and_continue_keep_the_plugin_dir_but_not_the_prompt (Id, Continue, Resume); red proof prompt-on-every-start |
| SEC-T12 | pass | start_team_without_claude_gives_one_notice, start_team_with_claude_not_on_path_gives_one_notice, team_argv_never_reaches_a_tool_not_named_claude (codex, gemini, claude-code, Claude); red proof flag-for-any-tool |
| SEC-T14 | pass | grep over the diff: no accounts path / CLAUDE_CONFIG_DIR / path_of; account names come from the existing `named_accounts` (index), the env from the existing `spawn::account_env` |

Counts: 15 pass, 0 n-a, 0 fail. Nothing left running.
