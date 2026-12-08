# Review FU-PKG — code + security (commit dfe0967 on 344dfcd, worktree ws2-fu-pkg)

Tools used: Read, Bash (git show/log, grep, bash -n, ls/ar t on the scratch .deb), Write (this file). No cargo.

## Files read
- scripts/install.sh — read (whole diff + surrounding script)
- crates/vr-remote/src/builds.rs — read (test module diff)
- README.md, docs/remote.md, packaging/get/RELEASING.md — read
- .github/workflows/release.yml — read (comment diff; asset/publish steps checked by grep)
- Context followed: crates/vr-ide/Cargo.toml `[package.metadata.deb]` (assets, depends, recommends), crates/vr-remote/server-release.toml, crates/vr-remote/build.rs (IGNORE_DIST), `git log v0.1.0..HEAD -- crates/vr-server crates/vr-proto`, scratch harness logs + the real v0.1.0 SHA256SUMS/.deb.

## Security assessment (questions in the brief)
- Trust chain: the committed pins (sha256 + size per triple) are checked on the staged copy of every helper before `cargo install` and before anything is copied under `--root`; nothing downloaded is executed (helpers installed 0644). SHA256SUMS without its `.asc` only gates which .deb gets parsed; an attacker able to change it (GitHub release write or TLS break) can at most feed dpkg-deb/tar/xz a crafted archive — parser exposure only, installed bytes still decided by the pins. Acceptable; no finding.
- Tar extraction: `tar -xO -- <fixed member>` to a redirect into the private temp dir; no path or link of the archive's choosing is created. Duplicate members/hardlink entries yield wrong bytes → pin check fails closed. OK.
- Temp dir: `mktemp -d` (0700) under `$TMPDIR`, EXIT trap removes it (also on `die`, SIGINT in bash). Final verification runs on the private copy, so no TOCTOU with dist/. OK.
- Injection: version from Cargo.toml (repo-controlled); the .deb name from SHA256SUMS is constrained (`NF==2`, 64-hex, `index()` prefix not regex, `_amd64.deb$`, no `/`), always quoted. OK.
- Partial failure: every failure path exits before `cargo install`; old helper kept (tests `assert_untouched`). A triple carried nowhere is skipped and its stale helper removed — correct since it would not match the new app.
- Arch: the amd64 .deb carries both helpers and is read with dpkg-deb/ar on any host arch. OK.
- Audit claim: confirmed — crates/vr-ide/Cargo.toml:96-97 package both helpers; release.yml:178 asserts the published assets equal the .deb's; Depends/Recommends in RELEASING.md match Cargo.toml:77,80.
- Tests: the new tests assert downloads, pins and untouched state; they would fail against the old script (it never called curl). The `ar` and `wget` branches are not covered automatically (ar proven manually on the real .deb).

## Findings

[minor / low] scripts/install.sh:158,169 — "HTTPS only (also for redirects)" is false for the wget branch
Scenario: wget's `--https-only` applies only in recursive mode; a non-recursive download follows an https→http redirect. Integrity is still held by the pins (and the .deb by SHA256SUMS), so no unsafe install, but the comment promises a property wget does not give.
Fix: say in the comment that only curl enforces HTTPS on redirects and the pins are what protects the wget path (or reject wget when curl exists — already the order).

[minor] scripts/install.sh:163,165 and 212,224 — empty arrays expanded under `set -u`
Scenario: `"${show[@]}"` with `show=()` (the quiet asset download) and `"${flag[@]}"` for an uncompressed `data.tar` abort with "unbound variable" on bash < 4.4 (RHEL/CentOS 7, Ubuntu 16.04). Fails closed but with a confusing message, on the asset fallback path.
Fix: `${show[@]+"${show[@]}"}` / `${flag[@]+"${flag[@]}"}`.

[minor] README.md:174 — source-install prerequisites omit `dpkg-deb` or `ar` (and `xz` for `tar -J`)
Scenario: on a non-Debian host without dpkg-deb, the default path needs binutils `ar` and xz; README says only "curl or wget". The script dies with a clear message (install.sh `deb_helper`), so only docs accuracy.
Fix: "and `curl` or `wget`, plus `dpkg-deb` or `ar` with `xz` (Debian/Ubuntu have them)".

