# Review RM-VRIDE — round 0 (commit f2a1f675, base d8e820f9)

Tools available: Read, Bash (read-only git/grep), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/cleanup/cat/mod.rs:822-825, crates/vr-ide/src/dialog_tests.rs:1370 + 1378-1381, crates/vr-ide/src/cleanup/cat/docker.rs:2430, crates/vr-ide/src/cleanup/cat/projects_tests.rs:1089, crates/vr-ide/tests/remote_guard.rs:3602 + 3806 — USER-22: the removed AI team feature is still named
Scenario: `git grep '"team'` still finds checks that a retired name is gone (`category_of("team").is_none()`, "team is no category any more"; the palette query "Team:" with `!starts_with("team.")`), "team" used as the tampered or unknown cleanup category (the old team cleanup category, D-NOAI-5), and `D-WS2-49` tags (the decision that removed the `<state>/team` exemption). These are the same kind of thing the diff removed elsewhere (the dialog_tests `team.*`/`ai.*` list, `n == "team"` in vr-config). The brief's grep pattern does not match them, so the notes' "0 hits" claim misses them.
Fix: delete the mod.rs:822-825 assertion. Drop `"Team:"` from the dialog_tests query list and the `team.` assertion (keep the SSH part). Use a neutral unknown value such as `"no_such_category"` at docker.rs:2430 and projects_tests.rs:1089. Remove `D-WS2-49` from both remote_guard comments.

