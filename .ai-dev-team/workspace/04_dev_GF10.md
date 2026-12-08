# GF10 notes
- Cause: scope filter (query_in, starts_with on shown prefix) is correct. The test typed "c.txt"; the whole-path fuzzy fallback matches src/a.txt (c of "src", then ".txt"), so the list was not empty. Test query now "other" (no 'o' in src paths; would match other/c.txt if the scope leaked). Same fragile query in vr-fs query_in test changed to "srcx".
- rustfmt --edition 2024 on crates/vr-fs/src/file_index.rs and crates/vr-ide/src/explorer_menu_tests.rs; --check ok. No cargo run (USER-20), tests left to the gate.
## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-16 | pass | no new code; the existing FileIndex::query_in is reused |
| BASE-19 | pass | this notes file |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt run only on the two changed files; --check ok |
| BASE-51 | pass | no experiments or mutations run |
| COST-9 | pass | nothing left running |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | no cargo run at all; tests left to the gate |
| AC-E1 | pass | (D-WS2-12) scope = selected folder; space_space_in_the_explorer_lists_only_the_files_under_the_folder now types "other", fixed test not run |
n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-11, BASE-12, BASE-13, BASE-14, BASE-15, BASE-17, BASE-18, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-54, BASE-55 (not exercised by this test and format fix)
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-39 (no heavy runs)
