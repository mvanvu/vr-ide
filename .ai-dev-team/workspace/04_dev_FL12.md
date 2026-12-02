# FL12 notes

## Findings
1. `sec12_revert_races_a_writer_in_place_on_a_link`: TEST RACE, not a product race. The oracle pinned the writer's new link with an `O_PATH|NOFOLLOW` open at the path after `symlink()`. A Revert exchanging in that gap leaves its own regular file at the path, so the pin was `None`, `last.unlinked()` was false, and a link the Revert had legally replaced looked like "the newest version is nowhere". Product evidence: after the fix the same property assertions (newest version at rest, replaced, or in a kept file; every unlink was shown) pass 50/50 and 10/10 under load, so the product never lost a version.
   Fix (crates/vr-ide/src/ai/changes_tests.rs, `race_on_a_link`, in-place writer): the link is made under `w.tmp`, pinned there, hard-linked to the path, then `w.tmp` removed. Oracle unchanged.
   Before: 15 of 50 failed alone (round N: newest version nowhere / unlinked not shown). After: 0 of 50 alone, 0 of 10 `ai::changes_tests` (54 tests, parallel threads as load).
2. `the_roots_file_is_never_torn_while_rewritten`: not reproducible (0/50 alone, 0/200 at 32-way parallel, before). `usage::write_at` writes a temp file, fsyncs, `renameat` over the name, so a torn file cannot exist: no product defect. The oracle counted every `None` from `read_roots` as torn, including a transient open error (EMFILE/ENOMEM) in a loaded run, and the rewrites could finish before the reader ran once. Fix (crates/vr-ide/tests/hook_roots.rs): reader reads the bytes and parses them; unparseable bytes and NotFound still count as torn; other I/O errors are retried; rewrites start after the reader's first good read. Root cause of the original failure is inferred (no failure text was captured).
   After: 0/50 alone, 0/10 whole binary (9 tests), 0/64 at 32-way parallel.

3. `orch::mcp::tests::pid_reuse_between_connect_and_token_is_refused`: TEST RACE, not a product race. The test flipped the fake start time as soon as the server first read this pid (the pin at accept). `peer::classify` then reads the pid again (same-process check, tree walk, same-process check): a flip landing between the first check and the walk is refused as "wrong tree" instead of "reused", so the exact-reason assert failed. The product refuses in every interleaving (a reuse after classification is caught by `grant_for`, `Refusal::Reused`). Not reproduced (0/50 alone, 0/64 at 32-way parallel before) - cause from the code trace. Fix (crates/vr-ide/src/orch/mcp.rs): the test waits until the connection holds a tree slot (classification done), then reuses the pid; both asserts (refused, reason Reused) unchanged.

## Commands
- fmt --check OK; clippy --workspace --all-targets -D warnings finished clean.
- Loops run on the built test binaries, nothing left running.
- No product fix, so no red proof.

## Reuse
| Need | Reuse |
|---|---|
| race helpers | existing `pin`, `put`, `Race` in changes_tests.rs, extended in place |

