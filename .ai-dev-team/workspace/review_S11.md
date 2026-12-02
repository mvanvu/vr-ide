# Review S11 — SSH places in the session (code + security)

Verdict: **APPROVED** (no blocker/major; security: SECURE — no finding at or above low)

Scope: `git diff 3d24fe4..a570135` in `.claude/worktrees/s11` (HEAD a570135).

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/session.rs | read |
| crates/vr-ide/src/places.rs | read |
| crates/vr-ide/src/remote/mod.rs | read |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/explorer_tests.rs | read |
| crates/vr-ide/src/reload_tests.rs | read |
| crates/vr-ide/src/session_tests.rs | read |
| crates/vr-ide/tests/remote_guard.rs | read |

Callees followed: `ssh::Target::parse` (ssh/mod.rs:66), `remote_recent::Entry::new` / `folder_ok`, `Workspace::add_checked`, `session::start` / `start_reload` (both `sanitize`), `remote::start` / `Connect::start` (re-parses the target), `Request::from_env` (folders never go into ssh argv), `add_ssh`, `record_recent`.

## Points checked
- Hostile target: `sanitize` runs `SshSection::checked` -> `Entry::new` -> `Target::parse`, which refuses a leading `-` in any part, whitespace, `;`, `$`, quotes, `/`, `%` and non-ASCII. `-oProxyCommand=x` is dropped (test old_remote_section_migrates). On reconnect `Connect::start` parses the target again before any ssh plan. Both `session.toml` and the reload file go through `sanitize`.
- Path traversal: `folder_ok` refuses relative paths, `..`, control and invisible characters. Expanded folders must sit inside a folder (component `starts_with`, so no `..`) and meet the same rules. Folders reach the helper only through the `open_root` RPC, never ssh argv.
- Oversize lists: the file is capped at 1 MiB; at most 8 entries (`take` after the dedupe), at most 32 folders per entry, `MAX_EXPANDED` per entry.
- Duplicate targets: the dedupe runs on the normalized target (`ssh://` stripped), the first entry wins; `restore_places` skips a target the window already has; `offline_place_of` makes a connect fill the existing offline place (one place per target).
- Nothing connects at restore: `restore_places` builds `SshState::Disconnected` and makes no backend call. The section seeds expanded names only. The test checks 0 plans, 0 connects, no tab, no rows under the folder.
- Server paths never leak locally: `snapshot` writes roots, tabs and expanded folders from LOCAL only. `add_checked` compares paths as stored and never stats them. The guard `session_case` counts server-path occurrences equal to the `[[ssh]]` entries.
- Migration: `remote` is `#[serde(skip_serializing)]`, so neither `save` nor `write_reload` can write `[remote]`.
- Missing folders: `open_each` treats only `NotFound`/`NotDir` as missing and creates nothing (the test checks the server dir does not exist). Any other error still ends the open. A new place still needs every folder.
- Decisions D175/D181 kept (`[[ssh]]`, guard test restated); D162 un-ignore done (`grep 'ignore = "S11'` empty per notes).

## Findings
[minor] crates/vr-ide/src/session.rs:1281-1300 (`ssh_sections`) — one refused folder drops the whole place from the session
Scenario: an SSH place has `/srv/app` plus a server folder whose real path holds a character `folder_ok` refuses (a bidi/invisible char, or non-UTF-8). `Entry::new` is all-or-nothing, so `checked` returns `None`. The next start restores no section for that target, and the user sees no notice. The doc comment states this policy, and the old `[remote]` had the same rule.
Fix: before `checked`, drop only the folders `Entry::new` would refuse (call `checked` with the folders that pass, one by one). Leave the entry out only when no folder is left.

[minor] commits 9bc6278 + a570135 — BASE-7: the task is two commits (a documented WIP handover commit, then the finish)
Scenario: the history keeps an "uncompiled" WIP commit on team/s11.
Fix: squash at merge (the leader decides).

## Tests (reviewer run, targeted)
- `cargo test -p vr-ide --lib -- session reload explorer place_audit`: 332 passed, 2 failed, 7 ignored. Both failures are `remote_ai_tests::remote_ai_server_session_reads_no_local_account_state` and `remote_ai_starts_in_session_place` (matched by the `session` filter). The child processes assert `find_in_path("codex") == None` but find `/usr/bin/codex` on this host: a host-dependent test outside the S11 files, listed as known in the notes.
- `cargo test -p vr-ide --test remote_guard -- --exact remote_guard_session_saves_the_server_folder_in_remote remote_guard_session_keeps_the_server_folder_out_of_roots`: 2 passed.

## Rule check S11
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff touches only the 9 S11 files; S10a3 overlap left to the leader (notes) |
| BASE-2 | pass | `[[ssh]]` shape {target, folders, expanded}, ≤ 8, matches plan §2 / D175; `[remote]` read-only |
| BASE-6 | pass | English comments; none describe bug history |
| BASE-7 | fail (minor) | two commits for one task (WIP handover); messages English, imperative, no AI attribution |
| BASE-9 | pass | target/folders validated at the session boundary (`sanitize` → `Entry::new`/`Target::parse`), re-parsed at `Connect::start` |
| BASE-16 | pass | reuses `Entry::new`, `Target::parse`, `add_checked`, `sync_places`, `request_for`/`start`; `place_up` shared with `add_ssh` |
| BASE-20 | pass | removed `RemoteSection` construction/early return; remaining readers (`sanitize`, tests) updated |
| BASE-23 | pass | both entry paths: session start and reload (`start_reload` sanitizes; reload test covers the legacy section); Enter and click both reach `reconnect_place` |
| BASE-32 | pass | D175, D181, D162 kept |
| BASE-35 / USER-13 | pass | restore state, refill target, missing classification, caps and dedupe are all decided in code |
| SEC-S5 | pass | restore disconnected, no spawn: session_tests.rs `ssh_restored_disconnected_no_spawn`, guard `session_case` |
| SEC-S7 | pass | one place per target: sanitize dedupe, `restore_places` skip, `offline_place_of` refill |
| SEC-R9 | pass | server paths only in `[[ssh]]`; guard count assert |
| AC-S5 | pass | `missing_server_folder_shown_missing`: missing shown, never created, kept on save |
| BASE-3/4/5/10/14/15/24/51/54 | n-o | self-attested (developer evidence in notes: 5 red proofs with cmp empty, logs in qa-artifacts/S11) |