[minor] scripts/install.sh `auto` case (prebuilt preferred even when zig is present)
Scenario: a maintainer with zig who changes crates/vr-server or crates/vr-proto on master before the version bump now gets the v<version> release helper by default instead of a local build; the app compiled from master then talks to an older helper of the same version. Not reachable today (`git log v0.1.0..HEAD` touches only testkit code there); `--build-helpers` exists. Per the project rule that code decides, the script could detect it.
Fix: when `have_zig` and `git diff --quiet v$version -- crates/vr-server crates/vr-proto` fails (or the tag is missing), build instead of fetching; or print a warning naming `--build-helpers`.

## Rule check FU-PKG
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to install.sh, its tests, docs, a release.yml comment |
| BASE-3 | pass | new tests would fail on the old script (no curl/.deb path); not run (USER-20, batch gate) |
| BASE-4 | pass | `bash -n` ok (rerun here); rustfmt/cargo check in notes |
| BASE-9 | pass | pins checked on the staged copy before install, HTTPS curl, fail closed; wget redirect wording is finding 1 |
| BASE-16 | pass | sha256/manifest awk reused from build-server.sh, curl flags from fetch.rs; capabilities line added |
| BASE-23 | pass | auto (dist / .deb / asset / stop), --build-helpers, --without-helpers each tested |
| BASE-32 | pass | D34 (zig maintainer-only), D229, D-WS2-19/21 honoured |
| USER-4 | pass | writes only under --root and a private temp dir; no sudo |
| USER-20 | pass | one queued cargo check, no tests per task |

APPROVED (4 minor findings, no blocker/major; no critical/high/medium security issue)

FINDINGS 4

## Re-check quick pass 1 (commit bab4629 on dfe0967)

Files read: scripts/install.sh, crates/vr-remote/src/builds.rs (tests), README.md, docs/remote.md — all read. `bash -n scripts/install.sh` → ok.

Earlier findings:
1. wget redirect comment — fixed (install.sh:158-162 now says only curl enforces HTTPS on redirects; the pins guard the wget path).
2. Empty arrays under `set -u` — fixed (`${show[@]+"${show[@]}"}`, `${flag[@]+"${flag[@]}"}`).
3. README prerequisites — fixed (`dpkg-deb` or `ar`, `tar` with `xz`).
4. Prebuilt helper used despite changed sources — fixed in mechanism: `helper_drift` runs `git -C "$repo"`, resolves `refs/tags/v$version^{commit}`, `diff --quiet` (working tree vs tag) with `:(exclude)crates/<c>/{tests,benches,examples}` for both crates; rc 0 → same, 1 → changed, anything else / no git / no checkout / no tag → "may have changed" (treated as changed). Changed + zig → `scripts/build-server.sh`, dist mode, dev hashes (VR_SERVER_IGNORE_DIST stays unset); no zig → warning on stderr, then `fetch_prebuilt` with the full pin check. A build failure (e.g. missing musl target) exits before `cargo install`. No new quoting issue: every expansion quoted; `$version` is repo-controlled. Tests: fake git answers each mode, and `testsonly` returns clean only when both tests/ excludes are passed, so the exclude pathspec is checked; tests assert build vs .deb, `ignore:` vs `ignore:1`, and the warning text. Other install tests run in a temp dir that is not a git checkout, so they take the "may have changed" + no-zig path and still pass (they assert no "no warning" text).

New finding:

[minor] scripts/install.sh `helper_drift` (diff pathspec) — the drift check misses the helper's other workspace dependencies
Scenario: vr-server also links vr-core, vr-fs, vr-search and vr-git (crates/vr-server/Cargo.toml:20-24) and is built from Cargo.lock / the workspace Cargo.toml. A change on master only in, say, crates/vr-fs/src after a release (vr-server/vr-proto untouched) gives `same` → the release helper is installed with no warning, though the app built from master expects the newer fs/search/git behaviour on the server. The README/docs wording "the helper's sources (crates/vr-server, crates/vr-proto)" says the same narrower thing. Not reachable today (master already reports `changed`).
Fix: add `crates/vr-core crates/vr-fs crates/vr-search crates/vr-git Cargo.lock Cargo.toml rust-toolchain.toml` to the pathspec (same tests/benches/examples excludes per crate), and update the README/docs list and the fake git's match string.

