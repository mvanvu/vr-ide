# Review FU-AUTOSW (code) — commit c2630c0 on team/auto-switch (base ff5be26)

Tools available: Read, Bash (read-only git/grep), Write (this report only), Skill, SendMessage, SubagentHandback.

## Findings

No blocker or major findings.

[minor] README.md:1023-1024 (codex part of the limit switch, outside the task's diff) — stale "not switching accounts" line
Scenario: a codex tab hits its limit before codex's first answer, so its id is unknown. `on_limit` → `move_on` (switch.rs:636) switches to the next account on a new conversation and the notice ends `; new conversation, the old one stays on codex@work`. The README still says `codex@work: session id not known; not switching accounts`. That string appears nowhere in `crates/`. This task removed the same stale clause from the claude bullet but left the codex one, so the README now describes the same path in two different ways.
Fix: change the codex bullet to match the claude one: "the next account takes over on a new conversation, and the notice ends `; new conversation, the old one stays on codex@work`." Docs only. The developer already listed this under Out-of-scope. The leader can fold it into this task or into a docs task.

Checked with no defect found:
- Order in `move_on` (switch.rs:636-659). `choose` → `take` → `share_history` links the target first. Then `reachable` reads the target's own history entry (`accounts/<to>/projects`), and only after that does `hang_up` run. `reachable` is read-only. A `None` from `choose` returns before any id work.
- The `None` fallback `was_shared`. For codex, `holds` returns `None`, so the old rule (`s.shared`) still applies and the `codex_*` tests are unaffected. For claude, `None` needs a missing state folder, and in that case `choose` already returned `None`. On this path the target is always the shared link, because `take` refuses `NotShared`. So the stale-copy-after-CLASH note from BUG-ACCSW does not apply here.
- `wait_over` (switch.rs:810). A wait for another account goes through `move_on`, so it uses the same decision. A wait on the session's own account keeps the live run (`here: true`), with no new start and no `--resume`, so it is unaffected.
- Continue prompt: `fresh = p.id.is_none() && !here` (switch.rs:1660). A run whose id was dropped gets nothing typed into it. A resumed run gets the prompt. Test 2 asserts the log shows nothing typed. Test 1 asserts `GOT:<prompt>`.
- Team tabs. A team run uses the account's `CLAUDE_CONFIG_DIR` like a plain run does (team_native_tests.rs:428 `assert_native(..config)`, plugin_installs_tests.rs:868 `l[1].config == b`). Its transcript therefore lands in the same shared history that `reachable` reads. Giving `Env::open_team` a transcript matches real behaviour and does not hide a regression. The team test without an id (`a_team_tab_switching_without_an_id_…`) still covers the new-conversation path. The other switch tests that drive `to_account` (team_native, plugin_installs(_extra)) are on the manual path, which this task did not change.
- Other tests that set an id by hand (ai_switch_tests.rs:479, 616, 1119, 1144, 1414, 1635, 4690) all open through `e.open(.., Some(ID))`, which writes the transcript. None of them depends on a missing transcript.
- Remote places: `start_program` refuses a non-local place (mod.rs:1263), so a local-only `reachable` cannot wrongly turn a remote session into a new one.
- `holds` falls back to scanning the project folders (at most 10 000), so a guess of `s.root` that does not match claude's cwd folder name still finds the transcript.

## Files read
- crates/vr-ide/src/ai/switch.rs — read (diff, plus `on_limit`, `move_on`, `wait_over`, `choose`, `take`, `to_account`, `reachable`, `run`, Ready/`fresh`)
- crates/vr-ide/src/ai_switch_tests.rs — read (the 2 new tests, `Env::open`/`open_team`/`transcript`/`switched(_late)`, the existing auto/team/codex tests that set ids)
- README.md — read ("Switching accounts at a limit" and its codex section)
- Followed callees/contracts: ai/history.rs `holds`/`claude_project`/`entry`; ai/mod.rs `start_program`; team_native_tests.rs:409; plugin_installs_tests.rs:845

## Rule check FU-AUTOSW
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | switch.rs:658: `id.filter(reachable(app,&tool,to,id,&root).unwrap_or(was_shared))`, run after `choose`. Test `a_limit_switch_keeps_the_conversation_the_new_account_can_open` (stale `shared=false`, asserts argv `--base\|--resume\|<ID>\|`) |
| AC-2 | pass | `run` keeps `TermTab::replace`, `root`, `place_of`. Test asserts session count 1, serial, root, `tab.place()`, session id, label `fix@personal` |
| AC-3 | pass | if not reachable, id becomes `None` → `StartMode::New` → one warning with the AC-20 suffix (switch.rs:1486-1489), and `fresh` types nothing. Test asserts no `--resume`/`--continue`/id, a live run, mode New, exactly 1 notice, and the log |
| BASE-3 | pass (by reading) | On ff5be26, `move_on` used `session_id().filter(\|_\| s.shared)`. Test 1 (`shared=false`) gets no id and fails on the `--resume\|<ID>\|` assert. Test 2 (`shared=true`, transcript removed) gets `--resume <ID>` and fails on `!argv.contains("--resume")`. Both pass on c2630c0 through `holds` (real `-proj/<ID>.jsonl` present or absent under the linked `personal/projects`). Not run (D-WS2-41) |
| BASE-13 | pass | `reachable`/`holds` only list names. The test deletes only its own tempdir fixture |
| BASE-16 | pass | reuses `switch::reachable` → `history::holds` as is. No second lookup |
| BASE-20 | pass | README "Switching accounts at a limit": new bullet, stale claude clause removed. The codex line was already stale before this task (minor finding above) |
| USER-13 | pass | carry-over is decided in code from the target's history. Nothing is asked of the model or the user |
| USER-21 | pass | names in code, tests and README: work, personal, fix, `-proj`, claude@work. No other project or host names |

APPROVED