[minor, user's decision, security CWE-552 low] residual tokens on disk: `~/.local/state/vr-ide/accounts`
Scenario: this session lists that folder as a working directory, and its permission rules name `accounts/*/.credentials.json`, so it most likely still exists on this machine. With `vr_core::private` and the legacy clean-up both gone, Go to File, project search, the tree and path completion list and read those token files whenever a root or search covers `~/.local/state` (for example a workspace at `~`). No code writes there any more (`git grep accounts` over crates finds only `accounts.google.com` test URLs), so this is not a blocker.
Fix: the user deletes the folder by hand and revokes those tokens with the provider. USER-22 rules out a code or README fix.

[minor, user's decision] crates/vr-config/src/settings.rs:190-200 — old config keys now warn
Scenario: a settings.toml that still has `ai_*` keys or a `[team]` table shows an unknown-setting warning at every start, and `team.disk_floor_gb` is no longer carried over: the floor falls back to 20 GiB without a word. D-NOAI-15 accepted this.
Fix: the user removes those keys from their own settings.toml (and any `[ai]` keymap table). No code change.

[minor] prose "agent" meaning an AI agent: crates/vr-ide/src/commands/terminal.rs:1816, crates/vr-term/src/terminal.rs:488, crates/vr-server/src/conn.rs:55, crates/vr-core/src/document.rs:196, crates/vr-core/src/watch.rs:633, crates/vr-fs/src/ops.rs:1244
Scenario: the diff rewrote watch.rs:4 from "AI agents" to "other programs", but watch.rs:633 still says "the agent undoing itself". These six comments use "an agent" in the same sense.
Fix: reword them to "another program" / "a tool". I agree with leaving `ssh-agent`/`gpg-agent`, `forward_agent`, the "agent" test-data strings and the `ai` local variables: none of them name an AI tool, and changing about 150 literals would only add churn. I also agree with keeping the root `CLAUDE.md` and `.claude/settings.json`: they are repo tooling that enforces the no-attribution rule, not product content.

Note (predates this diff, not counted): USER-21. crates/vr-ide/src/terminal_tests.rs:1346 and `snapshots/vr_ide__terminal_tests__render_terminal_long_titles_80x24.snap:28` contain the user's real login@hostname. Suggest a follow-up row to replace it with `user@host` and update the snapshot. Not repeated here because `.ai-dev-team/` is tracked.

## Judgements requested by the brief
- Protocol: I agree `RpcError::Reserved` must stay. The tags are positional, so dropping the variant moves `Proto` from 0x12 to 0x11. A PROTO 2 helper's refusal (`Err.Proto 030000000100000002011201`) would then decode as another error, and that is the mismatch path D-NOAI-15 exempts. In golden/server.txt only the label changed (`Err.Reserved 0200000001000000020111`, same bytes), and it matches `error_name`/`errors()` in golden.rs.
- `vr_core::private`: nothing else used it (no `private::`, `Skip`, `is_private` or `protect` left). vr-fs and vr-search still use vr-core for other things. cleanup/ never used it. `window` is a default feature, so clippy covered window_frontend.rs and vr-window.
- Attention: on the base, production code never called `request_attention` or `take_attention` (only tests and the window pass-through did), so removing it changes nothing a user sees. The README bullet was already untrue.
- Removed tests: each guarded a removed feature (the accounts guard, retired keys, AI or team command absence, attention, the helper stubs). None guarded other behaviour. The renamed tests keep their assertions; the vr-server pty environment is an allowlist, so the neutral names test the same thing.
- i18n: the removed keys `upgrade_cleanup.*`, `wserr.private` and `picker.err_private` have no users left; en and vi are symmetric. No `.snap` file changed.

## Files read
Commit f2a1f675: stat and full diff for vr-proto, vr-remote/src, vr-server (src/pty.rs, tests/conn.rs), vr-core lib.rs and watch.rs, vr-fs, vr-search, vr-config/src, vr-term src/tests, vr-window/src/app.rs, vr-ide (app, app_workspace, folder_picker, slash, links, workspace, main, lib, event_loop, dialog, ssh, terminal, frontend, window_frontend(+tests), remote/connect, session, cleanup/cat/docker, cli, i18n/en.toml), and the test diffs (completion, empty_workspace, nested_add, slash, dialog, place_audit, session, reload, remote_guard, alt_exit, attach, marker, app, explorer, terminal, welcome). Context: cleanup/cat/mod.rs:812-830, projects_tests.rs:1080-1095, dialog_tests.rs:1368-1384, vr-remote tests/session.rs:355-400, crates/vr-ide/Cargo.toml features. Notes 04_dev_RM-VRIDE.md; decisions D-NOAI-1..15; qa-artifacts/RM-VRIDE logs (clippy4, check, test-*).

## Rule check RM-VRIDE
| Rule | Result | Evidence |
|---|---|---|
| USER-22 | fail | brief grep clean apart from accepted hits (Vietnamese "ai", `ai` locals, CLAUDE.md); "team" retired-name checks and values plus D-WS2-49 tags left (major finding) |
| USER-21 | pass | added lines name no user project, host or account (`/home/me/...` only); one predating hit noted above |
| USER-20 revised | pass | every cargo run went through run-heavy (logs in qa-artifacts/RM-VRIDE) |
| BASE-11 | pass | notes: no stash, checkout or reset; nothing in the diff suggests one |
| BASE-32 | pass | D-NOAI-14 (stubs and legacy gone), D-NOAI-15 (extras removed, Reserved kept as the mismatch path needs it, provider variable renamed), D-NOAI-7 (PROTO 3 unchanged) followed |
| COST-31 | pass | notes `## Failure cases` with results; the team leftovers were outside the developer's grep, not marked n-a |
| Correctness | pass | no dead reference (clippy4 with -D warnings clean, window is a default feature); no behaviour change outside the removal apart from the accepted config warnings |

Round 0 verdict: CHANGES_REQUESTED

## Round 1 re-check (f2a1f675..76231ec8: 9baa2438 + 76231ec8)

Read only the round's diff (15 files, +16 −24) and the notes' `## Round 1`. I re-ran the greps on HEAD.

- [major] USER-22 team leftovers: **fixed**. The mod.rs `category_of("team")` assertion is gone. dialog_tests drops "Team:" and the `team.` assertion; the SSH assertion stays and still runs over the three remaining queries. docker.rs:2430 and projects_tests.rs:1089 now use `"no_such_category"`, which is still unknown, so the refusal is still tested. remote_guard has no `D-WS2-49` tag left. `git grep '"team|starts_with("team|D-WS2-4[79]'` on HEAD finds only `team.vr-workspace` / a workspace labelled "team" (cli, completion, empty_workspace, nested_add, place, slash, workspace, workspace_ui and welcome tests). That is a user's workspace name, not the feature, so I agree with the developer's judgement of the 42 whole-word hits.
- [minor] "agent" prose: **fixed** at all 6 places, plus vr-term tests/pty.rs:425 and vr-search replace.rs:638. These are comment-only edits, and none weakens an assertion. The remaining hits are ssh-agent prose (commands/terminal.rs:477, remote_terminal_tests.rs:138, vr-remote testkit.rs:76) and the "the agent writes v2" lines in vr-core document.rs tests, which describe the "agent" test-data writer accepted in round 0. I agree with leaving both.
- USER-21 note: **fixed**. terminal_tests.rs:1346 and snapshot line 28 now read `user@host-with-a-longer-name`. That is 28 characters, the same as before, so truncation and layout are unchanged; the snapshot changes only that text. The notes record that `render_long_titles_80x24` passes with no `.snap.new`. A grep of HEAD for the old login or host finds 0 hits outside `.ai-dev-team/`.
- Minors 2 and 3 (token folder, old settings keys): closed. The leader checked that the accounts folder is empty and that no settings.toml exists.
- New issues: none. The round changes comments and test literals only; no production code changed. fmt and clippy with -D warnings: exit 0 (r1-guard.log per the notes). The touched suites (cleanup 214, dialog_tests 27, terminal_tests 86, remote_guard 26) pass.

### Rule check RM-VRIDE (round 1)
| Rule | Result | Evidence |
|---|---|---|
| USER-22 | pass | brief grep on HEAD: only CLAUDE.md, the Vietnamese "ai" sayings and the `ai` index locals; the "team" feature, D-WS2-49 and AI-sense "agent" prose are gone (greps above) |
| USER-21 | pass | old login and host: 0 hits in tracked files outside `.ai-dev-team/`; neutral placeholder of the same length |
| USER-20 revised | pass | round 1 cargo runs through run-heavy (r1-*.log) |
| BASE-11 | pass | no stash, checkout or reset; changes are committed on team/rm-vride |
| BASE-32 | pass | D-NOAI-14/15 still followed; no protocol or code change this round |
| COST-31 | pass | notes `### Failure cases (round 1)` cover narrow-grep misses and snapshot width, each with a result |
| Correctness | pass | no assertion weakened: the SSH palette check stays, the tampered categories are still unknown |

APPROVED
