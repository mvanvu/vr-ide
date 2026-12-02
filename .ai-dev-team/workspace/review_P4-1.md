# Review P4-1 — plugin source manager (code + security)

Verdict: **CHANGES_REQUESTED** (2 major; the rest minor/low)

Tools used: Read, Bash (git diff/status, grep, sed, du). No tests, builds or audits run (Cargo.lock unchanged, only the rustix `fs` feature was added).

## Findings

[major] crates/vr-ide/src/ai/plugin_src.rs:509-513, 636-650 + crates/vr-git-write/src/plugin.rs:257 — changing `team.plugin_branch` (or `plugin_repo`) after the first clone leaves the plugin broken for good
Scenario: the user clones with the default `master`, then sets `plugin_branch = "dev"` (or points `plugin_repo` at a local checkout with a different history). `src` is a `--single-branch` clone of `master`, so `refs/heads/dev` does not exist: `snapshot_now` → `head()` fails "refs/heads/dev names no commit" → every session gets `NoPlugin`; `plugin_fetch` fetches into `incoming`, then `head_by` fails the same way → `FetchFailed`. With a new URL whose history is unrelated, every fetch reports `Rewritten`. Nothing in code ever recovers; the user has to find and delete `<state>/team/src` by hand (USER-13).
Fix: record the URL and branch `src` follows (e.g. `refs/vr-ide/source` note or a vr-ide-owned file under the src lock). When the config differs, clone afresh into a temp dir and rename it over `src` (old `src` moved aside; snapshots stay, pinned commits are still re-exported from the old clone or kept). Or, for a missing local branch only: accept `incoming` as the first head once its snapshot is verified (`plugin_advance` from "absent"). Add a test that changes the branch and the URL after the first clone.

[major] crates/vr-ide/src/ai/plugin_src.rs:328-334, 517 — AC-T2 is not met as written: the fetch runs only when a session asks for a snapshot, so the first tab after a quiet spell always uses the stale commit
Scenario: vr-ide starts in the morning with yesterday's snapshot; upstream got a commit overnight. Tab 1 (or Start Team) kicks the fetch and starts on the old commit; only tab 2 gets the new one. Likewise after 2 h idle: "the next Claude tab opened ≥ 5 min later uses the new commit" fails. The test `fetch_fast_forwards_for_the_next_session_after_five_minutes` asserts that the tab at 300 s gets the old commit. M9 (never wait when a snapshot exists) is compatible with AC-T2 only if the fetch happens ahead of the tab.
Fix: add a public `prefetch()` (= `kick_if_due`) that P4-2a calls at vr-ide start and from a timer every `FETCH_EVERY`. Then `current_snapshot` still never waits and the next tab gets the new commit. Adjust the test: kick by timer at 300 s, the next tab gets `second`.

[minor / security low] crates/vr-ide/src/ai/plugin_src.rs:1061-1098, crates/vr-git-write/src/plugin.rs:347-366 — byte comparison with `cat-file --batch` output is weaker than an oid check
`cat-file --batch` does not re-hash the object it returns (no `check_object_signature` on that path), so a corrupted or replaced loose object or pack entry in `src` produces a snapshot that "verifies" against the wrong bytes. A same-uid attacker can also rewrite the ref, so this is defense in depth, not a hole. It still differs from the plan's "verified against ls-tree blob oids" (M7).
Fix (no new crate): after writing (and on each check), pipe the snapshot file paths to one `git hash-object --no-filters --stdin-paths` (`GIT_ALLOW_PROTOCOL=none`) and compare each oid with the ls-tree oid; or run `git fsck --connectivity-only`-free `cat-file --batch-check` plus a hash of the returned bytes through `hash-object --stdin`.

