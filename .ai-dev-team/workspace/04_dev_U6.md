# U6 notes
Changed: crates/vr-fs/src/file_index.rs (ctrl+p index, also used by the SSH helper listing via vr_server::search::file_list).
- Two passes per root: gitignore-honouring pass, then a rules-off pass adding ignored files (recorded in `ignored`). `.git`, `node_modules`, `target` pruned in both passes. MAX_FILES cap / cancel checks apply to both passes.
- query sort: equal score -> non-ignored before ignored, then shorter path.
- Workspace search (vr-search) untouched. SSH: file list goes through FileIndex::build so ignored files are listed; the ignored-rank flag is not carried over the wire (from_listing has none), so the tie rule is local only.
Tests: file_index_lists_dotenv_and_ignored_files_but_not_dependency_folders, file_index_ranks_a_non_ignored_file_above_an_ignored_one_on_equal_score; updated file_index_lists_ignored_files_but_not_heavy_folders (renamed) and the two-root test (debug.log now listed).
Red proof: before the fix .env/build/out.txt absent (ignore rules honoured) and no ranking flag.
Snapshots: none expected.
## Self-review
Bounded walk preserved; no new deps.
## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff = crates/vr-fs/src/file_index.rs only (walk, sort, tests) |
| BASE-2 | pass | public API of FileIndex unchanged; only listing content and tie order change |
| BASE-3 | pass | tests `file_index_lists_dotenv_and_ignored_files_but_not_dependency_folders` and `file_index_ranks_a_non_ignored_file_above_an_ignored_one_on_equal_score` fail on the old walk (ignore rules hid .env, no ignored flag) |
| BASE-4 | pass | `cargo test -p vr-fs --lib file_index`: 12 passed, 0 failed |
| BASE-5 | pass | run through run-heavy.sh, nothing left running |
| BASE-6 | pass | English why-only comments (HEAVY_DIRS, walk_one, walk_pass docs) |
| BASE-14 | pass | no sleep or poll loops |
| BASE-24 | pass | no git add/commit/stash run |
| BASE-25 | pass | rustfmt run on the changed file only; guard at the batch gate |
| BASE-38 | pass | rustfmt only on crates/vr-fs/src/file_index.rs |
| BASE-51 | pass | no experiment or mutation on project files |
| BASE-54 | pass | target dir in qa-artifacts/U6/target |
| COST-1 | pass | compile and tests via run-heavy.sh |
| COST-8 | pass | batched Edit calls, one perl substitution |
| COST-9 | pass | nothing left running |
| COST-31 | pass | `## Self-review` section |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys." | pass | no key added or changed; keymap.toml untouched |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | code decides which files are listed, pruned and ranked; no model involved |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names in the diff or these notes |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | only removed name is the test `file_index_respects_gitignore` (renamed); `grep -rn file_index_respects_gitignore crates` returns 0 hits |
n-a: BASE-7 (no commit; leader commits) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-9, BASE-11, BASE-12, BASE-13 (own worktree only, nothing outside the repo) · BASE-10, BASE-15, BASE-18, BASE-19, BASE-20 (one test run, no agents, no removed symbols) · BASE-16, BASE-22, BASE-23 (no new component or entry path) · BASE-21 (no secrets) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31, BASE-39, BASE-42 (no shared data, containers, schema or test settings) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser, outward writes or credentials) · BASE-32, BASE-35, BASE-45 (D-UX3-4 followed, no spec rows) · BASE-33 (no other system relied on) · BASE-34 (no blocked step) · BASE-36 (no app-scope change) · BASE-37 (real-app replay at qc) · BASE-43, BASE-44 (no access rules, no fake adapter) · BASE-46 (no runtime evidence produced) · BASE-47 (no computed value fixed) · BASE-48, BASE-49 (no machine state reported) · BASE-50 (not a verifier) · BASE-52 (no request closed) · BASE-53 (no stored outside value) · BASE-55 (TUI, profile e2e n-a)
n-a: COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-13, COST-16, COST-18 (no suite, e2e, browser or sweep runs) · COST-12, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-22 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no snapshot regenerated) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no long verification run) · COST-25 (no load generator) · COST-26, COST-37, COST-38, COST-39 (one run via run-heavy.sh, no leftovers) · COST-28 (no flake seen) · COST-30 (reviewer rule)
n-a: REAL, EASE (no screen, layout or interaction changed; the finder only changes which files its list holds)
DONE U6
