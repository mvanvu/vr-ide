# FU-PKG — bundle every runtime dependency with the official package and the source install

Worktree: .claude/worktrees/ws2-fu-pkg (base master 344dfcd, changes unstaged, no commit). Side: packaging / scripts (+ the Rust test module that drives scripts/install.sh). Started 2026-12-08 ~11:55, done 2026-12-08 12:08 (`date`).

## Progress
- step 1: worktree present; read install.sh, build-server.sh, build.rs, release.yml, deb metadata (crates/vr-ide/Cargo.toml), packaging/get/vr-ide-install.sh, README Install, RELEASING.md, docs/remote.md; ldd on target/release/vr-ide and ~/.cargo/bin/vr-ide; grep of every program the app starts.
- step 2: rewrote scripts/install.sh (prebuilt pinned helpers by default, --build-helpers / --without-helpers, fail closed); bash -n ok; shell harness of 8 scenarios ok.
- step 3: replaced/extended the scripts/install.sh tests in crates/vr-remote/src/builds.rs (10 tests, 7 new); rustfmt on that file only.
- step 4: README Install, docs/remote.md, packaging/get/RELEASING.md (package contents + Depends table), release.yml header comment updated.
- step 5: one queued `run-heavy.sh cargo check --workspace --all-targets`: exit 0.
- step 6: final harness rerun on the final script; capabilities.md line added; notes + compliance.

## Audit — runtime dependencies (before → after)

`ldd target/release/vr-ide` (and `~/.cargo/bin/vr-ide`, same result):
```
linux-vdso.so.1
libgcc_s.so.1 => /usr/lib/x86_64-linux-gnu/libgcc_s.so.1
libm.so.6 => /usr/lib/x86_64-linux-gnu/libm.so.6
libc.so.6 => /usr/lib/x86_64-linux-gnu/libc.so.6
/lib64/ld-linux-x86-64.so.2
```
No dist/server here and no ~/.cargo/share/vr-ide/server (the current source install of this machine has no helper beside it).

