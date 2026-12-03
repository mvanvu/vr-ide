# PK5 Consequences of D229 (release manifest recorded on master)

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/pk5 (branch team/pk5 from team/pk3)

## Progress
- read: e2e_install.rs (~83), build.rs choose (~120-180: dist builds equal to a same-version server-release.toml compile with origin `server-release.toml`), tests/common/mod.rs, docs/remote.md ~376, packaging/get/RELEASING.md, .github/workflows/release.yml (record-manifest).
- code: e2e_install.rs accepts origin `server-release.toml` only when it equals the dist manifest; docs/remote.md "Releasing the helper" rewritten; rustfmt on e2e_install.rs only (clean).
- addition (leader): audited every path from tests to `fetch_helper` (see ## fetch_helper audit); rust-toolchain.toml targets left out (see there).
- check: queued `cargo check --workspace --all-targets` through run-heavy.sh: exit 0.

## Files changed
- crates/vr-remote/tests/e2e_install.rs
- docs/remote.md

## Changes
1. `e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static`:
   - new `manifest_builds(path)`: parses the `[[build]]` entries (triple, sha256, size) of a manifest in the layout scripts/build-server.sh writes, sorted by triple; panics on a missing field or bad hex.
   - origin `dist/server/manifest.toml`: as before.
   - origin `server-release.toml` (D229: master holds the current version's release manifest and the dist build reproduces the released bytes, so build.rs picks it, build.rs ~136-150): accepted only after `assert_eq!(release, dist)` — crates/vr-remote/server-release.toml names exactly the builds of dist/server/manifest.toml.
   - any other origin: `cannot_run` as before (fails unless VR_REMOTE_E2E_SKIP=1).
   - then, for both accepted origins: the whole compiled table equals the dist manifest; every dist manifest entry equals the sha256/size of dist/server/<triple>/vr-server on disk; the local triple's compiled entry equals the built helper (the old assert, kept); `build-server.sh --check-binary` (kept).
2. docs/remote.md "Releasing the helper (maintainers)": the manual flow (build-server.sh --release, commit, gh release create) replaced by a pointer to packaging/get/RELEASING.md and the release workflow: tag; `build` runs `--release`; `publish` uploads `vr-server-<triple>` assets (no checksum file); `record-manifest` checks the manifest against the published assets and commits only server-release.toml to master (D229). Notes that a local build equal to the recorded release compiles with origin server-release.toml.

## Why the test still proves the match (oracle not loosened)
The oracle is "the compiled table is exactly the helpers being installed". Before, it checked only the local triple against the built file under the dist origin. Now, under either accepted origin, it checks the full compiled table == dist manifest == the files on disk (both triples), plus the local triple against `b`. The release origin is accepted only when the release manifest equals the dist manifest, so the compiled hashes are proven equal to the installed bytes in that case too. Any other origin still fails.

## fetch_helper audit (leader addition)
`fetch::fetch_helper` (crates/vr-remote/src/fetch.rs:109) is called only from `builds::helper_for` (builds.rs:123, via `lookup`). `grep -rn "fetch_helper\|helper_for(" crates`:
- crates/vr-remote/src/builds.rs:106/123 (definition), crates/vr-remote/src/supervisor.rs:196 (`SshConnector` with `locate: None`, i.e. `SshConnector::new`), crates/vr-remote/src/ssh/install.rs:75 (`install::connect`), crates/vr-remote/tests/fetch.rs:439 (direct call, below).
- `SshConnector::new` / `install::connect` are used only by `SshBackend` (crates/vr-ide/src/remote/connect.rs:138,150).

Tests per area:
- vr-remote integration tests (install.rs, e2e_install.rs, e2e_sshd.rs, e2e_drop.rs, reconnect.rs, common/mod.rs): all call `connect_with(.., &locate, ..)` or `SshConnector::with_builds(.., Box::new(self.locate()))` with their own locate closure (common/mod.rs:277,301,316; install.rs:189,211; e2e_sshd.rs:235,243; reconnect.rs:1194,1211,1224). `helper_for` is never called; their HelperOptions also have `download: false` (common:269, install:167, reconnect:1186, e2e_sshd:224).
- tests/fetch.rs:434 `fetch_helper_downloads_only_builds_of_the_release_table`: calls `fetch_helper` with a fixture build whose sha256 is of the fixture bytes, never in `compiled_builds()`, so it returns `NoHelperBuild` before curl under a Release table too (fetch.rs:115-118). All other fetch tests use `fetch_with` with the local fake.
- vr-remote unit tests in builds.rs drive `lookup` with a fake downloader (builds.rs ~568); none calls `helper_for`.
- vr-ide unit tests that connect (remote_connect_tests.rs:269, session_tests.rs:1110, explorer_tests.rs:2169, remote_connect_wiring_tests via `world`/`app_with`) replace `app.remote_ui.backend` with `remote_connect_tests::Fake`; `SshBackend` is referenced only in remote/mod.rs:75 (default) and remote/connect.rs.
- vr-ide tests/remote_guard.rs keeps the default `SshBackend`, and its slash sweep can run `/remote 1` (`place_table` `("remote", Any)`). It cannot reach `helper_for`: `PATH` is replaced by a spy (remote_guard.rs:559) whose `ssh` and `curl` log and `exit 1` (spy script ~525), so `SshBackend::plan`'s `ssh -G` fails, the master check fails and `connect` (probe, then `Step::Locating` at install.rs:378) is never reached; even then the probe runs before locate and the spy `curl` would only exit 1.
- In debug test builds `helper_for` tries the workspace dist/server/<triple> first; in the D229 case (release == dist) that candidate matches, so no download would start anyway.
Conclusion: no test reaches `fetch_helper` with the compiled Release table in a way that downloads; nothing to move to `fetch_with`.

rust-toolchain.toml `targets`: not added. The CI action's `sed` on `channel = "..."` would still work, but with `targets` listed rustup downloads both musl std libraries on the first cargo call for every job and every machine (test, clippy, check jobs that never build helpers; offline machines fail there), and whether rustup adds them to an already-installed toolchain could not be verified without installing (BASE-17). Left for the leader to decide; the action already adds them where `helper-tools: 'true'`.

## Commands run
```
rustfmt --edition 2024 crates/vr-remote/tests/e2e_install.rs ; rustfmt --edition 2024 --check crates/vr-remote/tests/e2e_install.rs  -> rc=0
CARGO_TARGET_DIR=.../qa-artifacts/gate1/target $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets
   Compiling vr-remote v0.1.0 (.../worktrees/pk5/crates/vr-remote)
    Checking vr-ide v0.1.0 (.../worktrees/pk5/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 49.47s   [exit 0]
```
No cargo test (USER-20).

## Tests for the gate
- `e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static` (changed): proves compiled table == dist manifest == dist files for both triples, under origin dist or a server-release.toml equal to the dist manifest; any other origin fails.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| manifest parser | build.rs (build-dependency `toml`, not a dev-dependency), common/mod.rs | small line parser in e2e_install.rs; no new dependency |
| dist path, sha, cannot_run | tests/common/mod.rs | reused `dist_dir`, `sha`, `cannot_run` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged or committed; `git status --short` shows only ` M` for the two files |
| BASE-24 | n-a | no merge conflict resolved |
| BASE-16 | pass | ## Reuse table |
| COST-8 | pass | edits with Edit/Write only; no heredoc or sed -i |
| USER-20 "Rust builds never run in parallel and never per task … (amended) each task may run ONE queued compile check" | pass | one queued `cargo check --workspace --all-targets` via run-heavy.sh, exit 0; no cargo test |
