# RM-VRIDE Remove every AI leftover from vr-ide
Worktree: .worktrees/rm-vride (branch team/rm-vride, from master d8e820f9). Nothing staged or committed yet.

verified: the tree compiles and passes check, clippy, fmt and the related tests (see Evidence, round 0 continued). Earlier line: unverified since step 9.
A clippy run was started at hand-over: `$TEAM_WS/qa-artifacts/RM-VRIDE/clippy2.log` (read it first; run-heavy's own exit code was masked by `; echo exit=$?`, so grep the log for `^error`/`^warning`).
clippy1.log (before steps 7-9) failed only on a broken first line of crates/vr-search/src/project.rs (a bad perl substitution), fixed since: that file now equals its blob from before 0fda835a (index b1dfa253).

## Done (steps)
1. Inventory grep (brief's pattern) over crates docs README.md packaging .github CLAUDE.md.
2. cli.rs: removed AI_STATUSLINE_FLAG/ai_statusline, AI_ROOTS_HOOK/ai_roots_hook, RETIRED_HOOK_FLAGS/retired_hook, AI_CODEX_NOTIFY_FLAG/ai_codex_notify, LOGIN_LAUNCHER_PREFIX, RetiredHelper, retired_helper, STDIN_WAIT, answer_retired, drain_stdin + their unit tests. main.rs: retired-helper exit, legacy::start, app.legacy removed. tests/{hook_roots,login_helper,statusline_helper}.rs deleted.
3. legacy/ module (mod.rs, leftovers.rs, tests.rs) deleted; lib.rs `pub mod legacy` removed; event_loop.rs legacy::tick removed; App.legacy field + init removed; DialogAction::RemoveAiLeftovers + its answer arm removed; i18n `[upgrade_cleanup]` section removed from en.toml and vi.toml; place_audit_tests LOCAL_STATE "legacy/" entry removed.
4. vr_core::private removed (D-NOAI-3 withdrawn): its only `protect` caller was App::load_workspace_in (<state>/accounts). No other non-AI caller -> deleted crates/vr-core/src/private.rs + `pub mod private`. Callers reverted to their pre-0fda835a form: vr-fs tree.rs (Skip/is_private), vr-fs file_index.rs (Skip param of walk_one, ino(), symlink check, "private folder" root error), vr-search project.rs (walk_builder skip, ino(), root refusal, symlink check). Their accounts tests deleted (tree_never_lists_the_ai_accounts_folder, file_index_never_lists_the_ai_accounts_folder + root_with_state, search_never_reads_the_ai_accounts_folder).
5. vr-ide private-folder guard removed: app.rs PRIVATE_ACCOUNTS + protect call + open_path refusal; slash.rs in_accounts (and now-dead DirListing::empty); app_workspace.rs 4 in_accounts guards; links.rs run() guard; workspace.rs WorkspaceError::Private (+Display, message) and i18n `wserr.private`; folder_picker.rs `private` param of FolderPicker::new/read_folders, its "private folder: not listed" error text and i18n `picker.err_private` (callers in app_workspace.rs, remote_lifecycle_tests.rs updated); place_audit_tests MARKED folder_picker.rs guarded 5 -> 3 (two `place: guarded` lines went with the check). Tests deleted: private_guard_tests.rs (+ lib.rs mod), completion_tests sec16_* (2), empty_workspace_tests a_pick_at_or_under_the_accounts_folder_is_refused, nested_add_tests accounts_app + 2 tests, slash_tests ws_open_refuses_the_accounts_folder..., place_tests in_accounts block, folder_picker test renamed folder_picker_lists_links_to_folders (private part removed).
6. remote/connect.rs RETIRED_TEAM_VARS removed; internal_vars keeps only VR_IDE_*; its test trimmed to the VR_IDE_ cases.
7. Neutral renames (assertions unchanged): CLAUDE_CONFIG_DIR->TOOL_CONFIG_DIR, CODEX_HOME->TOOL_HOME, ANTHROPIC_API_KEY->SERVICE_API_KEY (+ path values) in vr-server src/pty.rs + tests/pty.rs, vr-remote tests/pty.rs, vr-ide cleanup/cat/docker.rs; remote_guard.rs: "claude"/"codex" dropped from SPIED, remove_var lines dropped, `claude -p` comment reworded, `<state>/team` steps renamed to `<state>/sub` with neutral comments; reload_tests/session_tests `[ai]` tables -> `[extra]`/`[[extra.items]]`, tool "prog", fields renamed consistently in the never-written-back word list; tests renamed (…_ignores_an_unknown_table, an_unknown_table_is_ignored_and_never_written_back, a_session_file_with_unknown_tables_still_loads); reload_tests `.ai-dev-team/workspace` -> `.tool/workspace`; session.rs doc reworded; app_tests "claude@work used 91%…" -> "disk at 91% of its quota"; terminal_tests Ink comment; vr-term alt.rs doc (vim, less, htop), alt_exit.rs doc.
8. vr-config retired-name strip lists removed (USER-22): settings.rs RETIRED_SETTINGS, RETIRED_SUBKEYS, carry_disk_floor (team.disk_floor_gb migration) and their uses; keymap.rs RETIRED_CONTEXTS and its two uses; cleanup.rs tests the_retired_team_key_loads_silently + an_old_team_table_is_dropped_and_its_disk_floor_carried deleted, `n == "team"` dropped from the_cleanup_keys_are_not_single_value_settings; tests/config.rs old_ai_settings_and_keymap_context_load_silently + the_retired_away_settings_and_key_are_gone deleted. Old ai_* / [team] / [ai] keymap entries now give the normal unknown-key warning.
9. AI-only attention removed (introduced by e477383c "Mark AI sessions that ring the bell…", no caller left in vr-ide): vr-term attention.rs + tests/attention.rs deleted, `mod attention`/`pub use Attention` removed, SpawnExtras.attention, Shared.watch_attention/attention/push_attention, MAX_ATTENTION, Terminal::take_attention, the read-loop scan removed; marker.rs/attach.rs/ssh.rs `attention:` fields removed, attach test renamed attach_scans_for_the_marker (bell byte dropped). Frontend::request_attention (trait, Crossterm, FakeFrontend + counter, window_frontend.rs, window_frontend_tests FakeOps, event_loop assert, tests/cleanup_latency.rs) and vr-window WindowOps::request_attention (+UserAttentionType import) removed.
10. Comment rewordings: replace.rs, ops.rs, watch.rs (2), explorer_tests.rs, commands/terminal.rs (`/ai`), dialog_tests.rs retired team/ai command list + doc removed, place_audit "legacy/" entry.

## Left (next agent, in order) — all done in steps 11-17
a. The refused last edit: crates/vr-ide/src/terminal_tests.rs lines ~1259 and ~1337 "welcome AI button (D77)" -> "welcome buttons"; crates/vr-ide/src/ui/tests/welcome_tests.rs:408 "A button (AI, D77)" -> "A button".
b. Read clippy2.log; fix every error/warning (likely: unused imports `Instant` in vr-term/tests/attach.rs, `ConfigWarning` in vr-config cleanup.rs tests, `PathBuf` in folder_picker/dialog.rs, `Mutex` in terminal.rs if unused; dead pub(crate) items only legacy used, e.g. in cleanup::fsx/procscan/throttle::Unpaced — check `grep -rn "fsx::drain\|Unpaced\|procscan::scan" crates/vr-ide/src` and remove any now-unused item that only legacy called).
c. vr-ide/src/terminal.rs `Arc::new(read_folders)` in folder_picker.rs may need a closure if the Reader type does not coerce.
d. Docs: README.md (~line 874 "Earlier versions had AI tools…" Upgrading text, any stub/statusline/accounts mention) and docs/*.md; grep again with the brief's pattern plus `\bAI\b|ai_|D-NOAI|private folder|SEC-16`.
e. Remaining known hits not yet handled: vr-proto lib.rs:30 / vr-server tests/conn.rs:361 / vr-remote tests/session.rs:376 mention the "agent removal" protocol history (PROTO 3, RpcError::Retired) — wire compatibility with older helpers, left as is unless the leader decides; vr-server src/pty.rs OPENAI_API_KEY in a test (rename to SERVICE2_API_KEY or drop if the leader wants zero provider names).
f. Runs: cargo check --workspace --all-targets; cargo test -p vr-ide --lib; cargo test -p vr-ide --test remote_guard --test cleanup_latency --test desktop_cli; cargo test -p vr-term; -p vr-server; -p vr-remote --test pty; -p vr-config; -p vr-core; -p vr-fs; -p vr-search; -p vr-window; cargo fmt --all -- --check (fmt only changed files if it fails); clippy -D warnings. All through $TEAM_BIN/run-heavy.sh with CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/RM-VRIDE/target. Snapshots: `grep -rln "claude\|codex\|AI tools\|upgrade_cleanup" crates/*/src/**/snapshots` and read any insta diff.
g. Final zero-hit grep (brief pattern) and list it here; Rule compliance table; commit on team/rm-vride (author mvanvu <mvanvu@gmail.com>, stage files by name incl. deletions via the leader's normal staging).

## Failure cases
- dead code left after a removal: clippy -D warnings + grep for each removed name (step b, g).
- i18n key left unused: vr-ide i18n_tests (unused-key check) in `cargo test -p vr-ide --lib`; removed keys: upgrade_cleanup.*, wserr.private, picker.err_private.
- snapshots still naming removed items: step f grep.
- a test renamed but its assertion weakened: renames in step 7 change only literals; the never-written-back word list was renamed field-for-field. Removed assertions are only those about removed features (accounts guard, retired keys, attention).

## Decisions taken (for the leader to confirm)
- vr_core::private removed: no non-AI caller (only App::load_workspace_in protected <state>/accounts).
- Retired-key strip lists in vr-config removed per USER-22 (old ai_*/team keys now warn as unknown).
- vr-term attention + Frontend/WindowOps::request_attention removed: AI-only origin (e477383c), no caller left.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| nothing new built (removal task) | - | n-a |

## Round 0, continued (second developer)
11. (a) welcome comments reworded: terminal_tests.rs:1259/1337 "welcome buttons"; ui/tests/welcome_tests.rs:408 "A button is read…".
12. (d) README: `## Upgrading` section (AI tools data / team folders / `.vr-ide-reverted-*`) and its TOC link removed; "Attention" window bullet removed (WindowOps::request_attention is gone). docs/cleanup.md: "older `team` key is ignored" and "older `team.disk_floor_gb` is carried over" removed (carry-over code removed in step 8).
13. (e, D-NOAI-15) Protocol: `RpcError::Retired` is KEPT because the mismatch path needs it: RpcError tags are positional; dropping the variant moves `Proto` from tag 0x12 to 0x11 (golden `Err.Proto 030000000100000002011201`), so a PROTO 2 helper's version refusal would decode as a different error and PROTO 3's own bytes would change (wire change beyond PROTO 3 → the stop condition). Renamed to `RpcError::Reserved` with a history-free doc (msg.rs, limits.rs, vr-remote error.rs/fs.rs, golden.rs, golden/server.txt label only, bytes unchanged); vr-proto lib.rs PROTO 3 doc reworded; vr-proto limits.rs "PTYs (terminals and agents)" → "(terminals)"; vr-server tests/conn.rs test renamed conn_a_proto_2_client_is_refused_at_the_hello (same assertions, client string "a PROTO 2 client"); vr-remote tests/session.rs comment reworded; vr-server src/pty.rs OPENAI_API_KEY → SECRET_API_KEY (value "key-1"), same assertion.
14. Extra neutral renames: vr-term tests/alt_exit.rs `agent()` → `full_screen()`, "AGENT SCREEN" → "APP SCREEN", "resume with --continue" → "see you later" (every literal and its find_row/has_text changed together); remote_guard.rs "terminals and agents" → "terminals".

## clippy2.log summary (arrived after hand-over)
```
  io: pressure full avg10 0% (start gate 40%)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.21s
```
15. (b, c) Compile state: clippy3 (before steps 13-14) and clippy4 (final tree) both clean; no unused import or dead item. Cleanup helpers the legacy module used (fsx::drain/euid/owner, procscan::scan/DEADLINE/InUse, throttle::Unpaced) all still have callers (cat/projects.rs, cat/docker.rs, cleanup tests); `git log` shows none was added or widened for legacy (cleanup/ untouched by 78150cc6..ef0b5399), so nothing to remove. `Arc::new(read_folders)` coerces to `Reader` (check passes). vr-window `Control.focused` still used (blink, cursor shape).
16. fmt: `cargo fmt --check` showed 3 hunks in task files (app_tests.rs, vr-term terminal.rs ×2, from earlier steps' shortened lines); `rustfmt --edition 2024` run on the 65 changed .rs files of the task diff only; recheck exit 0; file count unchanged (80).
17. Snapshots: no `.snap` names a removed item (`grep -rliE "claude|codex|AI tools|upgrade_cleanup|\bAI\b|attention|accounts"` over every snapshots dir: none); no `.snap.new` written by the runs; no snapshot changed in this task.

## Files (task diff = `git diff d8e820f9`, 80 files, +146 −5936)
Deleted: crates/vr-core/src/private.rs, crates/vr-ide/src/legacy/{mod,leftovers,tests}.rs, crates/vr-ide/src/private_guard_tests.rs, crates/vr-ide/tests/{hook_roots,login_helper,statusline_helper}.rs, crates/vr-term/src/attention.rs, crates/vr-term/tests/attention.rs.
Modified (this round): README.md, docs/cleanup.md, crates/vr-proto/src/{lib,msg,limits}.rs, crates/vr-proto/tests/golden.rs, crates/vr-proto/tests/golden/server.txt, crates/vr-remote/src/{error,fs}.rs, crates/vr-remote/tests/session.rs, crates/vr-server/src/pty.rs, crates/vr-server/tests/conn.rs, crates/vr-term/tests/alt_exit.rs, crates/vr-ide/tests/remote_guard.rs, crates/vr-ide/src/terminal_tests.rs, crates/vr-ide/src/ui/tests/welcome_tests.rs, crates/vr-ide/src/app_tests.rs + crates/vr-term/src/terminal.rs (fmt only). Earlier rounds: see steps 2-10.

## Evidence (logs in qa-artifacts/RM-VRIDE/, all via run-heavy, CARGO_TARGET_DIR=qa-artifacts/RM-VRIDE/target)
| Command | Exit | Result |
|---|---|---|
| cargo check --workspace --all-targets (check.log) | 0 | Finished, no warning |
| cargo clippy --workspace --all-targets -- -D warnings (clippy4.log) | 0 | Finished, no warning |
| cargo test -p vr-term -p vr-server -p vr-config -p vr-core -p vr-fs -p vr-search -p vr-proto -p vr-remote -p vr-window --lib (test-libs.log) | 0 | 9 lib suites ok: 102, 171 (2 ign), 39, 41, 45 (1 ign), 74, 78 (1 ign), 89, 0 passed; 0 failed |
| cargo test -p vr-ide --lib (test-ide-lib.log, incl. i18n_tests unused-key check and snapshots) | 0 | 1780 passed; 0 failed; 10 ignored |
| cargo test -p vr-ide --test remote_guard --test cleanup_latency --test desktop_cli (test-ide-int.log) | 0 | remote_guard 26 ok (790 s); desktop_cli 3 ok; cleanup_latency 0 + 1 ignored (as on master) |
| cargo test -p vr-term --test alt_exit --test attach --test marker -p vr-config --test config -p vr-proto --test golden -p vr-server --test conn --test pty -p vr-remote --test session (also ran vr-remote/vr-term pty) (test-int.log) | 0 | alt_exit 10, attach 13, marker 6, vr-term pty 22, config 29, golden 5 (server.txt bytes unchanged, only the `Err.Reserved` label), conn 30, vr-server pty 17, vr-remote pty 22, session 50; 0 failed |
| cargo fmt --all -- --check | 0 | after rustfmt on the task's 65 .rs files |

Final grep (USER-22), every tracked + untracked file outside .ai-dev-team/:
`AI_STATUSLINE|ai_statusline|AI_ROOTS_HOOK|ai_roots_hook|RETIRED_HOOK_FLAGS|retired_hook|AI_CODEX_NOTIFY|ai_codex_notify|LOGIN_LAUNCHER_PREFIX|RetiredHelper|retired_helper|STDIN_WAIT|answer_retired|drain_stdin|legacy::|mod legacy|RemoveAiLeftovers|upgrade_cleanup|vr_core::private|mod private|PRIVATE_ACCOUNTS|in_accounts|WorkspaceError::Private|wserr\.private|err_private|RETIRED_TEAM_VARS|RETIRED_SETTINGS|RETIRED_SUBKEYS|carry_disk_floor|RETIRED_CONTEXTS|\bAttention\b|take_attention|watch_attention|push_attention|MAX_ATTENTION|request_attention|UserAttentionType|private_guard_tests|hook_roots|login_helper|statusline_helper|OPENAI|CLAUDE_CONFIG_DIR|CODEX_HOME|ANTHROPIC|[Cc]laude|[Cc]odex|\bAI\b|agent removal|RpcError::Retired|D-NOAI|SEC-16|\[ai\]|\bai_[a-z]` → 0 hits (grep exit 1), excluding only the repo's own CLAUDE.md (project instruction file; its "no AI attribution" commit rule is not product content).
Not counted as hits (left on purpose): "agent" as a generic outside writer in vr-core/vr-search/vr-ide test data ("agent v1"), ssh-agent / gpg-agent, `ai` = "index of a" locals (remote_file_tests.rs, vr-syntax edit.rs), "retired process fence" (S12, unrelated), "private folder" in cleanup fsx / vr-remote (0700 ownership checks), `team.vr-workspace` example file names, dialog_tests.rs "strict D77 rule" (conflict-copy rule, not the welcome button). Leader: say if the generic "agent" test strings (≈150 in vr-core document.rs/safe_replace.rs/watch.rs, vr-search replace.rs, vr-ide dialog/search/app/cleanup tests) must become "writer" too; not done here (no AI name, large churn).

## Failure cases (results)
- dead code after removal: clippy -D warnings exit 0 (clippy4.log); legacy-only cleanup items checked (step 15): none dead.
- unused i18n keys: vr-ide lib i18n_tests pass (1780 ok); removed keys upgrade_cleanup.*, wserr.private, picker.err_private absent from code and both toml files (final grep).
- snapshots naming removed items: none (step 17).
- assertions weakened by renames: this round's renames change literals only, each with every assertion that reads it (alt_exit "APP SCREEN"/"see you later", SECRET_API_KEY in both the input list and the `gone` list, conn.rs same `Err(RpcError::Proto { server: 3 })` + close + Refused asserts, golden bytes unchanged).
- wire format: RpcError::Reserved kept at its tag; golden server.txt bytes identical (only the label text), so PROTO 3 is unchanged — no BLOCKED needed.

## Self-review
- D-NOAI-15 protocol: Retired is needed by the mismatch path (positional tags; see step 13) → kept, renamed Reserved, doc says what it holds, not its history. Renaming changes no byte (golden passes).
- README Upgrading section removed in whole (it only described the AI data clean-up and the old change-review files); TOC link removed with it; no other anchor `#upgrading` in README or docs (grep).
- Attention bullet removed because the window code that did it is gone (step 9); no doc describes bell → taskbar any more.
- docs/cleanup.md now matches config: old `team` keys warn as unknown (step 8).
- Comments describe current behaviour (BASE-6); no task ids added.
- Not done: commit (leader). Worktree only; main checkout untouched.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only removal, rewording and neutral renames in the row's scope; worktree .worktrees/rm-vride only |
| BASE-2 | pass | wire contract unchanged (golden bytes identical); RpcError variant renamed in the workspace's own crates only |
| BASE-3 | n-a | removal task: no new behaviour, so no new red test; renamed tests keep their assertions |
| BASE-4 | pass | `## Evidence` table |
| BASE-5 | pass | every cargo command through run-heavy |
| BASE-6 | pass | reworded comments state what the code does (Reserved doc, PROTO 3 doc, alt_exit doc); round 1: D-WS2-49 tags dropped, six "agent" comments say "another program" / list concrete programs |
| BASE-14 | pass | builds/tests as background tasks, turn ended while waiting, no polling |
| BASE-16 | pass | `## Reuse` (nothing built) |
| BASE-19 | pass | notes continued per step (11-17) |
| BASE-20 | pass | every removed name grepped repo-wide, zero hits (final grep); round 1: team-feature names added to the grep (`### Round 1 greps`), every remaining hit judged |
| BASE-21 | pass | no secret in output; test values are fake (`key-1`) |
| BASE-22 | pass | neutral names: Reserved, SECRET_API_KEY, full_screen, APP SCREEN |
| BASE-24 | pass | nothing staged or committed (`git diff --cached` empty) |
| BASE-25 | pass | fmt --all --check exit 0 and clippy --workspace --all-targets -D warnings exit 0, as written (round 1: r1-guard.log EXIT=0, 0 warnings) |
| BASE-38 | pass | rustfmt only on the task's 65 changed .rs files |
| BASE-54 | pass | target dir and logs only in qa-artifacts/RM-VRIDE/ |
| BASE-56 | pass | nothing added beyond the removal |
| COST-1 | pass | heavy commands via run-heavy |
| COST-3 | pass | no polling |
| COST-5 | pass | nothing left running (`pgrep -af rm-vride` empty) |
| COST-8 | pass | batched perl substitutions and Edit calls, batched reads |
| COST-10 | pass | related tests: the lib suites named in the brief + the touched integration tests |
| COST-16 | pass | trimmed outputs here, full logs in qa-artifacts/RM-VRIDE/ |
| COST-26 | pass | no full workspace test run; related sets only |
| COST-31 | pass | `## Failure cases` with results; `## Self-review` |
| COST-37 | pass | one CARGO_TARGET_DIR for every run |
| USER-20 "Cargo commands go through run-heavy with heavy_slots sized from the machine, so several may run at once" | pass | every cargo build/test/clippy run through run-heavy (round 1: r1-*.log) |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | round 1: the real login@hostname in terminal_tests.rs and its snapshot replaced by `user@host-with-a-longer-name`; `git grep` for the old login and host over the worktree: 0 hits; notes do not name it |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name strip lists, no clean-up code kept for the removed feature, no mention left in code, tests, i18n or docs" | pass | round 1: team-feature leftovers removed (registry `team` check, palette `Team:` query, `team` as unknown category, D-WS2-49 tags); `### Round 1 greps` lists commands and counts |

n-a: BASE-7 (no new input handling) · BASE-8, BASE-17 (no dependency change) · BASE-9, BASE-23 (no entry path or auth added; the accounts guard removal is D-NOAI-14) · BASE-11, BASE-13 (no stash/checkout/reset/clean) · BASE-15 (no process of others stopped) · BASE-18 (no sub-agents) · BASE-34 (nothing blocked) · BASE-37 (no bug fix) · BASE-51 (no experiment or mutation on a file) · COST-11 (no e2e) · COST-15 (no golden regenerated; server.txt label edited by hand, bytes checked by the test) · COST-38 (not batch build mode)

DONE RM-VRIDE

## Round 1 (review_RM-VRIDE.md round 0 findings)
Progress:
1. Finding 1 (USER-22, team leftovers): cleanup/cat/mod.rs registry test: `category_of("team").is_none()` assertion deleted; dialog_tests.rs: "Team:" dropped from the palette query list and the `starts_with("team.")` assertion deleted (SSH part kept); cleanup/cat/docker.rs tampered category and cleanup/cat/projects_tests.rs "unknown category" case now use `"no_such_category"`; tests/remote_guard.rs: D-WS2-49 tag removed from both comments.
2. Finding 2 (agent prose): commands/terminal.rs ("an editor, a pager, a `sudo` prompt"), vr-term terminal.rs ("an editor, a pager, `sudo`"), vr-server conn.rs ("a daemon, another program"), vr-core document.rs and watch.rs ("another program undoing its edit"), vr-fs ops.rs ("An editor or another program"). Comments only, no code change in vr-term/vr-server/vr-core/vr-fs.
3. Finding 3 (USER-21): terminal_tests.rs long_title_app title and snapshot render_terminal_long_titles_80x24.snap line 28 now `user@host-with-a-longer-name: ~/DEV/<dir>`. The placeholder has the same character count as the old login@hostname (28), so the tab bar truncation is unchanged; snapshot line 28 hand-edited (85 chars before and after, only the title text differs). `git grep` for the old host and login: 0 hits.
4. fmt --all --check exit 0. Tests + guard started (background).
5. document.rs doc comment reflowed so no line passes 100 columns.
6. Tests, guard and remote_guard done (below). Nothing left running.

### Replies per finding
- [major] USER-22 team leftovers: fixed (step 1).
- [minor] accounts folder tokens: user's decision, no code change (USER-22 rules out a code or README fix).
- [minor] old config keys warn: user's decision (D-NOAI-15), no code change.
- [minor] "agent" prose in six comments: fixed (step 2).
- Note USER-21 login@hostname: fixed (step 3).

### Round 1 greps (`git grep -n -I <pattern> -- . ':!.ai-dev-team'` in the worktree)
| Pattern | Hits | Judgement |
|---|---|---|
| round-0 AI pattern (see `Final grep` above) + `D-WS2-49\|vr-team\|team_data\|ai-dev-team\|dev-team\|"team` | 17 | 1 = root CLAUDE.md (repo tooling, accepted by the reviewer); 16 = `"team.vr-workspace"` / `"team"` workspace file names and the label of such a workspace in cli, completion, empty_workspace, nested_add, place, slash, welcome, workspace, workspace_ui tests: a user's workspace named "team", not the removed feature |
| `-i -w team` | 42 | all in four groups: `team.vr-workspace` examples (README:390 and the tests above), the welcome snapshots' recent workspace named "team" (4 .snap + welcome_tests), `registry.example.com/team/...` image name (cleanup_tests), ssh `known_hosts-of-the-team` path (ssh_tests), scripts/build-server.sh "maintainers and the team" (people). None names the AI team feature |
| `-i team` minus whole-word hits | 0 | no `teams`, `teammate`, `team_*` identifier |
| `-i -E 'vr-team\|vr_team\|team_data\|ai-dev-team\|dev-team\|D-WS2-[0-9]+\|D-NOAI\|\bteams?\.\|\[team\]\|team_'` | 92 lines | D-WS2-49: 0. D-NOAI: 0. Others: D-WS2-1/1a/2/4/7/12/13/15/20/22/24/25/31 tags (workspace add, links, Clean all, explorer scope, calendar, install, ssh palette; checked against decisions.md: none is about the team or AI feature) and `team.vr-workspace` file names |
| `-i -w -E 'agents?'` minus ssh-agent/gpg-agent/forward_agent/SSH_AGENT/"agent test strings | 36 | ssh/gpg agent prose (README:709, docs/remote.md:8/104, remote/connect.rs:48/404, commands/terminal.rs:477, remote_terminal_tests.rs:138, vr-remote testkit.rs:76, tests/apt/run.sh:78/255, SSH_AUTH_SOCK values) and the generic outside-writer test data/comments the reviewer accepted (vr-core document.rs tests, watch.rs:592 temp name, app_tests.rs, cleanup/tests.rs `/usr/bin/agent`, vr-search replace.rs:638). Left for the leader: vr-term/tests/pty.rs:425 "(vim, cat, an agent)" and vr-search/src/replace.rs:638 "An agent rewrites a.txt" read as the same sense as finding 2 but are outside this round's file list |
| old real login / host name of finding 3 | 0 | `.ai-dev-team/local.md` has no `## Private terms` section, so the USER-21 measurable `git grep -f` deny-list check has no input; the targeted grep for the old login and host is 0 |

### Evidence (round 1; logs in qa-artifacts/RM-VRIDE/, CARGO_TARGET_DIR=qa-artifacts/RM-VRIDE/target)
| Command | Exit | Result |
|---|---|---|
| run-heavy cargo test -p vr-ide --lib cleanup:: (r1-cleanup.log) | 0 | 214 passed; 0 failed (incl. the_registry_holds_every_settings_id_once_with_its_owner, docker a_tampered_or_blocked_item_is_refused_and_nothing_runs, projects tampered_or_blocked_items_are_refused_and_nothing_moves) |
| run-heavy cargo test -p vr-ide --lib dialog_tests (r1-dialog.log) | 0 | 27 passed; 0 failed (incl. palette_hides_every_ssh_command_but_they_stay_registered) |
| run-heavy cargo test -p vr-ide --lib terminal_tests (r1-terminal.log) | 0 | 86 passed; 0 failed (incl. render_long_titles_80x24, long_titles_keep_the_active_tab_the_hint_and_the_status_in_view); no .snap.new written |
| run-heavy cargo test -p vr-ide --test remote_guard (r1-remote_guard.log) | 0 | 26 passed; 0 failed (880 s) |
| cargo fmt --all --check && run-heavy cargo clippy --workspace --all-targets -- -D warnings (r1-guard.log) | 0 | Finished, 0 warnings |
| vr-term / vr-server / vr-core / vr-fs tests | not run | comment-only edits there (brief: only if code changed); clippy compiled them |

### Failure cases (round 1)
- leftover name a narrow grep misses: greps above include whole-word, substring and team-feature patterns; every hit judged.
- snapshot width drift: the placeholder keeps the old title length (28 chars), snapshot line 28 keeps 85 chars; render_long_titles_80x24 passes against the hand-edited snapshot, no .snap.new.

Files changed (round 1): crates/vr-ide/src/cleanup/cat/mod.rs, crates/vr-ide/src/dialog_tests.rs, crates/vr-ide/src/cleanup/cat/docker.rs, crates/vr-ide/src/cleanup/cat/projects_tests.rs, crates/vr-ide/tests/remote_guard.rs, crates/vr-ide/src/commands/terminal.rs, crates/vr-term/src/terminal.rs, crates/vr-server/src/conn.rs, crates/vr-core/src/document.rs, crates/vr-core/src/watch.rs, crates/vr-fs/src/ops.rs, crates/vr-ide/src/terminal_tests.rs, crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_long_titles_80x24.snap.
7. (after commit 9baa2438, leader's request) Two more comments reworded, comments only: crates/vr-term/tests/pty.rs:425 "(vim, cat, another program)", crates/vr-search/src/replace.rs:638 "Another program rewrites a.txt ...". `cargo fmt --all --check` exit 0; no other command run (comments only).
