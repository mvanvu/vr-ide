# FX-SEC16 SEC-16 gaps outside links

Mode: fix (security). Worktree `.claude/worktrees/ws2-fx-sec16`, branch `team/ws2-fx-sec16`, base b3eb4eb. Not staged, not committed.
Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback.

## Progress
- start: notes created
- step: read code (app.rs open_path, slash::in_accounts, vr-fs file_index/tree, vr-search project walk); design: vr_core::private shared registry; wrote crates/vr-core/src/private.rs + tests
- step: code: vr-fs file_index walk + tree children, vr-search walk_builder/run_search/visit, slash::in_accounts delegates, ai::accounts::protect, App::open_path guard, main.rs protect; tests written; rustfmt on changed files
- step: capabilities.md line added; cargo check queued (background)
- step: cargo check rc=0, no warnings; target dir removed; self-review; one post-check edit (`real(d)` → `real(d.as_path())`, same types, rustfmt --check clean)

## Design
One shared guard (USER-13): new `vr_core::private` (crates/vr-core/src/private.rs), a process-wide list of folders that no local walk, listing or open enters.
- `protect(dir)` — adds a folder (idempotent; the folder need not exist yet).
- `is_private(path)` — canonical form (links resolved; a missing tail taken as written, `..` applied) is the folder or under it. Catches a new file not yet made, a `..` detour and a symlink into the folder.
- `Skip::under(root)` — resolves `root` and the protected folders once per walk / listing; `whole()` when the root itself is private; `hides(entry)` is one path equality per entry (the protected folders spelled from `root`, which is how a no-follow walk spells its entries). Empty list → no cost at all.