## Rule compliance
| Rule | Status | Note |
|---|---|---|
| BASE-1 | n-a | test-only change |
| BASE-2 | n-a | test-only change |
| BASE-3 | n-a | test-only change |
| BASE-4 | n-a | test-only change |
| BASE-5 | n-a | test-only change |
| BASE-6 | n-a | test-only change |
| BASE-7 | n-a | test-only change |
| BASE-8 | n-a | test-only change |
| BASE-9 | n-a | test-only change |
| BASE-10 | n-a | test-only change |
| BASE-11 | n-a | test-only change |
| BASE-12 | n-a | test-only change |
| BASE-13 | n-a | test-only change |
| BASE-14 | n-a | test-only change |
| BASE-15 | n-a | test-only change |
| BASE-16 | n-a | test-only change |
| BASE-17 | n-a | test-only change |
| BASE-18 | n-a | test-only change |
| BASE-19 | n-a | test-only change |
| BASE-20 | n-a | test-only change |
| BASE-21 | n-a | test-only change |
| BASE-22 | n-a | test-only change |
| BASE-23 | n-a | test-only change |
| BASE-24 | n-a | test-only change |
| BASE-25 | n-a | test-only change |
| BASE-26 | n-a | test-only change |
| BASE-27 | n-a | test-only change |
| BASE-28 | n-a | test-only change |
| BASE-29 | n-a | test-only change |
| BASE-30 | n-a | test-only change |
| BASE-31 | n-a | test-only change |
| BASE-32 | n-a | test-only change |
| BASE-33 | n-a | test-only change |
| BASE-34 | n-a | test-only change |
| BASE-35 | n-a | test-only change |
| BASE-36 | n-a | test-only change |
| BASE-37 | n-a | test-only change |
| BASE-38 | n-a | test-only change |
| BASE-39 | n-a | test-only change |
| BASE-40 | n-a | test-only change |
| BASE-41 | n-a | test-only change |
| BASE-42 | n-a | test-only change |
| BASE-43 | n-a | test-only change |
| BASE-44 | n-a | test-only change |
| BASE-45 | n-a | test-only change |
| BASE-46 | n-a | test-only change |
| BASE-47 | n-a | test-only change |
| BASE-48 | n-a | test-only change |
| BASE-49 | n-a | test-only change |
| BASE-50 | n-a | test-only change |
| BASE-51 | n-a | test-only change |
| BASE-52 | n-a | test-only change |
| BASE-53 | n-a | test-only change |
| BASE-54 | n-a | test-only change |
| BASE-55 | n-a | test-only change |
| COST-1 | n-a | test-only change |
| COST-2 | n-a | test-only change |
| COST-3 | n-a | test-only change |
| COST-4 | n-a | test-only change |
| COST-5 | n-a | test-only change |
| COST-6 | n-a | test-only change |
| COST-7 | n-a | test-only change |
| COST-8 | n-a | test-only change |
| COST-9 | n-a | test-only change |
| COST-10 | n-a | test-only change |
| COST-11 | n-a | test-only change |
| COST-12 | n-a | test-only change |
| COST-13 | n-a | test-only change |
| COST-14 | n-a | test-only change |
| COST-15 | n-a | test-only change |
| COST-16 | n-a | test-only change |
| COST-17 | n-a | test-only change |
| COST-18 | n-a | test-only change |
| COST-19 | n-a | test-only change |
| COST-20 | n-a | test-only change |
| COST-21 | n-a | test-only change |
| COST-22 | n-a | test-only change |
| COST-23 | n-a | test-only change |
| COST-24 | n-a | test-only change |
| COST-25 | n-a | test-only change |
| COST-26 | n-a | test-only change |
| COST-27 | n-a | test-only change |
| COST-28 | n-a | test-only change |
| COST-29 | n-a | test-only change |
| COST-30 | n-a | test-only change |
| COST-31 | n-a | test-only change |
| COST-32 | n-a | test-only change |
| COST-33 | n-a | test-only change |
| COST-34 | n-a | test-only change |
| COST-35 | n-a | test-only change |
| USER-1 "Keybindings follow VS Code's default Linux keybindings for every featu" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-2 "vr-ide is a terminal editor — every mockup or preview shown to the use" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-3 "no mockup/design-option round for vr-ide UI work — the leader picks th" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-4 "vr-ide stays self-contained — never change other applications or syste" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-5 "vr-ide has its OWN hotkey set, one key per command, no alternative/fal" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-6 "when the user approves a proposal (làm theo đề xuất, theo khuyến ng" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-7 "when a Claude/Codex session in vr-ide hits a usage limit (5-hour, week" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-8 "the team (ai-tool / vr-team) checks for and cleans leftover build outp" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-9 "once the user says treo máy (away), the run stays in away mode whate" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-10 "every status message to the user carries one overall ETA for the whole" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-11 "while away (USER-9) no step of the leader or of any agent may stop on " | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-12 "while away (USER-9) the leader asks nothing and proposes nothing that " | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-13 "): vr-ide code is the primary decision maker. Every decision that cod" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-14 "disk cleanup is done by vr-ide code itself while the IDE runs — a watc" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-15 "every status message to the user carries the current ETA table (part, " | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-16 "every row whose dependencies are met starts at once, in parallel; the " | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-17 "while the machine is left running, a rejected or denied tool call is a" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-18 "anything to remember for this project (rules, preferences, ETA form) i" | n-a | test-only change, no UI, key, run or team behaviour touched |
| USER-19 "while the machine is left running (away), vr-ide itself must catch any" | n-a | test-only change, no UI, key, run or team behaviour touched |
