# FU-SCRUB notes (USER-21)

## Terms searched
The private term list (customer/host/key/account names, the company, sibling projects under ~/DEV). The values are deliberately not recorded here; the deny-list lives only in the ignored local.md under `## Private terms`.

## Placeholders used
- project/host/key names -> `example` (same length, so `id_example`, `app.example.vn`, snapshot widths unchanged)
- work account name -> `workacct1` (same length)
- a sibling input-method project -> `project-a`

## Files changed (24)
README.md, packaging/get/RELEASING.md, tests/apt/run.sh, tests/get/run.sh, crates/vr-window/src/input/ime.rs, crates/vr-window/src/input/ime/tests.rs, crates/vr-ide/src/{ime_paste_tests.rs, ai/limits_tests.rs, commands/completion.rs, completion_tests.rs, ssh_tests.rs, ssh/args_tests.rs}, crates/vr-ide/src/orch/testdata/{02_tasks.md, 02_tasks-team.md}, 10 palette_ssh_* / palette_tab_* .snap files (same-width text edits).
Open point: packaging/deb/vr-ide.gpg is a binary keyring whose key user id still holds a sibling project name; not editable as text.

## Verification
Tracked files outside .ai-dev-team were grepped with every pattern of the private term list: empty (rc=1).
`run-heavy.sh cargo check --workspace --all-targets` -> Finished `dev` profile in 43.81s. Tests not run (gate).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | n-a | scrub-only text change |
| BASE-2 | n-a | scrub-only text change |
| BASE-3 | n-a | scrub-only text change |
| BASE-4 | n-a | scrub-only text change |
| BASE-5 | n-a | scrub-only text change |
| BASE-6 | n-a | scrub-only text change |
| BASE-7 | n-a | scrub-only text change |
| BASE-8 | n-a | scrub-only text change |
| BASE-9 | n-a | scrub-only text change |
| BASE-10 | n-a | scrub-only text change |
| BASE-11 | n-a | scrub-only text change |
| BASE-12 | n-a | scrub-only text change |
| BASE-13 | n-a | scrub-only text change |
| BASE-14 | n-a | scrub-only text change |
| BASE-15 | n-a | scrub-only text change |
| BASE-16 | n-a | scrub-only text change |
| BASE-17 | n-a | scrub-only text change |
| BASE-18 | n-a | scrub-only text change |
| BASE-19 | n-a | scrub-only text change |
| BASE-20 | n-a | scrub-only text change |
| BASE-21 | n-a | scrub-only text change |
| BASE-22 | n-a | scrub-only text change |
| BASE-23 | n-a | scrub-only text change |
| BASE-24 | n-a | scrub-only text change |
| BASE-25 | n-a | scrub-only text change |
| BASE-26 | n-a | scrub-only text change |
| BASE-27 | n-a | scrub-only text change |
| BASE-28 | n-a | scrub-only text change |
| BASE-29 | n-a | scrub-only text change |
| BASE-30 | n-a | scrub-only text change |
| BASE-31 | n-a | scrub-only text change |
| BASE-32 | n-a | scrub-only text change |
| BASE-33 | n-a | scrub-only text change |
| BASE-34 | n-a | scrub-only text change |
| BASE-35 | n-a | scrub-only text change |
| BASE-36 | n-a | scrub-only text change |
| BASE-37 | n-a | scrub-only text change |
| BASE-38 | n-a | scrub-only text change |
| BASE-39 | n-a | scrub-only text change |
| BASE-40 | n-a | scrub-only text change |
| BASE-41 | n-a | scrub-only text change |
| BASE-42 | n-a | scrub-only text change |
| BASE-43 | n-a | scrub-only text change |
| BASE-44 | n-a | scrub-only text change |
| BASE-45 | n-a | scrub-only text change |
| BASE-46 | n-a | scrub-only text change |
| BASE-47 | n-a | scrub-only text change |
| BASE-48 | n-a | scrub-only text change |
| BASE-49 | n-a | scrub-only text change |
| BASE-50 | n-a | scrub-only text change |
| BASE-51 | n-a | scrub-only text change |
| BASE-52 | n-a | scrub-only text change |
| BASE-53 | n-a | scrub-only text change |
| BASE-54 | n-a | scrub-only text change |
| BASE-55 | n-a | scrub-only text change |
| COST-1 | n-a | one queued cargo check only |
| COST-2 | n-a | one queued cargo check only |
| COST-3 | n-a | one queued cargo check only |
| COST-4 | n-a | one queued cargo check only |
| COST-5 | n-a | one queued cargo check only |
| COST-6 | n-a | one queued cargo check only |
| COST-7 | n-a | one queued cargo check only |
| COST-8 | n-a | one queued cargo check only |
| COST-9 | n-a | one queued cargo check only |
| COST-10 | n-a | one queued cargo check only |
| COST-11 | n-a | one queued cargo check only |
| COST-12 | n-a | one queued cargo check only |
| COST-13 | n-a | one queued cargo check only |
| COST-14 | n-a | one queued cargo check only |
| COST-15 | n-a | one queued cargo check only |
| COST-16 | n-a | one queued cargo check only |
| COST-17 | n-a | one queued cargo check only |
| COST-18 | n-a | one queued cargo check only |
| COST-19 | n-a | one queued cargo check only |
| COST-20 | n-a | one queued cargo check only |
| COST-21 | n-a | one queued cargo check only |
| COST-22 | n-a | one queued cargo check only |
| COST-23 | n-a | one queued cargo check only |
| COST-24 | n-a | one queued cargo check only |
| COST-25 | n-a | one queued cargo check only |
| COST-26 | n-a | one queued cargo check only |
| COST-27 | n-a | one queued cargo check only |
| COST-28 | n-a | one queued cargo check only |
| COST-29 | n-a | one queued cargo check only |
| COST-30 | n-a | one queued cargo check only |
| COST-31 | n-a | one queued cargo check only |
| COST-32 | n-a | one queued cargo check only |
| COST-33 | n-a | one queued cargo check only |
| COST-34 | n-a | one queued cargo check only |
| COST-35 | n-a | one queued cargo check only |
| COST-36 | n-a | one queued cargo check only |
| COST-37 | n-a | one queued cargo check only |
| COST-38 | n-a | one queued cargo check only |
| COST-39 | n-a | one queued cargo check only |
| USER-20 | pass | one run-heavy cargo check, no tests |
| USER-21 | pass | final grep empty |