Consumers (every one goes through the same module):
- Go to File index: `crates/vr-fs/src/file_index.rs` `walk_roots` (a private root is not opened: `"<root>: private folder"` error) and `walk_one` (`filter_entry` skips the folder, never entered; a symlink into it is not stat'ed through).
- Project search: `crates/vr-search/src/project.rs` `walk_builder` (filter_entry), `run_search` (private root refused with an Error message, not opened), `visit` (a symlink into the folder is never read).
- Explorer and path completion listing: `crates/vr-fs/src/tree.rs` `Tree::children` (private dir → empty listing without `read_dir`; the folder's entry and links into it are not listed). Explorer (`LocalFs::children`) and slash completion use it.
- Open: `App::open_path` (crates/vr-ide/src/app.rs) refuses first thing, before the open-tab lookup, with the existing `wserr.private` text ("private folder: {path} cannot be opened"); callers already report the error as a notice (`report_open_error`, `app.error`, session restore skip list). Covers Go to File, search results, explorer, typed Open, CLI argument and session restore (all call `open_path` for LOCAL).
- `commands::slash::in_accounts` now puts the app's own `<state>/accounts` in the list and asks `vr_core::private::is_private` — the existing workspace/picker callers and the new open guard share one list.
- Registration: `ai::accounts::protect(state)`; `main.rs` calls it with `vr_config::state_dir()` right where the editor starts (after the helper forms, before `App::load_workspace`); `App::load_workspace` uses the same `vr_config::state_dir()`. A source test pins that order.
- Remote / SSH places: unaffected — their listings and walks run in the remote helper process, which never calls `protect`, so its list is empty.
- Performance: nothing per entry when the list is empty; with a protected folder, one `canonicalize` of the root + one per protected folder per walk / per explorer listing, one equality check per walk entry, and one `canonicalize` per symlink entry (symlinks only).

## Files changed
- crates/vr-core/src/private.rs (new: guard + 5 unit tests)
- crates/vr-core/src/lib.rs (`pub mod private;`)
- crates/vr-fs/src/file_index.rs (walk guard + test)
- crates/vr-fs/src/tree.rs (listing guard + test)
- crates/vr-search/src/project.rs (walk / root / symlink guard + test)
- crates/vr-ide/src/ai/accounts.rs (`protect(state)`)
- crates/vr-ide/src/commands/slash.rs (`in_accounts` delegates to the shared guard)
- crates/vr-ide/src/app.rs (`App::open_path` only: refuse at the top)
- crates/vr-ide/src/main.rs (one `protect` call at editor start)
- crates/vr-ide/src/place_audit_tests.rs (`commands/slash.rs` guarded count 7 → 5: the two marked `canonicalize` lines of `in_accounts` are gone)
- crates/vr-ide/src/lib.rs (`mod private_guard_tests;`)
- crates/vr-ide/src/private_guard_tests.rs (new: App-level tests)

## Tests for the gate
Batch build mode (USER-20): no test was run here; each below is expected red on b3eb4eb (the guard is absent: the credentials file is listed/found/opened, or the module does not exist) and green with this diff.
- vr-core `private::tests::private_covers_the_folder_what_is_in_it_and_a_file_not_made_yet` — folder, file inside, file not made yet, `..` detour are private; siblings `state`, `accounts-old`, `accounts/../other.txt` are not.
- vr-core `private::tests::private_follows_a_link_into_the_folder` — a symlink to the credentials file and through a symlinked folder are private.
- vr-core `private::tests::protect_keeps_one_entry_per_folder` — idempotent registration.
- vr-core `private::tests::skip_names_the_folder_in_the_spelling_of_the_root` — `hides` exact folder only; root inside → `whole`; unrelated root → nothing hidden.
- vr-core `private::tests::skip_of_a_root_reached_through_a_link_uses_the_link_spelling` — a root reached through a link still hides the folder.
- vr-fs `file_index::tests::file_index_never_lists_the_ai_accounts_folder` — root holding `.local/state/vr-ide/accounts/work/.credentials.json`: index = `[.local/state/vr-ide/recent.toml, src/main.rs]` (no credentials, no symlink to it); multi-root same; a root inside the folder → Error "private folder".
- vr-fs `tree::tests::tree_never_lists_the_ai_accounts_folder` — with hidden + ignored shown: `state` lists only `recent.toml`; the folder and its subfolder list nothing; links into it not shown; expanding a link to it lists nothing.
- vr-search `project::tests::search_never_reads_the_ai_accounts_folder` — "needle" in the credentials file is not found (nor through a symlink); a root inside the folder → Error "private folder", no matches.
- vr-ide `private_guard_tests::private_guard_open_path_refuses_a_file_of_an_account_folder` — absolute, root-relative, not-yet-made, `..` detour and symlink paths all refused with "private folder", no tab; `src/main.rs` still opens.
- vr-ide `private_guard_tests::private_guard_explorer_with_hidden_files_shown_never_lists_the_folder` — explorer with hidden shown, `.local/state/vr-ide` expanded: `recent.toml` shown, nothing under `accounts`.
- vr-ide `private_guard_tests::private_guard_go_to_file_never_offers_a_file_of_the_folder` — ctrl+p index = `[.local/state/vr-ide/recent.toml, src/main.rs]`.
- vr-ide `private_guard_tests::private_guard_the_editor_protects_the_store_before_it_loads_the_app` — main.rs calls `protect(&vr_config::state_dir())` before `App::load_workspace(`.
- vr-ide `private_guard_tests::private_guard_slash_check_and_open_share_one_list` — `in_accounts` and `vr_core::private::is_private` agree.
- Related existing tests to include at the gate (touch changed files / behaviour): `place_audit_tests` (count change), `slash_tests::ws_open_refuses_the_accounts_folder_and_what_is_under_it`, `empty_workspace_tests`, `nested_add_tests`, `place_tests` (in_accounts callers), `explorer_tests`, `search_tests`, vr-fs `file_index`/`tree` tests, vr-fs `tests/place.rs`, vr-search `project` tests.

## Commands run + result (trimmed)
- `rustfmt --edition 2024 crates/vr-core/src/private.rs crates/vr-fs/src/file_index.rs crates/vr-fs/src/tree.rs crates/vr-search/src/project.rs crates/vr-ide/src/private_guard_tests.rs crates/vr-ide/src/commands/slash.rs crates/vr-ide/src/ai/accounts.rs` → no output; `rustfmt --edition 2024 --check crates/vr-ide/src/app.rs crates/vr-ide/src/main.rs` → rc=0; `rustfmt --check crates/vr-core/src/private.rs` after the last edit → rc=0.
- `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FX-SEC16/target $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` (background task, log `qa-artifacts/FX-SEC16/check.log`):
  ```
      Checking vr-ide v0.1.0 (.../worktrees/ws2-fx-sec16/crates/vr-ide)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 44.89s
  rc=0
  ```
  no `warning`/`error` lines (`grep -E "^(warning|error)" check.log` empty). Target dir removed after (`rm -rf qa-artifacts/FX-SEC16/target`). The wrapper reported no leftover processes.
- One edit after the check: `filter_map(|d| real(d))` → `filter_map(|d| real(d.as_path()))` in private.rs (same types; avoids a clippy closure lint); unverified by compiler until the gate.

## Deviations from the plan (with reason)
- The guard lives in a new vr-core module rather than per crate: vr-fs and vr-search cannot reach vr-ide's state dir, and a shared process-wide list makes every walk consult it without each caller passing it (USER-13). The index build call in app.rs (`start_index`) is therefore untouched, as the brief asked (app.rs: `open_path` only).
- Registration in `main.rs` (not `App::load_workspace` in app.rs, which the brief kept off limits); same `vr_config::state_dir()`, pinned by a source test. `in_accounts` also registers the app's own store (covers tests and any `ai.state_dir` override).
- Refusal text reuses `wserr.private` ("private folder: {path} cannot be opened") — no new i18n key.

## i18n keys for the leader
None added. Optional later: a file-specific text instead of reusing `wserr.private` for a refused file.

## Out-of-scope issues noticed
- `FolderPicker::read_folders(dir, private)` (folder_picker.rs) keeps its own private list built from `accounts_dir`; it works, but could ask `vr_core::private` too.
- `place_audit_tests` does not list `vr_core::private::is_private` as a local-disk pattern (it canonicalizes); vr-ide calls it only through `in_accounts`/`open_path` on LOCAL paths.
- The inotify watcher of a root at `$HOME` may still watch below the accounts folder (events only, no content read); not in this task's list.
- An SSH place to localhost walks through the remote helper process, whose list is empty (per the brief: remote places not affected).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| accounts folder path | brief, `grep -rn accounts_dir` | reused `ai::accounts::accounts_dir(state)` |
| App-level accounts check | brief (W1/FX-L1 guard) | reused `commands::slash::in_accounts`, now backed by the shared list |
| refusal text | `grep -n private i18n/en.toml`, workspace.rs | reused `WorkspaceError::Private(path).message(lang)` (`wserr.private`) |
| shared walker guard | capabilities.md, `grep -rn "fn in_accounts\|private" vr-fs vr-search vr-core` | none existed below vr-ide → new `vr_core::private`, added to capabilities.md |
| test wait for index | explorer_tests.rs `wait_index` (private fn) | same loop inline in private_guard_tests.rs |

## Self-review (COST-31)
code-review-checklist pass over the diff: correctness (missing-tail and `..` handling of `real`, root-is-private, link spelling), edge cases (symlink entries, nonexistent target in `open_path`, empty list), error handling (private root → reported error, not silent), performance (no per-entry cost unless a protected folder sits under the root), tests per entry path. Found and fixed: the closure lint above; dropped a stale `// place: guarded` marker and corrected the audit count.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | only cargo command: one `run-heavy.sh cargo check --workspace --all-targets` with CARGO_TARGET_DIR=qa-artifacts/FX-SEC16/target, rc=0; target removed |
| USER-13 "code enforces it, deterministically, at one shared guard — not per caller by convention" | pass | one guard `vr_core::private` (crates/vr-core/src/private.rs) consulted inside vr-fs walk/listing, vr-search walk and `App::open_path`/`in_accounts`; no caller passes or remembers it |
| SEC-16 | pass | index, search, explorer/completion listing skip the accounts folder (never `read_dir`/read inside; root inside refused); `App::open_path` refuses; tests listed under Tests for the gate |
| BASE-1 | pass | diff: the files of the board row (open_path, file_index walk, vr-search walk, explorer listing via Tree::children, tests) + vr-core module, main.rs registration, audit count; app.rs only `open_path` |
| BASE-2 | pass | no contract change; public fns added only (`vr_core::private`, `ai::accounts::protect`) |
| BASE-3 | pass | batch mode (COST-38): 13 tests written, each expected red on b3eb4eb and listed with what it proves under Tests for the gate |
| BASE-4 | pass | cargo check output above; tests run at the batch gate |
| BASE-5 | pass | cargo check through run-heavy.sh; nothing left running |
| BASE-6 | pass | English, why-comments only (e.g. private.rs header, tree.rs "A link into that folder is not shown either") |
| BASE-9 | pass | the open entry point and every local walk/listing refuse the private folder; no secret logged (errors carry the path only) |
| BASE-10 | pass | no test run here (batch mode); related set listed for the gate |
| BASE-11 | pass | no stash/checkout/reset; worktree only |
| BASE-14 | pass | cargo check ran as a background task, turn ended, resumed on notification |
| BASE-15 | pass | no process stopped; only my own background task, finished |
| BASE-16 | pass | ## Reuse table; capabilities.md line added |
| BASE-17 | pass | nothing installed; nothing in $TEAM_TOOLS |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created first, progress lines per step |
| BASE-22 | pass | test names `private_guard_*` (file prefix like `place_audit_*`), crate tests follow neighbours (`file_index_*`, `tree_*`, `search_*`) |
| BASE-23 | pass | entry paths: open_path (absolute, relative, new file, `..`, symlink — covers palette/search/explorer/typed/CLI/session callers), index, search, explorer, completion (Tree::children), multi-root index |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard deferred to the batch gate per USER-20 (no cargo besides one check); `rustfmt --check` on changed files clean |
| BASE-32 | pass | D-WS2-16 (this task), D-WS2-1..3 (W1 accounts guard kept: `in_accounts` callers unchanged, now stricter for not-yet-made paths) |
| BASE-34 | pass | no denial met |
| BASE-38 | pass | rustfmt only on the changed files (listed above) |
| BASE-51 | pass | no experiment made; pre-edit copies of file_index.rs/tree.rs/project.rs in qa-artifacts/FX-SEC16/ kept for reference only |
| BASE-54 | pass | build output and log only in qa-artifacts/FX-SEC16/; target removed |
| COST-1 | pass | cargo check via run-heavy.sh |
| COST-3 | pass | no sleep/poll loops; background task notification |
| COST-8 | pass | batched reads, one Write per new file, Edit tool for edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set (incl. tests mentioning in_accounts / changed files) listed for the gate |
| COST-13 | pass | scratch only in qa-artifacts/FX-SEC16/ |
| COST-16 | pass | check output to check.log; summary read only |
| COST-26 | pass | no runs beyond the one check; related tests listed |
| COST-31 | pass | ## Self-review |
| COST-37 | pass | the one compiler command went through the wrapper with the brief's CARGO_TARGET_DIR |
| COST-38 | pass | batch mode: check only, ## Tests for the gate |
| COST-39 | pass | wrapper reported no leftover processes |
n-a: BASE-7 (no commit) · BASE-8 (no dependency added; vr-core already a dependency of vr-fs, vr-search, vr-ide) · BASE-12 (nothing outside the repo) · BASE-13 (no untracked file deleted) · BASE-20 (nothing removed but two marker lines of in_accounts, whose count was updated) · BASE-21 (no secret in output; test fixture token is fake) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code only) · BASE-29, BASE-41 (no browser, no credentials used) · BASE-31 (no container) · BASE-33 (no other system) · BASE-35 (no user-rules.md line for this area beyond USER-13/20) · BASE-36 (vr-ide scope) · BASE-37 (no running-app defect; found by source review) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-42 (no test settings changed) · BASE-43 (no access rule for roles) · BASE-44 (no fake adapter) · BASE-45, BASE-52 (no AC-n in brief) · BASE-46 (no runtime evidence; gate) · BASE-47 (no computed value) · BASE-48 (no machine state reported) · BASE-49 (no program usage probed) · BASE-50 (developer, not verifier) · BASE-53 (no stored value) · BASE-55 (no screen change)
n-a: COST-2, COST-6, COST-7, COST-19, COST-20, COST-21, COST-24 (qc/browser checks, not this role) · COST-4 (no suite run) · COST-5 (no browser/server) · COST-11 (no e2e) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-23 (no long run) · COST-25 (no load) · COST-28 (no flake) · COST-30 (reviewer)

## Blocked steps
- BLOCKED-STEP: read the USER-13 line of user-rules.md — denied by the permission classifier; the USER-13 row quotes the brief's rule text instead. `rule-checks.sh notes-table ... BASE-1..55 COST-1..39 USER-13 USER-20 SEC-16` → `ok`.

## GF14
Gate fix from GATE-WS2C (two vr-ide --lib failures + review nit). Worktree .claude/worktrees/ws2c-int (team/ws2c, f0e5e76).
- progress: notes read (FX-SEC16 notes, review, GATE-WS2C); root cause analysis started.
- progress: root causes found (toggle flips the default-on hidden setting off; in-process test server's vr-fs walks re-resolve the protected folder on every check). Edits made to crates/vr-core/src/private.rs and crates/vr-ide/src/private_guard_tests.rs; rustfmt clean.

### Root cause
1. `private_guard_explorer_with_hidden_files_shown_never_lists_the_folder`: `Settings::default()` already shows hidden files (explorer_tests: "shown by default"), so the test's single `explorer.toggle_hidden` turned them OFF. Test setup error; the guard does not touch the toggle (`commands/explorer.rs` `toggle_hidden` unchanged).
2. `remote_ai_qc_s8a_places_flow`: the test server is vr-remote's testkit running in the same process, so its vr-fs/vr-search walks of the server root consult the same process-wide list. `protected()` re-canonicalized every protected folder on every check (`real(d)` → realpath → `readlink(<state>/accounts)`), so a server-side walk statted the LOCAL accounts folder inside the SSH window. In production the helper is a separate process with an empty list, but the lazy re-resolve was the defect: a check must not stat this machine's state.

### Change
- crates/vr-core/src/private.rs: each protected folder is stored as `Folder { written (lexically cleaned), real (canonical, resolved once in protect) }`; `protected()` and `is_private` no longer stat the protected folders. `protect` on a known folder does no file-system call. Review nit taken: `is_private` checks the lexically cleaned path (`.`/`..` removed) against the written and canonical forms first and canonicalizes `path` only when that does not match. New helper `clean`. New test `private_covers_a_folder_made_after_it_was_protected` (folder protected before it exists, written with `./`, then made: still private, still hidden by `Skip::under`); `protect_keeps_one_entry_per_folder` reads `written`.
- crates/vr-ide/src/private_guard_tests.rs: toggle hidden files only when they are off, then assert they are on (assertion kept).
- Trade-off: a folder whose parent becomes a symlink AFTER protect is matched by its earlier spelling only; the editor protects its state at start (main.rs), so this needs a same-uid process to restructure the state folder.

### Commands (all cargo via run-heavy.sh, one at a time)
- `run-heavy.sh cargo test -p vr-core` → `test result: ok. 177 passed; 0 failed; 2 ignored` (+ 6, 1, 6 doc/integration all ok); private::tests 6/6 ok incl. the new one.
- `run-heavy.sh cargo test -p vr-ide --lib private_guard` → `test result: ok. 5 passed; 0 failed; ... 3192 filtered out`.
- `run-heavy.sh cargo test -p vr-ide --lib remote_ai_tests::qc_s8a` → `remote_ai_qc_s8a_places_flow ... ok`, picker and disconnected ok, child ignored (run by the flow); `test result: ok. 3 passed; 0 failed; 1 ignored`. strace is on PATH (/usr/bin/strace), so the spy assertions ran.
- `rustfmt --edition 2024 --check crates/vr-core/src/private.rs crates/vr-ide/src/private_guard_tests.rs` → rc=0.
- Not run here: vr-fs / vr-search crate tests (they call `protect`/`is_private`/`Skip` with unchanged signatures) — for the next gate.

Files changed: crates/vr-core/src/private.rs, crates/vr-ide/src/private_guard_tests.rs. No other file, no .snap.new touched. Nothing left running.

### Rule compliance GF14
| Rule | Status | Evidence |
|---|---|---|
| SEC-16 | pass | guard still refuses/skips the accounts folder (private_guard 5/5, vr-core private 6/6); checks no longer stat the folder at all, and `is_private` refuses a path spelled inside it without a stat inside |
| USER-20 | pass | every cargo command through run-heavy.sh, one at a time; rustfmt direct on the two changed files |
