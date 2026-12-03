# PK3 Release CI + RELEASING.md + README Install section
Worktree: .claude/worktrees/pk3 (branch team/pk3 from master 1cc5cd3). Mode: implement, side be. Not committed (leader commits).

## Progress
- read: vr-telex .github/workflows/{release,test}.yml, packaging/get/RELEASING.md, README Install; PK1/PK2 notes and branch files (tests/deb, tests/get, tests/apt, build-flat-repo.sh, vr-ide-install.sh, postinst, Cargo.toml deb metadata); scripts/{build-server,install}.sh, crates/vr-remote/{build.rs,src/builds.rs,src/fetch.rs}, project profile test commands, remote_guard.rs test names.
- verified action pins (gh api, read-only): checkout v6.1.0 d23441a48e51…, upload-artifact v7.0.2 cf430e030ddb…, download-artifact v8.0.2 9000827ccba6… (same SHAs as vr-telex); zig 0.17.1 x86_64-linux sha256 3581863e…b17a from ziglang.org/download/index.json (local zig is 0.17.1, cargo-zigbuild 0.24.1).
- wrote .github/workflows/test.yml, .github/workflows/release.yml; YAML parses; every run block passes bash -n + shellcheck (qa-artifacts/PK3/check-run-blocks.py).
- wrote README Install (apt route first, from source second) + Features "Install" bullet; packaging/get/RELEASING.md; tests/get/run.sh README self-skip removed.
- integrated tree (master + team/pk1 + team/pk2 + this worktree's files) in qa-artifacts/PK3/tree: tests/get PASS (124 ok), tests/apt PASS (65 ok, release.yml checks now run and pass); 2 mutations red; CI shellcheck list clean.
- capabilities.md line added.

## Files changed (repo-relative)
- .github/workflows/test.yml (new)
- .github/workflows/release.yml (new)
- packaging/get/RELEASING.md (new)
- README.md (Features bullet "Install"; Install section rewritten: "From the latest release" + "From source")
- tests/get/run.sh — see Merge note
- Team files: $TEAM_WS/04_dev_PK3.md, $TEAM_STATE/capabilities.md (one line), $TEAM_WS/qa-artifacts/PK3/{check-run-blocks.py, tree/, runblocks/, *.log, pk2-tests-get-run.sh}

## Merge note (tests/get/run.sh)
team/pk3 branched from master, where tests/get/run.sh does not exist (it is PK2's file). The worktree holds the whole file: PK2's blob bff28cdf (team/pk2:tests/get/run.sh) copied byte for byte, then one Edit. Merging team/pk2 then team/pk3 gives an add/add conflict on this path: take team/pk3's version (`git checkout --theirs tests/get/run.sh` during the pk3 merge). The only difference from team/pk2's file:
```
35d34
< skip() { printf 'skip  %s\n' "$*"; }          (now unused)
113,122  the `if grep -qF 'vr-ide-install.sh' README … else skip … fi` wrapper → the three checks run always:
> # The README's Install section shows these exact lines (each on its own line).
> check "README: install line" readme_has "wget -qO- $OFFICIAL_URL/vr-ide-install.sh | sh"
> check "README: update command" readme_has "vr-ide-update"
> check "README: remove command" readme_has "sudo apt remove vr-ide"
```
Mode 755 like PK2's.

## Workflow jobs
### test.yml (push master, pull_request, workflow_call)
| Job | Runner/timeout | Steps |
|---|---|---|
| lint | ubuntu-24.04, 30 min | apt: gpg gpgv shellcheck wget curl apt-utils; rustup stable + rustfmt,clippy; `cargo fmt --all --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; shellcheck -x of the 11 shell files (packaging/get/{vr-ide-install,embed-key}.sh, packaging/apt/build-flat-repo.sh, packaging/deb/{postinst,postrm}, tests/{get,deb,apt}/run.sh, scripts/{install,build-server,bench-startup}.sh); `bash tests/get/run.sh`; `bash tests/apt/run.sh` |
| test | ubuntu-24.04, 60 min | apt: strace (vr-server conn + vr-ide remote AI tests need it), desktop-file-utils; `cargo test --workspace --locked -- --skip remote_guard_` |
| remote-guard | ubuntu-24.04, 60 min | `cargo test -p vr-ide --test remote_guard --locked` |
Top-level `permissions: contents: read`, each job `contents: read`; concurrency `test-${{ github.workflow }}-${{ github.ref }}` cancel-in-progress (github.workflow is the caller's name under workflow_call, so a release never cancels or waits for a master/PR run). No secrets.

### release.yml (push tags v*)
| Job | Permissions | Steps |
|---|---|---|
| test | contents: read | `uses: ./.github/workflows/test.yml` (no `secrets:` passed) |
| build | contents: read, no secrets, 90 min | checkout (persist-credentials false, fetch-depth 0) → refuse a tag not on master → tag `vX.Y.Z` must equal `[workspace.package] version` (before the long build) → tools: apt (gpg gpgv shellcheck wget curl apt-utils desktop-file-utils xz-utils), rustup stable + musl targets x86_64/aarch64, zig 0.17.1 tarball checked with `sha256sum --strict -c` before unpacking, `cargo install cargo-zigbuild --locked --version 0.24.1`, `cargo install cargo-deb --locked --version 3.8.0` → `scripts/build-server.sh --release` (+ refusal when a committed server-release.toml for this version differs from this build) → `cargo deb -p vr-ide --locked 2>&1 \| tee $RUNNER_TEMP/cargo-deb.log`, exactly one `vr-ide_<tag ver>-1_amd64.deb` → `VR_IDE_DEB_STRICT=1 bash tests/deb/run.sh "$DEB" --build-log …`, `bash tests/get/run.sh`, `bash tests/apt/run.sh "$DEB"` → collect: `dpkg-deb -x` the .deb and `cmp` each dist/release/vr-server-<triple> with the packaged one, copy deb + vr-ide-install.sh + 2 helpers → upload-artifact (7 days) |
| publish | needs [test, build]; environment apt-release; contents: write; concurrency publish-release (no cancel); 15 min | checkout; download-artifact; apt gpg gpgv apt-utils; exactly 4 input files; temp GNUPGHOME (umask 077, trap kills agent and removes it); import secret, unset it; pinned fingerprint 2C30E91F97E5A566BEFF373736C30B9165329B85 from packaging/apt/vr-ide.asc, secret must be that key; SHA256SUMS of the .deb + vr-ide-install.sh only; detached armored signature with passphrase on a pipe (loopback); gpgv with the pinned key alone + `sha256sum --strict -c`; `APT_GPG_KEY=$FPR bash packaging/apt/build-flat-repo.sh`; exactly 11 files. Publish: `files=(… Packages Packages.gz Release InRelease Release.gpg)`; existing release → each of the .deb and both helpers already published must `cmp` equal (else refuse), uploads with InRelease last; new release → `gh release create --verify-tag` |

## CI test scope decision
- Every push to master / PR runs the full suite: all of `cargo test --workspace` (default, `#[ignore]` tests stay ignored) plus the remote_guard sweep, but on three runners side by side. remote_guard (~13 min single-threaded here, up to ~30 min under load per D173; its cases share one process lock) runs alone in `remote-guard`; `test` skips it with `--skip remote_guard_` (all 25 cases in crates/vr-ide/tests/remote_guard.rs are named `remote_guard_*`, no other test contains that string — grep checked). Wall time ≈ the slower of the two jobs instead of their sum; nothing is dropped.
- A release reuses test.yml (workflow_call) on the tagged commit beside the build job; publish needs both. The build job itself runs no cargo test (no duplicate 20+ min), only the package tests on the real .deb.
- No cargo cache action: it would add a third-party action whose SHA I cannot vet here; each job compiles from scratch (follow-up if CI time hurts: a pinned Swatinem/rust-cache).

## Helper decision (build-server.sh --release in CI)
crates/vr-remote/build.rs compiles hashes as Release kind (download allowed) only when dist/ matches a server-release.toml of the crate version; the committed file is empty. CI therefore runs `scripts/build-server.sh --release`: dist/server/ (packaged by cargo deb) and dist/release/vr-server-<triple> (published) are the same build and the binary compiles their hashes as release hashes, so the packaged binary, the packaged helpers and the release assets at releases/download/v<version>/vr-server-<triple> (fetch.rs `release_url`) belong together. dist/release/SHA256SUMS (helpers) is not published: fetch.rs uses no checksum file, and the release SHA256SUMS must list only the .deb + install script (vr-ide-install.sh/tests/get). The rewritten server-release.toml stays in the runner's checkout; RELEASING.md says not to commit one for the version being released (CI refuses one whose hashes differ: zig builds are not byte-reproducible across machines, and a tag checkout compiling other hashes could never download).
Consequence (not new): a from-source install at a tag without zig gets no helper download (the committed manifest is not for that version); README's From source says zig + cargo-zigbuild build the helper.

## Asset list (one release = 11 files)
vr-ide_<ver>-1_amd64.deb, vr-ide-install.sh, SHA256SUMS (the two above), SHA256SUMS.asc, vr-server-x86_64-unknown-linux-musl, vr-server-aarch64-unknown-linux-musl, Packages, Packages.gz, Release, InRelease, Release.gpg.

## Owner steps (RELEASING.md "Release gate", not run: no gh writes)
1. environment apt-release with the owner as reviewer + deployment policy `v*` tags; 2. secrets APT_GPG_PRIVATE_KEY (+ APT_GPG_PASSPHRASE) in that environment only (the shared vr-telex key, D227); 3. tag ruleset `release tags` (admin bypass); 4. gate check with a v0.0.0-gate tag off master; 5. first release (tag v<version> on master, approve publish) — until then README's install command has nothing to download (README says so, and points to From source).

## Commands run (trimmed)
```
$ python3 -I qa-artifacts/PK3/check-run-blocks.py qa-artifacts/PK3/runblocks .github/workflows/release.yml .github/workflows/test.yml
ok   .github/workflows/release.yml build step 1: Refuse a tag that is not on master
… (18 run blocks: release build 1-7, publish 2-4; test lint 1-4, test 1-2, remote-guard 1-2)
failures: 0
$ cd qa-artifacts/PK3/tree && bash tests/get/run.sh            → exit 0
ok    README: install line
ok    README: update command
ok    README: remove command
PASS                                                         (124 ok)
$ bash tests/apt/run.sh                                         → exit 0
ok    release.yml runs packaging/apt/build-flat-repo.sh
ok    release.yml uploads Packages Packages.gz Release InRelease Release.gpg
PASS                                                         (65 ok)
$ shellcheck -x <the 11 files of test.yml's lint step>          → exit 0 (shellcheck 0.9.0)
Mutations (on the scratch tree only, restored with cp + cmp):
  README without the wget line → tests/get: FAIL  README: install line; exit 1   (before PK3 this was a silent skip)
  release.yml files=( … without Packages.gz) → tests/apt: FAIL  release.yml uploads Packages …; exit 1
```
Not run (USER-20: no cargo; no runner): cargo fmt/clippy/test, build-server.sh, cargo deb, tests/deb/run.sh on a real .deb, the workflows themselves. actionlint is not installed (YAML parsed with python yaml; run blocks checked as above).

## First-run risks on GitHub (cannot be proven locally)
- Tests that need a git identity, a display or many PATH programs (remote_guard spies every program on PATH; the runner's PATH is long) may behave differently on the runner; the profile's suite has only run on this machine.
- `concurrency` in a called workflow: if GitHub rejects it, move it under each job.
- Release build time (2 musl helper builds + LTO release vr-ide + cargo installs) estimated 25-45 min; timeout 90.

## Deviations from the plan / brief
- Brief: install zig "as vr-telex does" — vr-telex uses no zig; zig is downloaded from ziglang.org and checked against a pinned sha256 instead.
- Publish also refuses to replace published helpers with different bytes (a published .deb's binary carries their hashes); the brief named the .deb only.
- README From source now leads with scripts/install.sh (brief) and keeps `cargo install --path crates/vr-ide` as "the app alone"; Update/Uninstall of that route adjusted (scripts/install.sh, helpers folder).

## Out-of-scope issues noticed
- README Requirements still lists Rust as a requirement for everyone; with the package it is only needed for the source route (not in this task's README scope).
- PK4 (capabilities.md) changes the helper-mismatch message after an upgrade; README Update says "restart open vr-ide windows" which stays true.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| release/test workflows | ../vr-telex/.github/workflows/{release,test}.yml | ported (same pins, gate, signing, re-run guard), vr-ide build steps added |
| RELEASING.md | ../vr-telex/packaging/get/RELEASING.md | ported, helpers + shared key (D227) + server-release.toml rule added; gh-pages step dropped (vr-ide never had one) |
| README Install | ../vr-telex/README.md Install | ported wording, setup step dropped, vr-ide package contents |
| helper build + release files | scripts/build-server.sh --release | reused as is |
| test running in release | test.yml | reused via workflow_call instead of copying its steps |

## Self-review
- Every `uses:` pinned by full SHA with the version comment; no `@v` tags.
- Secrets: only the publish job names them (environment apt-release); the reusable call passes none; no `set -x`; secret unset after import; passphrase only on a pipe.
- Untrusted input in run blocks: only `github.ref_name` and step outputs, always through `env:` (no `${{ }}` inside shell text).
- The tests/apt regex for the upload line and tests/get README lines both run (and pass) against these files.
- Nothing left running: no server, watcher or background task started (tests/get and tests/apt stop their own loopback servers).

## Security requirements (brief)
| Requirement | Status | Evidence |
|---|---|---|
| actions pinned by full commit SHA | pass | release.yml/test.yml: checkout@d23441a4…, upload-artifact@cf430e03…, download-artifact@9000827c… (verified with `gh api repos/<a>/commits/<tag>`) |
| `permissions:` minimal per job | pass | workflow `contents: read`; lint/test/remote-guard/build `contents: read`; only publish `contents: write` |
| signing secret only in the apt-release environment job | pass | `secrets.` appears only in publish (environment: apt-release); `uses: ./.github/workflows/test.yml` without `secrets:` |
| tag-on-master check | pass | build step "Refuse a tag that is not on master" (merge-base --is-ancestor); publish needs build |
| publish refuses to replace a published .deb with different bytes | pass | publish loop over "$DEB" + both helpers: download, `cmp -s`, `::error::… already publishes a different …` |
| downloaded build tools verified | pass | zig: `sha256sum --strict -c` before tar; cargo-zigbuild/cargo-deb: `--locked --version` exact |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git add/commit/stash/checkout/restore/reset; `git status --short`: ` M README.md`, `?? .github/`, `?? packaging/`, `?? tests/` |
| BASE-16 | pass | `## Reuse`: vr-telex workflows/RELEASING/README ported, build-server.sh --release and test.yml (workflow_call) reused; capabilities.md line added |
| BASE-24 | pass | no merge done, nothing staged; add/add conflict on tests/get/run.sh documented for the leader (Merge note) |
| COST-8 | pass | project files written with Write/Edit; tests/get/run.sh = `cp` of PK2's blob + one Edit (no heredoc); scratch only in qa-artifacts/PK3 |
| COST-13 | pass | throwaway script, tree and logs only under $TEAM_WS/qa-artifacts/PK3/; nothing written to $TEAM_TOOLS |
| USER-20 "Rust builds never run in parallel and never per task" | pass | no cargo command run in round 0 or round 1 (not even the allowed check: no Rust source changed; rust-toolchain.toml pin is for the gate); checks were bash -n, shellcheck, python yaml, tests/get + tests/apt, stub-gh harnesses. Round 1 incident (not a cargo build): see "Toolchain auto-install" below |
n-a: none

## Fix round 1
Worktree now at 57ea6ea (team/apt merged: PK1+PK2 files present). Findings from the opus review:

| # | Finding | Reply | Change |
|---|---|---|---|
| 1 | blocker: test job never builds dist/ and has no sshd | fixed | New composite action `.github/actions/rust-setup/action.yml` (shared by lint, test, remote-guard and release build): toolchain read from rust-toolchain.toml; with `helper-tools: 'true'` the two musl targets, zig 0.17.1 (sha256-pinned) and `cargo install cargo-zigbuild --locked --version 0.24.1`. test job: apt adds `openssh-server` (/usr/sbin/sshd for e2e_sshd), then `scripts/build-server.sh` before `cargo test`. VR_REMOTE_E2E_SKIP is not set anywhere (grep: only in a comment saying so). |
| 2 | major: D229 record the release manifest by code | fixed | build job: copies the rewritten server-release.toml to artifact `server-release` and prints it to `$GITHUB_STEP_SUMMARY`. New job `record-manifest` (needs build+publish, environment apt-release, contents: write, concurrency record-manifest): checks version = tag, exactly 2 `[[build]]` entries, and each published `vr-server-<triple>` asset's sha256 + size equal the manifest; then commits only `crates/vr-remote/server-release.toml` to master via `PUT repos/$GH_REPO/contents/<path>` (message "Release the remote helper for v<version>", the token's bot identity, no attribution). Forward only: same bytes on master → no-op; same version other hashes → refuse; newer version on master (sort -V) → refuse. Guard at release.yml "Build the remote helpers" kept. RELEASING.md step 1 + the new job in step 3 + owner step 4 (master protection bypass for GitHub Actions); README From source explains the download route. |
| 3 | major: re-run over a draft goes green unpublished | fixed | existing-release branch reads `isDraft` first; after the InRelease upload a draft gets `gh release edit "$TAG" --draft=false --latest`; both branches end with: fail unless `isDraft` is false and `repos/$GH_REPO/releases/latest` `.tag_name` = TAG. RELEASING.md step 4 rewritten. |
| 4 | minor: build-server.sh --release hint | fixed | hint now says the release workflow builds, uploads and commits the manifest, "see packaging/get/RELEASING.md", and not to commit/upload by hand; header comment and `--help` line updated; `release_url` (used only by the old hint) removed (grep: no other use). |
| 5 | minor: pin the toolchain | fixed | rust-toolchain.toml `channel = "1.100.1"` (`rustc --version` here: 1.100.1). Workflows never name a toolchain: the action reads the channel from rust-toolchain.toml (fails if it is not an exact version) and exports `RUST_TOOLCHAIN` for `rustup target add`, so the two cannot drift. |

### First-run risks (reviewer's list + mine)
- git identity (blame_column_tests, mon_apply_m7a_tests): read both — blame fixture sets GIT_AUTHOR/COMMITTER_* per call with a private GIT_CONFIG_GLOBAL; m7a writes `[user]` into its private HOME's .gitconfig. Code paths that inherit the real HOME would still fail on a bare runner, so the test job sets `git config --global user.name "vr-ide CI"` / `user.email ci@vr-ide.invalid` (parity with developer machines). Fixed on the CI side.
- No DISPLAY: grep finds no test that needs one (login_helper removes DISPLAY/WAYLAND_DISPLAY itself; ssh_tests compares with its own env). Left as is.
- ziglang.org mirror: fixed — community mirrors (pkg.hexops.org/zig, ziglang.freetls.fastly.net; both answered 200 for the 0.17.1 tarball) first, ziglang.org last, each file checked against the pinned sha256 and deleted on mismatch before the next source.
- cargo-deb 3.8.0 exists (leader: installed locally at $TEAM_TOOLS/bin, 3.8.0).
- NEW (from D229), needs a decision, not fixed (crate test code, no cargo here): `crates/vr-remote/tests/e2e_install.rs` (~line 83) passes only when `manifest_origin()` is `dist/server/manifest.toml`. Once master carries the release manifest of the current version, a `scripts/build-server.sh` build whose bytes equal the released helpers (likely on the same runner image: same toolchain, zig, paths) makes build.rs pick `server-release.toml` as origin (build.rs `released` branch) → `e2e_install_app_carries_the_dist_hashes_and_the_helper_is_static` fails on master until the next version bump. Proposed fix (small, vr-remote test): also accept origin `server-release.toml` when the compiled table equals the dist build (that is exactly the released case). Leader: assign or accept the risk.
- remote-guard job builds no dist/ (remote_guard.rs has no dist/cannot_run use; its helper runs in-process). If the gate shows otherwise, add `helper-tools: 'true'` + `scripts/build-server.sh` there too.
- Toolchain pin consequence: every checkout now uses toolchain `1.100.1` (not `stable`), which needs its own components and the two musl targets once per machine (`rustup target add --toolchain 1.100.1 x86_64-unknown-linux-musl aarch64-unknown-linux-musl`) before `scripts/build-server.sh` works locally; the first build after merge may recompile everything.
- `concurrency` inside the called test.yml, and `gh release view/download` of a draft by tag, are GitHub/gh behaviours I could not run here.

### Toolchain auto-install (incident)
After pinning rust-toolchain.toml I ran `rustup toolchain list` in the worktree to check names; rustup read the pin and auto-installed `1.100.1-x86_64-unknown-linux-gnu` into ~/.rustup ("the missing active toolchain … has been auto-installed"). Not intended (BASE-17); it is the same rustc version as the existing stable. I did not add targets or components. Leader: keep it (the gate needs it anyway) or remove it with `rustup toolchain uninstall 1.100.1`.

### Commands run (round 1, trimmed)
```
$ python3 -I qa-artifacts/PK3/check-run-blocks.py qa-artifacts/PK3/runblocks-r1 .github/workflows/release.yml .github/workflows/test.yml .github/actions/rust-setup/action.yml
… 24 run blocks (release build/publish/record-manifest, test lint/test/remote-guard, action composite 0-1)
failures: 0
YAML: release.yml jobs test(read) build(read) publish(write, apt-release, needs test+build) record-manifest(write, apt-release, needs build+publish); test.yml lint/test/remote-guard (read); `secrets.` only at release.yml:222-223 (publish)
$ bash qa-artifacts/PK3/record-manifest-test.sh qa-artifacts/PK3/runblocks-r1     (stub gh)
ok    check: manifest matches the published helpers / size differs refused / other version refused / missing helper refused
ok    commit: master empty → PUT; older → PUT (message, branch=master, blob sha, content checked); same bytes → no PUT; same version other hashes → refused, no PUT; newer (0.10.0 vs 0.2.0) → refused, no PUT
PASS
$ bash qa-artifacts/PK3/publish-draft-test.sh qa-artifacts/PK3/runblocks-r1      (stub gh)
ok    draft → published as latest after InRelease (edit --draft=false --latest after the InRelease upload)
ok    published and latest → no edit, green
ok    published but another release is latest → red
ok    draft that stays a draft → red
PASS
$ same harness on the round-0 publish step (qa-artifacts/PK3/runblocks)      → FAIL: 4 (red before the fix)
$ bash tests/get/run.sh (worktree)  → PASS, 124 ok;  bash tests/apt/run.sh → PASS, 65 ok
$ shellcheck -x <test.yml lint list incl. scripts/build-server.sh> → exit 0; bash scripts/build-server.sh --help → new --release line
```
Not run: cargo (USER-20), the workflows, build-server.sh builds.

### Out of scope (round 1)
- docs/remote.md "Releasing the helper (maintainers)" (~line 376) still describes the manual commit/tag/`gh release create` flow; it should point to packaging/get/RELEASING.md (not in my file list).

### Files changed in round 1
.github/actions/rust-setup/action.yml (new), .github/workflows/test.yml, .github/workflows/release.yml, packaging/get/RELEASING.md, README.md, scripts/build-server.sh, rust-toolchain.toml; team: capabilities.md (PK3 line), qa-artifacts/PK3/{check-run-blocks.py (composite support), record-manifest-test.sh, publish-draft-test.sh, runblocks-r1/, *-r1.log}.