## Rule check FU-PKG (re-check)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | 3 new tests; `testsonly` mode proves the exclude pathspec |
| BASE-4 | pass | `bash -n` ok (rerun); rustfmt + cargo check in notes |
| BASE-9 | pass | fail closed on unknown drift, pin check on every prebuilt helper |
| BASE-32 | pass | D-WS2-22 implemented as recorded |

APPROVED (1 minor finding)

FINDINGS 1

## Re-check quick pass 2 (commit 1e8b88f on bab4629)

Files read: scripts/install.sh, crates/vr-remote/src/builds.rs (tests), README.md, docs/remote.md — read. `bash -n scripts/install.sh` → ok. I ran `helper_crates` alone (copied from the script into the scratchpad, read-only) on this worktree: it prints crates/vr-server, vr-proto, vr-core, vr-fs, vr-search, vr-git (rc 0). That matches the manifests: vr-server:20-24, vr-fs/vr-search → vr-core, and vr-git/vr-proto/vr-core use no workspace crate.

Earlier minor (missed workspace dependencies): fixed. The pathspec is now `Cargo.lock Cargo.toml rust-toolchain.toml` plus the derived crates, with the tests/benches/examples excludes for each crate.

Parser safety:
- No eval. Every expansion is quoted.
- Associative-array keys are name/path strings, so no arithmetic evaluation.
- A crate's own `path =` goes through `cd … && pwd -P` and must stay under the repo's `pwd -P`; otherwise rc 1, which gives "may have changed".
- `seen` stops cycles. The queue holds only normalised crate paths or workspace-map values, so it is finite.
- These failures all give "may have changed", which is treated as changed: a missing manifest, a `[...dependencies.name]` table in a crate manifest, an empty set, no git, no tag, or any git exit other than 0/1. A workspace path outside the repo reaches git and errors (rc 128), which also gives "may have changed".
- `[package]` lines such as `version.workspace = true` match the workspace regex but have no map entry, so they are ignored correctly.

Tests: the fake workspace covers `.workspace`, `{ workspace = true }`, a dev-dependency, a relative `../vr-proto` path, an unused vr-ide and an external crate. The fake git modes `fsonly`/`lockonly` and the missing-manifest case prove that the derived pathspec matters, and `helper_drift_diffs_the_crates_derived_from_the_manifests` asserts the exact pathspec and all 12 excludes.

New finding:

[minor] scripts/install.sh `helper_crates` (root map loop) — forms it cannot read in the ROOT Cargo.toml are skipped silently, not failed
Scenario: if a workspace crate were declared in the root as `[workspace.dependencies.vr-x]` with `path = …` below it, or as a multi-line inline table, `ws[vr-x]` stays empty. A crate's `vr-x.workspace = true` then counts as an external dependency, vr-x drops out of the pathspec, and a change there reports `same`: the release helper is installed with no warning. The table-form `grep` guard runs only on crate manifests, never on the root one. Indented dependency keys are skipped the same way. This cannot happen with today's manifests, because every root entry is a one-line `{ path = "…" }`.
Fix: apply the same `grep -qE '^\[([^]]*\.)?dependencies\.'` check to "$repo/Cargo.toml" (return 1 on a match), and return 1 when a line starting with `vr-` (or any `name = {` line without a closing `}`) in `[workspace.dependencies]` is not parsed.

## Rule check FU-PKG (re-check 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | fsonly/lockonly/nomanifest/pathspec tests fail without the derived set |
| BASE-4 | pass | `bash -n` ok (rerun); rustfmt + cargo check in notes |
| BASE-9 | pass | no eval, path stays inside the repo, unknown results treated as changed; pin check unchanged |

APPROVED (1 minor finding)

FINDINGS 1