[security low] crates/vr-git-write/src/cmd.rs:196-210 — the clone's own repo config is still read on fetch
Only global and system config are neutralized. `src/config` (0700, same uid) can carry `url.<x>.insteadOf`, `http.proxy`, `http.sslVerify=false`, `http.extraHeader`, `include.path`. Writing it into `src/config` sends the next fetch to another https host or turns TLS checks off. The test `the_clone_does_not_follow_a_local_config_redirect` covers only `remote.origin.url`. Same-uid only, hence low.
Fix: before each fetch (under `src.lock`), read `git config --local --list -z` and refuse (notice and keep the last good snapshot) when any key falls outside an allowlist (`core.repositoryformatversion`, `core.filemode`, `core.bare`, `remote.origin.*`); add a test with a local `insteadOf`.

[minor / security low] crates/vr-ide/src/ai/plugin_src.rs:383-397 — `snapshot_for` exports any commit in the object store, including refused ones
After a refused rewrite or a refused symlink commit, `refs/vr-ide/incoming` keeps that commit, so `has_commit` is true. A run record (P4-2a) that pins such a commit, through tampering or a bug, gets it exported and used. That bypasses the ff-only acceptance.
Fix: also require `merge-base --is-ancestor <commit> refs/heads/<branch>` (accepted history only).

[minor] crates/vr-ide/src/ai/plugin_src.rs:19-21, 324-334 — `current_snapshot` blocks but is documented only as "never waits for the network"
Each call runs `ls-tree` and `cat-file` (up to 30 s), reads every snapshot file, and can wait up to 2 s (`LOCK_WAIT`) on the spawn lock while a cleanup runs. Called on the UI thread from P4-2a, that freezes the window (AC-T3 "nothing blocks the UI").
Fix: state "call off the UI thread" on `current_snapshot` and `snapshot_for` as on `wait_first`, and make P4-2a's brief carry it.

[minor] crates/vr-config/src/settings.rs:162-199 — BASE-16: `valid_plugin_repo` / `valid_plugin_branch` are second copies of `PluginUrl::new` / `MainBranch::new` without a parity test
They already differ: `//srv/x` is refused by vr-config but accepted by `PluginUrl`. The existing `install_dir` pair has `remote_setting_tests` to keep both copies in step.
Fix: add the same kind of vr-ide test that runs one list of URLs and branches through both functions.

[minor] crates/vr-ide/src/ai/plugin_src.rs:460-466 — `cat-file --batch` output is limited by `Options::max_output` (16 MiB)
Once the plugin's files pass 16 MiB in total, every export fails with "output over …", so no snapshot at all. Not reachable today (1.3 MB, 69 files).
Fix: set a larger `max_output` for `blobs`, or read in batches.

## Judgements asked for
- Byte comparison vs oid check: not equivalent (see the finding above). It is weaker when the object store itself is damaged; equal against tampering with the snapshot files only.
- `pub(crate)` team.rs helpers: fine. They stay inside the crate, and the test seam is `cfg(test)`. P4-2b must keep them (noted by the developer).
- `place_audit_tests.rs` exemption for `ai/plugin_src.rs`: justified. Local state dir only, fd-based, same reason as `ai/team.rs`; SSH sessions get no `--plugin-dir` (P4-2a, AC-T11).
- Per-process fetch throttle: acceptable. `src.lock` serializes, so N vr-ide processes make at most N fetches per 5 min, and a busy lock gives no notice. Optional: persist the last attempt (mtime of `src.lock`) to make it global.
- Redirects: git follows an initial https→https redirect from the configured host (`http.followRedirects=initial`). That host controls the content anyway, and turning it off would break renamed GitHub repos, so it is not a finding.