| Dependency | Kind | Official .deb before | .deb after | scripts/install.sh before | scripts/install.sh after | Where |
|---|---|---|---|---|---|---|
| libc6, libm, libgcc-s1 | linked base libs | Depends ($auto) | unchanged | system | system | crates/vr-ide/Cargo.toml `depends = "$auto, …"` |
| libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0 | dlopened window libs (winit, softbuffer) | Depends | unchanged (base desktop libs) | system | system | Cargo.toml deb `depends`; tests/deb/run.sh checks them |
| vr-server x86_64-unknown-linux-musl | remote helper | bundled /usr/share/vr-ide/server/<triple>/vr-server | unchanged | built only with zig; else none (app downloaded on first connect) | bundled: prebuilt release asset, sha256+size checked against server-release.toml pins, installed to <root>/share/vr-ide/server | scripts/install.sh `fetch_prebuilt` |
| vr-server aarch64-unknown-linux-musl | remote helper | bundled | unchanged | same as above | same as above | same |
| tree-sitter grammars (php, js, ts, html, css, scss, dart, go, python, rust, json, yaml, toml, md, xml, …) | compiled C, statically linked | inside the binary | unchanged | inside the binary | unchanged | crates/vr-syntax/Cargo.toml default features |
| app icon + .desktop entry | asset | bundled /usr/share/icons, /usr/share/applications | unchanged | `vr-ide --install-desktop` writes them | unchanged | Cargo.toml deb assets |
| apt source + release key, vr-ide-update | packaging | bundled | unchanged | n/a | n/a | packaging/deb, packaging/get |
| README + docs | docs | bundled /usr/share/doc/vr-ide | unchanged | in the checkout | unchanged | deb assets |
| fonts (DejaVu Sans Mono preferred; any monospace via fontconfig) | system fonts | Recommends fonts-dejavu-core | unchanged (any desktop has a monospace font; crates/vr-window/src/font.rs falls back through 9 candidates) | system | system | Cargo.toml deb `recommends` |
| git | program (Git panel) | Recommends | unchanged | user's | user's | deb `recommends` |
| ssh (openssh-client) | program (SSH sessions / workspaces) | Recommends | unchanged | user's | user's | deb `recommends` |
| xdg-open (xdg-utils) | program (links, agent login) | Recommends | unchanged | user's | user's | deb `recommends`; crates/vr-ide/src/ai/login.rs OPENER |
| curl | program (in-app helper download fallback only) | not needed (helpers bundled) | unchanged | needed at first connect | needed at install time only (curl or wget); app needs none since helpers are beside it | scripts/install.sh `download` |
| update-desktop-database, gh, python3, claude/codex CLIs | optional programs of optional features (desktop db refresh, team PR monitor, cleanup tool detection, AI tabs) | not declared | unchanged (user tools, not vr-ide's own runtime) | user's | user's | desktop.rs, orch/mon_pr.rs, orch/mon_apply.rs, ui/welcome_accounts.rs |
| zig, cargo-zigbuild, musl targets | build tools for the helper | never on users (CI only) | unchanged | required for a helper (else none) | not needed; only with --build-helpers or no published helpers + zig present (D34 kept) | scripts/build-server.sh |
| gpgv, sha256sum, base64, dpkg-deb, sudo, apt, wget/curl | install-time tools of vr-ide-install.sh | checked by the script | unchanged | n/a | sha256sum or shasum, curl or wget | packaging/get/vr-ide-install.sh |

Conclusion: the official package already carried every runtime piece vr-ide needs (both helpers, grammars in the binary, assets); Depends hold only base-system libs. No change to the .deb contents or its Depends was needed; the package docs now list them (packaging/get/RELEASING.md table, README package paragraph). The gap was the source install: without zig it shipped no helper. That is fixed.

## Decisions
- D-FU-PKG-1: scripts/install.sh default = prebuilt release helpers of the checkout's version, trust anchor = committed `crates/vr-remote/server-release.toml` (sha256 + size per triple), the same values build.rs compiles into the app (no new unpinned fetch; release SHA256SUMS does not list helpers, so the committed pins are the checksum). Download URL = the app's own `RELEASE_BASE` (crates/vr-remote/src/fetch.rs). curl flags mirror fetch.rs (`--disable`, https-only incl. redirects, TLS 1.2+, `--max-filesize <pin size>`, `--max-time 300`); wget fallback `--no-config --https-only --max-redirect=5`.
- D-FU-PKG-2: helpers are fetched and verified BEFORE `cargo install`, so a failed download or mismatch installs nothing and keeps the earlier helper (fail closed, clear message naming the file, the measured and the pinned value).
- D-FU-PKG-3: a dist/ copy that already matches the pin is used without a download (offline maintainers); a dist/ that does not match is ignored per file.
- D-FU-PKG-4: prebuilt mode exports `VR_SERVER_IGNORE_DIST=1` so the app compiles the release hashes, never dev hashes of a stale dist/.
- D-FU-PKG-5 (behaviour change): a checkout whose version has no published helpers (server-release.toml for another version) no longer installs the app alone silently; it uses a dist/ that passes `build-server.sh --check`, else builds when zig + cargo-zigbuild are present (maintainer), else stops with exit 1 and names the choices (release package, `--build-helpers`, `--without-helpers`). Pins of an older version are never used for a newer app (protocol may differ).
- D-FU-PKG-6: `--build-helpers` (maintainers, needs zig) and `--without-helpers` (old app-alone behaviour) are explicit flags, mutually exclusive (usage error, exit 2).
- D34 kept: zig/cargo-zigbuild are named only in the maintainer paths.

## Needs the user
- Nothing to republish for the package: the .deb contents did not change. The new install.sh works for v0.1.0 today only if the v0.1.0 release with both `vr-server-<triple>` assets is published (master's server-release.toml pins 0.1.0, which record-manifest commits only after publish). Not checked over the network in this task.
- Behaviour change D-FU-PKG-5: a from-source install of an unreleased version (after a version bump, before its release) now stops instead of installing the app alone; `--without-helpers` restores the old result. Confirm this default.
- The changes reach users who install from source with the next `git pull`; the release notes text in release.yml is unchanged.

## Files changed (repo-relative)
- scripts/install.sh — rewritten helper step (prebuilt pinned download, verify, flags, fail closed)
- crates/vr-remote/src/builds.rs — test module: `pins`, `FakeRepo` fake curl / `serve` / `install_with` / `assert_untouched`; tests (lines 1568–1710):
  `install_without_zig_uses_a_matching_dist` (kept, + no curl), `install_without_zig_installs_the_pinned_prebuilt_helpers` (new), `install_reuses_dist_helpers_that_match_the_pins_and_downloads_the_rest` (replaces `install_without_zig_ignores_a_stale_dist_and_says_a_download_follows`), `install_refuses_a_downloaded_helper_whose_checksum_differs` (new), `install_refuses_a_downloaded_helper_of_another_size` (new), `install_stops_when_a_download_fails` (new), `install_refuses_incomplete_pins` (new), `install_without_published_helpers_stops_and_names_the_choices` (replaces `install_without_zig_or_dist_or_release_says_no_helper`), `install_without_helpers_installs_the_app_alone` (new), `install_build_helpers_needs_zig_and_says_so` (new)
- README.md — Install: package paragraph (what is bundled, Depends/Recommends), From source (no zig, prebuilt pinned helpers, options)
- docs/remote.md — "Where vr-ide gets the helper", "Building it"
- packaging/get/RELEASING.md — install.sh uses the release helpers; package contents + Depends/Recommends table; record-manifest consequence
- .github/workflows/release.yml — header comment only
- team: .ai-dev-team/capabilities.md (one line)

## Commands and output
`bash -n scripts/install.sh` → `syntax-ok`. shellcheck: not installed on this machine (not-run; CI `test.yml` Format-and-lint runs `shellcheck -x … scripts/install.sh`).

`rustfmt --check --edition 2024 crates/vr-remote/src/builds.rs` (after `rustfmt` on that file only) → `fmt-ok`.

`run-heavy.sh cargo check --workspace --all-targets` (worktree, tail):
```
    Checking vr-ide v0.1.0 (/home/vu-dev/DEV/vr-ide/.claude/worktrees/ws2-fu-pkg/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 49.31s
[exited with code 0]
```
(Only the last 25 lines were kept; vr-remote's lib-test target compiled earlier in the same run, exit 0.)

Rust tests: not run per USER-20 (batch gate runs `cargo test`; related set = `cargo test -p vr-remote --lib builds::tests::install_` and `builds::tests::build_server_`).

Shell harness (same fake repo / fake cargo / fake curl as the Rust tests), `<scratchpad>/FU-PKG-dev/run.sh`, final script at base 344dfcd + diff, log `<scratchpad>/FU-PKG-dev/harness.log`, trimmed:
```
===== prebuilt   exit=0  curl x86 + arm, then args:install … ignore:1; share: x86 helper / arm helper!
===== badsha     install: helper x86_64-unknown-linux-musl does not match crates/vr-remote/server-release.toml (sha256 2b1c…, pinned 5915…); refusing it, nothing was installed  exit=1; no cargo; share: old helper
===== nodl       install: download of https://github.com/mvanvu/vr-ide/releases/download/v0.1.0/vr-server-x86_64-unknown-linux-musl failed (…); nothing was installed. …  exit=1; share: old helper
===== old        install: v0.1.0 has no published remote helpers (… records "0.0.9") … Choose one: … --build-helpers … --without-helpers  exit=1; no cargo
===== without    removed the old helper …; no helper installed and v0.1.0 has no published one …  exit=0; ignore:1
===== build      install: --build-helpers needs zig and cargo-zigbuild on PATH (maintainers): …  exit=1; no cargo
===== stale      curl x86 only; "dist/server/aarch64-…/vr-server matches the v0.1.0 release"; exit=0; ignore:1; share: x86 helper / arm helper!
===== distonly   "no published helpers for v0.1.0: using the helpers already in dist/"; exit=0; ignore: (empty); share from dist
```
No `vr-ide-helpers.*` temp folder left in any scenario.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| manifest parser for `[[build]]` entries | scripts/build-server.sh `manifest_entries`, release.yml record-manifest | reused the same awk (copied: build-server.sh is not a library and install.sh must not need its build path) |
| download flags | crates/vr-remote/src/fetch.rs `curl_argv` | reused the same flag set in shell |
| sha256 helper | scripts/build-server.sh `sha256_of` | reused (copied, same fallback to shasum) |
| install.sh test harness | crates/vr-remote/src/builds.rs `FakeRepo` | extended (fake curl, `serve`, `pins`, `install_with`, `assert_untouched`) |
| capabilities.md | searched "install", "helper" | nothing listed; line added |

## Self-review
code-review-checklist over the diff: correctness (8 harness paths), fail-closed paths leave the earlier install untouched and the temp folder removed (EXIT trap), HTTPS-only + pinned size/sha256, no sudo, no write outside --root and the temp folder, pins validated (both triples once, 64 hex, positive size), flags exclusive, `set -e` traps around `[ -f ] && …` and command substitutions checked. No finding open.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: scripts/install.sh, builds.rs test module, README Install, docs/remote.md, RELEASING.md, release.yml comment only |
| BASE-3 | pass | not seen red first (tests not run per USER-20); verified instead by the shell harness on the same fakes (8 scenarios above); the 3 old tests whose expectation changed were rewritten |
| BASE-4 | pass | bash -n, rustfmt --check, cargo check output above |
| BASE-5 | pass | cargo check through run-heavy.sh; nothing left running |
| BASE-6 | pass | English code/comments/docs; comments explain why |
| BASE-7 | pass | no commit; git status shows unstaged changes only |
| BASE-9 | pass | pinned sha256+size, HTTPS-only, fail closed, no sudo, refuses root (scripts/install.sh) |
| BASE-10 | pass | only the one allowed cargo check; related tests named for the gate |
| BASE-11 | pass | no stash/checkout/reset in the worktree |
| BASE-12 | pass | wrote only in the worktree, $TEAM_WS notes, capabilities.md, scratchpad |
| BASE-14 | pass | cargo check ran as a background task; turn ended until its notification |
| BASE-15 | pass | stopped nothing; no kill |
| BASE-16 | pass | ## Reuse table; capabilities.md line added |
| BASE-17 | pass | nothing installed (shellcheck missing → not-run, reported) |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes created at step 1, progress lines per step |
| BASE-23 | pass | entry paths: default auto (prebuilt / dist / maintainer build / stop), --build-helpers, --without-helpers — each has a test and a harness run |
| BASE-24 | pass | no git add/commit/stash |
| BASE-25 | pass | guard parts: `rustfmt --check` on the changed Rust file (cargo fmt/clippy deferred to the batch gate by USER-20); shell lint `bash -n`; shellcheck not-run (absent) |
| BASE-32 | pass | D34 kept (zig only in maintainer paths); D229 record-manifest flow unchanged |
| BASE-34 | pass | the COST-8 guard denial of a python heredoc edit: used Edit instead (equivalent allowed route for file edits, not the same effect via another wrapper) |
| BASE-35 | pass | USER-4 / USER-20 rows below |
| BASE-38 | pass | rustfmt ran on crates/vr-remote/src/builds.rs only |
| BASE-46 | pass | harness rerun after the last install.sh edit (wget line) |
| BASE-48 | pass | ldd output quoted; no claim about the real machine's install state beyond it |
| BASE-49 | pass | install.sh / build-server.sh learned from source; `run-heavy.sh --help` was run once by mistake: it only printed `nice` help (no action) |
| BASE-54 | pass | scratch in `<scratchpad>/FU-PKG-dev/` only (harness, log) |
| COST-1 | pass | cargo check via run-heavy.sh |
| COST-2 | pass | developer checks only |
| COST-3 | pass | no polling |
| COST-8 | pass | batched reads; one Write per new file |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set named: builds::tests::install_* and build_server_* (they read scripts/install.sh / build-server.sh) |
| COST-16 | pass | cargo output tailed to 25 lines |
| COST-31 | pass | ## Self-review |
| COST-37 | pass | shared target dir of the worktree, one check |
| COST-38 | pass | batch mode: one queued cargo check, no tests |
| COST-39 | pass | harness processes all exited; fake curl/cargo are one-shot |
| USER-4 "vr-ide stays self-contained — never change other applications or system settings … vr-ide adapts instead" | pass | install.sh writes only under --root and its own temp folder; nothing installed on this machine, no sudo |
| USER-20 "Rust builds never run in parallel and never per task … each task may run ONE queued compile check (cargo check --workspace --all-targets through run-heavy …); no other cargo command per task" | pass | exactly one run-heavy cargo check; no cargo test/clippy/fmt (rustfmt binary on one file only) |

n-a: BASE-2 (no API contract) · BASE-8 (no new dependency) · BASE-13 (no untracked file deleted, no shared env) · BASE-20 (nothing removed but two test functions replaced in place; searched their names: only builds.rs) · BASE-21 (no secrets) · BASE-22 (no new env var/config key; flags follow the script's `--root` style) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (own code) · BASE-29 (no browser) · BASE-31 (no container) · BASE-33 (no other system state; release publication noted under Needs the user) · BASE-36 (no app scope change) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-41 (no sign-in) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-44 (no client flow on fakes) · BASE-45 (no AC in the brief) · BASE-47 (no computed value) · BASE-50 (developer, not verifier) · BASE-51 (no temporary experiment on a project file) · BASE-52 (no closing decision) · BASE-53 (no stored value with reset) · BASE-55 (no screen)
n-a: COST-4 (no suite) · COST-5 (no browser/server) · COST-6 (no UI sweep) · COST-7 (no API/DOM read) · COST-11 (no e2e) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-13 (throwaway harness in the session scratch folder per BASE-54, no $TEAM_WS probe needed) · COST-15, COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no long run) · COST-25 (no load) · COST-26 (no screens) · COST-28 (no flake) · COST-30 (reviewer rule)

## Fix round 1 (2026-12-08 12:10–12:16)

Leader finding: the v0.1.0 release publishes no `vr-server-<triple>` assets (only the .deb, vr-ide-install.sh, SHA256SUMS(.asc) and the apt files), so the round-0 default would stop for every user.

### 1. Where the pinned helpers really are
Downloaded into `<scratchpad>/FU-PKG-dev/rel/` (read only, nothing installed):
```
SHA256SUMS: 1eea68b4…a5c1  vr-ide_0.1.0-1_amd64.deb ; 22d22140…d88b  vr-ide-install.sh
sha256sum vr-ide_0.1.0-1_amd64.deb → 1eea68b477e48a2654f9bd1ebde50cb236af38106dc978ed3dade746de76a5c1 (matches)
dpkg-deb -c → ./usr/share/vr-ide/server/aarch64-unknown-linux-musl/vr-server 3716528
              ./usr/share/vr-ide/server/x86_64-unknown-linux-musl/vr-server  4176440
dpkg-deb -x, sha256 + size:
  x86_64  90bc561a3071d6355ca3ff582aedb531712f7b0bfa88751445f3dbc6b80c8397 4176440  = pin
  aarch64 682d2c46bfc3e023a5e415e8f38fdec6d38c287614b07bc014f950a32e050c01 3716528  = pin
ar p … data.tar.xz | tar -xJO ./usr/share/vr-ide/server/aarch64-unknown-linux-musl/vr-server | sha256sum → 682d2c46… (= pin)
```
The amd64 .deb carries both helpers (aarch64 included: helpers are for the remote server's arch, not this machine's), and both equal the committed pins.

### 2. Change
`scripts/install.sh` `fetch_prebuilt`, per triple: dist/ copy matching the pin → used; else (once) download `releases/download/v<ver>/SHA256SUMS` (cap 64 KiB), pick the single `vr-ide_<ver>-*_amd64.deb` line (plain name; more than one → stop), download it (cap 256 MiB), check its sha256 against SHA256SUMS (mismatch → stop), then read `./usr/share/vr-ide/server/<triple>/vr-server` to stdout (`dpkg-deb --fsys-tarfile | tar -xO`, else `ar p data.tar.{xz,gz,zst} | tar -xO`) — tar creates no file or link of the archive's choosing. Not in the .deb → separate asset `vr-server-<triple>` (quiet). Not there either → warning, that triple skipped (an x86_64 user is never blocked by a missing aarch64), its old helper removed; no triple at all → stop. Every helper still checked against the pins (size + sha256) → any mismatch stops before `cargo install`. SHA256SUMS download failure or .deb download failure → stop (network / not published). D-WS2-21 kept (unreleased version stops with the choices). `--without-helpers` message no longer promises an in-app download (v0.1.0 has no assets for it).
Trust: the committed pins remain the anchor for what gets installed; the SHA256SUMS check on the .deb catches a wrong or corrupt download before it is parsed (SHA256SUMS signature not checked here: the pins already decide).

### 3. Real end-to-end run against the published v0.1.0 release (real curl, real dpkg-deb, fake cargo), `<scratchpad>/FU-PKG-dev/e2e`:
```
install: downloading https://github.com/mvanvu/vr-ide/releases/download/v0.1.0/SHA256SUMS
install: downloading https://github.com/mvanvu/vr-ide/releases/download/v0.1.0/vr-ide_0.1.0-1_amd64.deb (the helpers are read out of it)
install: helper x86_64-unknown-linux-musl read from vr-ide_0.1.0-1_amd64.deb
install: helper x86_64-unknown-linux-musl verified (sha256 90bc561a…8397, 4176440 bytes)
install: helper aarch64-unknown-linux-musl read from vr-ide_0.1.0-1_amd64.deb
install: helper aarch64-unknown-linux-musl verified (sha256 682d2c46…c50c01, 3716528 bytes)
install: vr-ide installed to W/prefix/bin/vr-ide
exit=0   cargo log: args:install --locked --path W/crates/vr-ide --root W/prefix ignore:1
installed: 682d2c46… aarch64, 90bc561a… x86_64 ; no vr-ide-helpers.* temp folder left
```

### 4. Shell harness (fake curl/cargo/dpkg-deb), 14 scenarios, log `<scratchpad>/FU-PKG-dev/harness-r1.log`:
deb ok (both read from .deb) · debbad (x86 sha256 ≠ pin → exit 1, old helper kept) · debsum (.deb ≠ SHA256SUMS → exit 1) · debx86 (aarch64 nowhere → warning, x86 installed, exit 0) · debx86arm (aarch64 from asset) · debnone (no helper at all → exit 1) · prebuilt (no .deb in SHA256SUMS → assets) · badsha (asset sha ≠ pin → exit 1) · nodl (SHA256SUMS download fails → exit 1) · stale (dist arm reused, x86 fetched) · distonly · old (0.0.9 pins → stop with choices) · without · build (no zig → exit 1). All as expected; no temp folder left.

### 5. Tests (crates/vr-remote/src/builds.rs) — not run (USER-20; batch gate)
FakeRepo: fake curl now serves any `v0.1.0/<asset>`; fake `dpkg-deb --fsys-tarfile` (the fake .deb is a plain tar built with `tar -cf … ./usr`); `serve_deb(helpers, sums_ok)`, `serve_deb_both`. Tests: `install_without_zig_takes_the_pinned_helpers_out_of_the_release_deb` (new), `install_falls_back_to_separate_helper_assets_without_a_deb` (new), `install_takes_a_helper_the_deb_lacks_from_its_asset` (new), `install_skips_with_a_warning_a_triple_the_release_carries_nowhere` (new), `install_stops_when_the_release_carries_no_helper_at_all` (new), `install_refuses_a_deb_that_does_not_match_sha256sums` (new), `install_reuses_dist_helpers_that_match_the_pins_and_fetches_the_rest` (renamed/updated), `install_refuses_a_helper_whose_checksum_differs` (.deb and asset cases), `install_refuses_a_helper_of_another_size` (.deb), `install_stops_when_a_download_fails`, plus unchanged `install_without_zig_uses_a_matching_dist`, `install_refuses_incomplete_pins`, `install_without_published_helpers_stops_and_names_the_choices`, `install_without_helpers_installs_the_app_alone`, `install_build_helpers_needs_zig_and_says_so`. Related set for the gate: `cargo test -p vr-remote --lib builds::tests::install_`. The `ar` branch is not reachable in the Rust tests (real dpkg-deb in /usr/bin); proven by the manual `ar p | tar -xJO` run above on the real .deb.

### 6. Docs
README (From source: helpers read out of the release .deb, fallbacks; `--without-helpers` no longer promises a download), docs/remote.md (Building it), packaging/get/RELEASING.md (install.sh procedure; v0.1.0 has helpers only inside its .deb).

### Checks
`bash -n scripts/install.sh` → ok · `rustfmt --check --edition 2024 crates/vr-remote/src/builds.rs` → ok (rustfmt on that file only) · shellcheck not installed (not-run).

### Needs the user
- v0.1.0's in-app fallback download (`fetch.rs`, used by an app installed with `--without-helpers` or `cargo install`) cannot work: the release has no `vr-server-<triple>` assets. The package and the default install.sh are not affected. Uploading the two helpers to v0.1.0 (the bytes in the .deb) or the next release (release.yml already publishes them) fixes it — a user decision, not done here.

`run-heavy.sh cargo check --workspace --all-targets` (round 1, full log `<scratchpad>/FU-PKG-dev/check-r1.log`):
```
    Checking vr-remote v0.1.0 (…/ws2-fu-pkg/crates/vr-remote)
    Checking vr-ide v0.1.0 (…/ws2-fu-pkg/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.49s
```
exit 0, no warning. Compliance table above unchanged for this round (same rules; BASE-46: harness and real e2e ran after the last install.sh edit). Nothing left running.

## Quick pass 1 (2026-12-08 12:16–12:20, on top of dfe0967, uncommitted)

Review review_FU-PKG.md: APPROVED with 4 minors; all four fixed.

1. install.sh `download` comment: curl forces HTTPS for every redirect (`--proto-redir =https`); wget cannot refuse a redirect to http (`--https-only` covers recursive downloads only) and has no size cap, so with wget the size + sha256 pin check is the guard. Comment rewritten; wget flags unchanged.
2. Empty arrays under `set -u` (bash < 4.4): `${show[@]+"${show[@]}"}` (curl) and `${flag[@]+"${flag[@]}"}` (`ar` + `tar` path).
3. README "From source" requirements: `curl` or `wget`, `dpkg-deb` or `ar` (binutils), `tar` with `xz`.
4. `auto` branch decides by code: new `helper_drift` → `same` / `changed` / `may have changed` (no git, not a checkout, no `refs/tags/v<version>`, or `git diff` error), from `git -C <repo> diff --quiet v<version> -- crates/vr-server crates/vr-proto` (working tree included). Pinned release + drift ≠ same + zig and cargo-zigbuild → `scripts/build-server.sh` (dist mode, dev hashes, no download). Without zig → warning ("the release helper may be older than this app … scripts/install.sh --build-helpers"), release helpers installed. drift = same → release helpers, no warning. README options + docs/remote.md updated.
   Note for the leader: on today's master `git diff --quiet v0.1.0 -- crates/vr-server crates/vr-proto` exits 1 (src/conn.rs, dispatch.rs, pty.rs, tests/pty.rs changed since v0.1.0), so every from-source install of master now prints that warning (or builds, with zig) until the next release. A tarball (non-git) install always warns ("may have changed").

Tests (builds.rs, not run — USER-20): `FakeRepo::maintainer(git_mode, zig)` (fake git answering rev-parse / tag verify / diff; fake zig + cargo-zigbuild; fake build-server.sh writing "built <triple>" helpers), `put_exec`. New: `install_builds_the_helpers_when_their_sources_changed_since_the_tag` (changed and notag), `install_uses_the_release_helpers_when_their_sources_match_the_tag`, `install_without_zig_warns_when_the_helper_sources_changed`.

Harness (same fakes) with `<scratchpad>/FU-PKG-dev/maint.sh`, scenario `deb`:
```
git=changed zig=1 → "…changed since v0.1.0: building the helpers…"; build-server: ; no curl; ignore: ; share "built x86_64-unknown-linux-musl"; exit=0
git=notag  zig=1 → "…may have changed since v0.1.0: building…"; same as above; exit=0
git=same   zig=1 → helpers read from the .deb; no build; ignore:1; no warning; exit=0
git=changed zig=no → "install: warning: … changed since v0.1.0, so the release helper may be older than this app … --build-helpers"; .deb helpers; ignore:1; exit=0
git=same   zig=no → .deb helpers, no warning; exit=0
debx86arm / prebuilt (quiet asset download, the emptied array) → exit=0 ; debsum → exit=1
```
Checks: `bash -n scripts/install.sh` → ok · `rustfmt --check --edition 2024 crates/vr-remote/src/builds.rs` → fmt-ok · `run-heavy.sh cargo check --workspace --all-targets` → `Checking vr-remote … Checking vr-ide … Finished dev … in 5.12s`, exit 0, no warning (log `<scratchpad>/FU-PKG-dev/check-qp1.log`) · shellcheck not installed (not-run). Compliance table unchanged (same rules). Nothing left running.

### Quick pass 1, addendum (D-WS2-22, 2026-12-08 ~12:23)
- `helper_drift` now diffs `crates/vr-server crates/vr-proto` with `:(exclude)crates/<c>/tests`, `:(exclude)crates/<c>/benches`, `:(exclude)crates/<c>/examples` for both crates; src/ still counts in full.
- Real repo: `git diff --stat v0.1.0 -- crates/vr-server crates/vr-proto <excludes>` → src/conn.rs, src/dispatch.rs, src/pty.rs (tests/pty.rs gone from the list), so today's master still builds/warns (accepted by D-WS2-22).
- Test: fake git mode `testsonly` (a diff is clean only when both `:(exclude)crates/vr-server/tests` and `:(exclude)crates/vr-proto/tests` are passed); `install_uses_the_release_helpers_when_their_sources_match_the_tag` now loops over `same` and `testsonly` (release helpers, no build, no warning).
- Harness: git=testsonly zig=1 → helpers read from the .deb, no build-server, exit=0; git=changed zig=1 → build, exit=0; git=same zig=no → .deb helpers, exit=0.
- README options + docs/remote.md mention the excluded folders.
- Checks: `bash -n scripts/install.sh` → ok; `rustfmt --check --edition 2024 crates/vr-remote/src/builds.rs` → fmt-ok; no second cargo check (per leader: rely on the gate).

## Quick pass 2 (2026-12-08 ~12:30, on top of dfe0967, uncommitted)

Re-check minor: `helper_drift` missed vr-server's other workspace deps and the workspace files.
- New `helper_crates` in scripts/install.sh: walks vr-server's dependencies transitively from the Cargo.toml files (no cargo/jq needed): `name.workspace = true` / `name = { workspace = true, … }` resolved through the root's `name = { path = "…" }` entries, and a crate's own `name = { path = "…" }` (resolved with `pwd -P`, must stay inside the repo). All dependency kinds count (errs on the large side). A missing manifest, a `[dependencies.name]` table form or a path outside the repo → derivation fails → "may have changed".
- `helper_drift` diffs `Cargo.lock Cargo.toml rust-toolchain.toml <derived crates>` with `:(exclude)<crate>/{tests,benches,examples}` per crate (D-WS2-22 kept). Messages now say "the helper sources (vr-server and the workspace crates it uses)".
- Real repo: `helper_crates` → crates/vr-server, crates/vr-proto, crates/vr-core, crates/vr-fs, crates/vr-search, crates/vr-git (= reviewer's list); `helper_drift` → changed (9 files incl. src/ of vr-server since v0.1.0) — expected today.
- Tests (builds.rs, not run — USER-20): `FakeRepo::maintainer` now writes a workspace (vr-server → vr-proto, vr-fs via both workspace forms, vr-core as dev-dep; vr-fs → vr-core; vr-core → ../vr-proto by relative path; vr-ide unused; an external `toml` dep) and a fake git logging the diff args, modes `same|changed|notag|testsonly|fsonly|lockonly`. `install_builds_the_helpers_when_their_sources_changed_since_the_tag` now loops changed, fsonly (only crates/vr-fs/src changed → changed), lockonly, notag, nomanifest (crates/vr-fs/Cargo.toml removed → may have changed). New `helper_drift_diffs_the_crates_derived_from_the_manifests` (pathspec = `Cargo.lock Cargo.toml rust-toolchain.toml crates/vr-server crates/vr-proto crates/vr-fs crates/vr-core`, no vr-ide, all 12 excludes).
- Harness (mirror of the Rust fakes, `<scratchpad>/FU-PKG-dev/maint.sh` + `fakegit.tpl` cut from builds.rs), scenario deb: same+zig → .deb helpers; testsonly+zig → .deb helpers; fsonly+zig → build; lockonly+zig → build; changed+zig → build; notag+zig → build ("may have changed"); same+zig+missing vr-fs manifest → build ("may have changed"); fsonly no zig → warning + .deb helpers. All exit 0; logged pathspec `-- Cargo.lock Cargo.toml rust-toolchain.toml crates/vr-server crates/vr-proto crates/vr-fs crates/vr-core :(exclude)crates/vr-server/tests …`.
- README options + docs/remote.md: "vr-server and the workspace crates it uses", plus Cargo.lock, Cargo.toml, rust-toolchain.toml.
- Checks: `bash -n scripts/install.sh` → ok; `rustfmt --check --edition 2024 crates/vr-remote/src/builds.rs` → fmt-ok; cargo check below.
- `run-heavy.sh cargo check --workspace --all-targets` → `Checking vr-remote … Checking vr-ide … Finished dev … in 3.68s`, exit 0, no warning (log `<scratchpad>/FU-PKG-dev/check-qp2.log`). Compliance table unchanged. Nothing left running.
