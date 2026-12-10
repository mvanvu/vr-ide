# GF-KEYDOC notes

Root cause (probable, not proven): the B3 gate ran `cargo test` with a shared target dir (`.ai-dev-team/workspace/qa-artifacts/NOAI/target`). Its log shows only vr-remote, vr-git and vr-ide recompiled; the vr-config test binary was reused. The test read docs through `env!("CARGO_MANIFEST_DIR")`, which is fixed at compile time, so a reused binary points at the tree that built it (an earlier worktree, since removed). Evidence for: no test or script in the repo writes README.md or docs/*.md (golden.rs writes only under tests/golden), main-tree reflog shows no commit or merge between 16:58 and 17:16, and the docs' mtimes (README 16:58, keymap.md 11:30) predate the failure, so neither was briefly absent. Mode 0600 does not matter (error was NotFound, same user). I could not inspect the baked path in the binary (reading the scratch target dir was denied), so the cause stays unproven.

Fix: `crates/vr-config/tests/config.rs` and `crates/vr-ide/src/slash_tests.rs` (docs_table_matches_the_registry, same pattern) read `CARGO_MANIFEST_DIR` at run time, and the read errors now name the path. Assertions unchanged. Not run (no cargo per project rule); rustfmt applied.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-6 | pass | comments describe current behaviour only |
| BASE-11 | pass | no git checkout/restore/stash/switch used |
| BASE-38 | pass | rustfmt run only on the two changed files |
| BASE-54 | pass | no scratch output written |
| COST-5 | pass | nothing left running |
| COST-8 | pass | edits made with the Edit tool |
| USER-21 | pass | USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: `example.com`, `host.example`, `id_example`, `user@example.com`, `project-a`. The deny-list lives only in the gitignored `.ai-dev-team/local.md` (`## Private terms`) and is never copied into a tracked file, a brief written to disk, or a board line. Measurable: `git grep -i -E -f <those lines>` on tracked files finds nothing.": test error messages name only repo paths |