## Rule check P4-1
| Rule | Result | Evidence |
|---|---|---|
| AC-T1 (P4-1 part) | pass | first clone → `<state>/team/snap/<commit>` 0500/0400/0500, test `first_clone_exports_a_read_only_verified_snapshot` |
| AC-T2 (P4-1 part) | fail | lazy fetch, first tab after a quiet spell gets the stale commit (major #2) |
| AC-T3 | pass (API) | offline/timeout/rewritten → good snapshot + deduped notice; `wait_first` ≤ timeout; UI-thread note → minor |
| AC-T4 | pass | tamper/extra/mode → moved aside + re-export; symlink refused not moved; foreign owner of state/team/snap/src refused, foreign-owned file inside a snapshot moved aside (as P1 team.rs:431) |
| SEC configured URL only (https / absolute path) | pass | `PluginUrl::new` plugin.rs:34-67, URL on every command line, `GIT_ALLOW_PROTOCOL` per call |
| SEC user/system config, insteadOf, helpers, hooks neutralized | pass (repo-local config gap = low finding) | cmd.rs:196-210, `PLUGIN_CONFIG`, outer `GIT_*` dropped, test `global_insteadof_and_credential_helper_are_ignored` |
| SEC other verbs keep `protocol.allow=never` | pass | `Runner::git` cmd.rs:174 `GIT_ALLOW_PROTOCOL=none`; `git_plugin` used only from plugin.rs |
| SEC ff-only, last good kept | pass (snapshot_for bypass = low) | plugin.rs:262 ancestor check, `incoming` ref only |
| SEC branch moves only after snapshot verified | pass | plugin_src.rs:675-687, `update-ref new old` plugin.rs:290-305 |
| SEC read-only modes + per-file verify | pass (strength: see finding) | plugin_src.rs:949-1098, 1164-1183 |
| SEC symlink any level / foreign owner refused | pass | `existing`/`verify_dir` return `Unsafe` on symlink; `check_root` on team/snap/src |
| SEC cleanup keeps live `--plugin-dir` + keep list, under spawn lock | pass | plugin_src.rs:1242-1295; incomplete scan removes nothing; `Snapshot.lock` held until spawn |
| SEC no UI-thread blocking API | pass with minor | doc gap on `current_snapshot` |
| USER-13 | fail | branch/URL change needs manual deletion of `src` (major #1) |
| BASE-16 | pass with minor | reuse of team.rs/cmd.rs good; vr-config duplicate rules without parity test |
| BASE-3/4/25 | pass | notes carry RED/GREEN and guard output |

## Files read
- crates/vr-config/defaults/settings.toml — read
- crates/vr-config/src/lib.rs — read
- crates/vr-config/src/settings.rs — read (diff + load path)
- crates/vr-git-write/Cargo.toml — read
- crates/vr-git-write/src/cmd.rs — read (diff + env/spawn)
- crates/vr-git-write/src/lib.rs — read
- crates/vr-git-write/src/plugin.rs — read
- crates/vr-git-write/tests/plugin.rs — read (key tests)
- crates/vr-ide/src/ai/mod.rs — read
- crates/vr-ide/src/ai/team.rs — read (diff + lock/cleanup/classify callers)
- crates/vr-ide/src/ai/plugin_src.rs — read
- crates/vr-ide/src/ai/plugin_src_tests.rs — read (fixture + AC tests)
- crates/vr-ide/src/place_audit_tests.rs — read

## Re-check round 1

Verdict: **CHANGES_REQUESTED** (1 major, introduced by fix #1; the other 7 findings are fixed)

Scope: round-1 code in crates/vr-git-write/src/plugin.rs, crates/vr-git-write/tests/plugin.rs, crates/vr-ide/src/ai/plugin_src.rs and crates/vr-ide/src/ai/plugin_src_tests.rs (untracked, so I read the new versions in full where they changed), plus the `## Fix round 1` notes. I ran no tests.

### Earlier findings
| # | Status | Evidence |
|---|---|---|
| 1 branch/URL change | fixed (the fix opens new finding R1-1) | `SOURCE_FILE` record + `follows()` plugin.rs:131-160; `OtherSource` → `clone_fresh` plugin_src.rs:671, 693-738; tests :716, :753 |
| 2 AC-T2 | fixed (P4-1 part) | `prefetch()` plugin_src.rs:372-374; test :271-300 (timer at 300 s, next session gets `second`). P4-2a must call it at start and on a timer |
| 3 re-hash | fixed | `hash_files` (hash-object --no-filters --stdin-paths) plugin.rs:205-240; `id_mismatch` on existing (:944) and before the rename (:1341-1352); symlinks are refused by `existing`/`verify_dir` before hash-object reads by path; test :801 |
| 4 repo-local config | fixed | `local_config_extra` (`--no-includes`, allowlist) plugin.rs:167-189; `plugin_fetch` refuses, plugin_src clones afresh; tests plugin.rs:345, plugin_src :879 |
| 5 snapshot_for | fixed | `on_branch` plugin.rs:193-201, plugin_src.rs:429-434; test :778 |
| 6 UI-thread docs | fixed | plugin_src.rs:357-359, 371, 379, 428 |
| 7 parity | fixed | PluginUrl path rule plugin.rs:75-88; test plugin_src :906 |
| 8 output cap | fixed (see R1-3) | `--batch-check` sizes plugin.rs:500-549; test plugin.rs:377 |

### Swap crash safety
- `renameat2(RENAME_EXCHANGE)` (plugin_src.rs:755): `src` always names a complete clone. A crash before the old tree is removed leaves `.tmp-<pid>-next-*`, which team.rs cleanup removes once that pid is dead.
- Fallback with two renames (:757-772): a crash in between leaves no `src`, so the next call sees `NoSource` and clones again; the aside folder is a dead-pid `.tmp-` folder and gets removed. If the second rename fails, the old clone is put back.
- Readers do not take `src.lock`. A git read that spans the swap fails once (NoPlugin for that session). It can never produce a bad snapshot, because every snapshot is now hash-checked against its ls-tree oids.
- Verdict: safe.
- Dependency for P4-2b: removing the leftover `.tmp-*` clone folders in `<state>/team` depends on the P1 cleanup in team.rs (`classify` → `Tmp`). P4-2b, which removes the hash-copy code, must keep that pass or move it into `plugin_src::cleanup_with`.

### New findings
[major] crates/vr-ide/src/ai/plugin_src.rs:429-434 with :693-738 — R1-1: after a re-clone for a URL change, a running team run's pinned snapshot is refused even though it still exists on disk (AC-T2, second half)
Scenario: a team run is pinned to c1 from `https://github.com/mvanvu/ai-dev-team`. The user, who develops the plugin, sets `plugin_repo = "/home/me/ai-dev-team"` (or a branch with another history) during the run. The next prefetch runs `clone_fresh` and replaces `src`, and c1 is no longer in the object store. The next worker of the run calls `snapshot_for(c1)`: `on_branch` → `commit_here` false → `Err("not on the accepted ai-dev-team history")`, although `snap/c1` is still there and intact. It cannot be verified either, because its tree is gone. The worker starts without its plugin, or the spawn fails (P4-2a). The branch-change test only checks that `snap/c1` still exists as a folder (plugin_src_tests.rs:736); it never calls `snapshot_for(c1)`.
Fix: in `clone_fresh`, before the swap, fetch the old clone's branch tip into the new clone as `refs/vr-ide/kept/<oid>`. Use `git fetch --no-tags <old src path> <oid>:refs/vr-ide/kept/<oid>` through `git_plugin` with protocol `file` (the old tip was accepted history). Make `on_branch` accept ancestors of the branch or of any `refs/vr-ide/kept/*`. `cleanup_with` can drop a kept ref once no keep-list pin is its ancestor. Add a test: pin c1, change the URL, then `snapshot_for(c1)` gives a verified snapshot.

[minor] crates/vr-ide/src/ai/plugin_src.rs:933-950 — R1-2: an existing, correct snapshot is compared with the clone's bytes before its hash is checked, so a damaged clone moves a good snapshot aside
Scenario: a damaged object in `src` makes `existing()` report a content mismatch, and a snapshot that sessions are using right now is renamed aside. `install` then fails with `Damaged`, so running sessions lose their plugin files until the re-clone exports it again. Rare (needs disk damage).
Fix: judge an existing snapshot by `id_mismatch` (bytes on disk against the ls-tree oids) plus the mode/owner/file-set walk, and read the blob bytes only when (re)installing.

[minor / security low] crates/vr-git-write/src/plugin.rs:543-544 — R1-3: the `cat-file --batch` cap is now set by the remote's content with no upper bound
Scenario: the configured host serves a commit with multi-GB blobs. `blobs` raises `max_output` to their total and holds them all in memory; vr-ide's memory use spikes or it is killed by the OOM killer, on every export. Before this round the 16 MiB cap refused it.
Fix: a hard ceiling (e.g. 256 MiB total, or a per-file size limit) that refuses the commit with `CommitRefused`.

[minor] the stated limits
- (a) Two vr-ide processes with different settings take turns re-cloning, a full download each time, throttled per process. Acceptable: both read the same user settings file, so they differ only until one reloads.
- (b) A future git that writes a key missing from `LOCAL_CONFIG_ALLOWED` at clone time makes every due fetch re-clone: a full download every 5 min for good, with only a log line. Not reachable with git 2.43 (this machine). Cheap fix that removes the limit: store the clone-time key list (or a hash of `config`) in `vr-ide-source`, and refuse only keys added after the clone.
- (c) Not stated by the developer: while `damaged` is set, `last_attempt` is cleared on each `Damaged` export (:897-900), so every snapshot request triggers a full re-clone with no throttle. A fault that keeps writing bad bytes (bad disk) would then re-download on every tab. Keep at least `fetch_every` between damage-driven re-clones.

### Rule check P4-1 (changed rows)
| Rule | Result | Evidence |
|---|---|---|
| AC-T2 (P4-1 part) | fail | first half fixed (`prefetch`, test :271); pinned snapshot refused after a re-clone with another history (R1-1) |
| USER-13 | pass | branch/URL change, foreign local config and damaged objects are recovered by code; tests :716, :753, :801, :879 |
| SEC repo-local config | pass | allowlist + re-clone (finding 4) |
| SEC verify against oids | pass | `hash_files` vs ls-tree (finding 3) |
| SEC snapshot_for accepted history only | pass | `on_branch` (finding 5) |
| SEC no UI-thread blocking API | pass | docs + `prefetch` never blocks |
| BASE-16 | pass | parity test :906; team.rs helpers reused |
| BASE-3/4/25 | pass | round-1 RED (E0599 ×14, 5 failing) → GREEN 2327 passed; fmt + clippy clean, in the notes |

### Files read (round 1)
- crates/vr-git-write/src/plugin.rs — read (new/changed parts: constants, PluginUrl, SOURCE_FILE/follows, local_config_extra, on_branch, hash_files, clone_into, plugin_fetch, blobs)
- crates/vr-git-write/tests/plugin.rs — read (test list)
- crates/vr-ide/src/ai/plugin_src.rs — read (public API, repo_with, kick/refresh, clone_fresh, put_in_place, fetch, export/export_checked, id_mismatch, install)
- crates/vr-ide/src/ai/plugin_src_tests.rs — read (test list, AC-T2 test, branch-change test)

## Re-check round 2

Verdict: **APPROVED**

Scope: round-2 code in crates/vr-git-write/src/plugin.rs (record/keys, `on_branch`, `kept`, `keep_from`, `release_unpinned`, `blobs` ceiling, `clone_into`), crates/vr-ide/src/ai/plugin_src.rs (`release_kept`, `refresh`/`clone_fresh` with `Keep`, `export`/`export_checked`, `Node`, `verify_dir`, `write_dir`) and the new test names; notes `## Fix round 2`. I ran no tests.

| Item | Status | Evidence |
|---|---|---|
| R1-1 pinned commit after a source change | fixed | `clone_fresh(Keep::OldTips)` → `keep_from(old)` into `refs/vr-ide/kept/<oid>` before the swap (plugin_src.rs:739-756); `on_branch` accepts ancestors of kept tips (plugin.rs:226-241); `release_kept` / `release_unpinned` (plugin_src.rs:456, plugin.rs:316); test `a_pinned_commit_stays_usable_after_a_url_change` :981 |
| R1-2 good snapshot moved aside by a damaged clone | fixed | an existing snapshot is judged by shape (`Node::of(&tree, None)`; `check_bytes` only runs with bytes, :1275) plus `id_mismatch`; blobs are read only to install (:996-1003); `write_dir` refuses a node with no bytes (:1433); test :802 |
| R1-3 unbounded cap | fixed | `blobs(oids, max_total)` refuses before any body is read when the sizes from `--batch-check` total more than `MAX_BYTES` (256 MiB) (plugin.rs:686-690) → `CommitRefused`, last good snapshot kept; test :1017 |
| (b) clone-time config keys | fixed | `clone_into` records `local_keys()` after the clone (plugin.rs:441-450); `local_config_extra` accepts the allowlist plus the recorded keys; `follows` compares only the first two lines. The remote cannot write local config during a clone, so the recorded keys come from git itself |
| (c) damage-driven re-clone throttle | fixed | `export` only sets `damaged`, `last_attempt` is no longer cleared (plugin_src.rs:936-942); the re-clone waits for the next due download; mutation-tested in the notes (:872) |

### Can `keep_from` bring foreign or refused commits into the accepted set?
Not through any path vr-ide itself creates:
- Only the old clone's `refs/heads/*` and `refs/vr-ide/kept/*` are copied (plugin.rs:284). `refs/vr-ide/incoming` is not copied, so commits refused for a rewritten history, a symlink or the size limit stay outside.
- In the old clone, `refs/heads/<branch>` moves only through `plugin_advance` after a verified export, and `plugin_fetch` refuses to run when the clone has foreign config. Content redirected by a foreign config therefore never reached a branch.
- A foreign config in a clone that still follows the settings → `Keep::Nothing` (plugin_src.rs:686).
- A folder git does not read as a bare clone → `PluginRepo::open(old)` fails, so nothing is kept (:740-746).
- Damaged objects cannot be copied: the receiving index-pack re-hashes every object, so the fetch fails and the keep fails (it is logged).
- A ref that moves between listing and fetch gets a `kept/<oid>` name that does not match its object, and `kept()` ignores it (plugin.rs:248).
- Ref names are filtered to plain characters. The transport is `file` only, with an absolute path and user config ignored.
- Upload-pack in the old clone reads that repo's local config, but none of the keys that could run commands (`uploadpack.packObjectsHook`, hooks, fsmonitor) are honoured from repo config, or they are forced off.
- Residual risk, same uid only: a process of this user that writes extra `refs/heads/*` plus objects into `src` can get them kept on the next source change. A same-uid process can already rewrite `src` and the run records, so this is not a new hole (consistent with the earlier threat judgement).

### Notes (no finding)
- P4-2a must call `release_kept(pins)` with the pins of every run record, not only the active ones. Otherwise a pinned commit leaves the accepted history. The developer has already listed this for P4-2a's brief.
- A failed keep (old clone damaged or an IO error) is only logged. A run pinned to an old commit then gets a `snapshot_for` error when it spawns its next worker, and P4-2a must turn that into a notice.
- Still open for P4-2b: the `.tmp-*-next-*` / `.tmp-*-old-*` clone leftovers depend on the team.rs cleanup pass.
- The notes report one failing test, `team_cleanup_at_start_runs_on_its_own_thread` (team_tests.rs:1296), outside this round's files. A single rerun passed. It is the CLOEXEC fork race already known from round 0; qc should judge whether more parallel git children now make it flaky.

### Rule check P4-1 (changed rows)
| Rule | Result | Evidence |
|---|---|---|
| AC-T2 (P4-1 part) | pass | `prefetch` (round 1) + pinned commit usable after a source change (test :981) |
| SEC ff-only / accepted history only | pass | `on_branch` = branch or kept tips; `incoming` never copied |
| SEC size limit | pass | 256 MiB ceiling before reading |
| USER-13 | pass | source change, damage and foreign config are all recovered by code; re-clone throttled |
| BASE-3/4/25 | pass | RED on round-1 code (2) + mutations (4) → GREEN; fmt + clippy clean in the notes |
