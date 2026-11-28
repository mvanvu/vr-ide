# R4 dev notes
- progress: started; fast-forwarded worktree b90dac5 -> master 0b45d91 (no commit)
- progress 12:47: read plan/spec/threat model/board; design: build.rs pure logic testable via #[path] include in builds.rs tests; writing red tests
- progress 12:50: red: cargo test -p vr-remote builds:: -> 30 failed, 4 passed (compiled-table checks; two "check must fail" script tests pass trivially while the script is absent) (qa-artifacts/R4/red.txt)
- progress 12:54: green: cargo test -p vr-remote builds:: -> 34 passed (qa-artifacts/R4/green1.txt); shellcheck 0.9.0 clean on both scripts; starting dev musl build
- progress 12:57: dev musl build ok (static, stripped), --check ok, --release to qa-artifacts ok, env-manifest parse ok / bad triple refused; running clippy + guard
- progress 13:02: fixed 2 clippy lints (as_chunks, needless borrow), rustfmt on build.rs + builds.rs only; final tests, crate clippy, guard all green

Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-aee1d454f74a18927, branch `worktree-agent-aee1d454f74a18927`, fast-forwarded (`git merge --ff-only master`, no commit made) from b90dac5 to master 0b45d91 because the worktree started without the R1 crates.

## Files
- `crates/vr-remote/build.rs`: picks the manifest in precedence order, validates it strictly, writes `$OUT_DIR/helper_builds.rs`
- `crates/vr-remote/src/builds.rs`: compiled table, `ConnectError` (R4 + R33 variants), `HelperOptions`, `HelperFile` (+ `read_verified`), `helper_for`, `version_id`, `cache_path`, `manifest_kind/origin`, `compiled_builds`; 34 tests. It also compiles build.rs as `#[cfg(test)] #[path = "../build.rs"] mod build_script`, so the build script's rules get unit tests
- `scripts/build-server.sh` (new), `scripts/install.sh` (new)
- `crates/vr-remote/server-release.toml`: content unchanged (still empty: nothing has been released yet). build-server.sh only updates its mtime (see rerun below)

## Artifact layout
- `dist/server/<triple>/vr-server` (0755) + `dist/server/manifest.toml` (dev; `dist/` is git-ignored)
- `--release`: also `dist/release/vr-server-<triple>`, `dist/release/SHA256SUMS` (`<hex>  vr-server-<triple>`), and it rewrites the committed `crates/vr-remote/server-release.toml`. All three come from the same build. It prints the commit/tag/upload steps and runs none of them.
- Test overrides: `VR_SERVER_DIST`, `VR_SERVER_RELEASE_MANIFEST`.

## Manifest format
```
# comment lines
version = "0.1.0"          # release manifest only
[[build]]
triple = "x86_64-unknown-linux-musl"   # only this and aarch64-unknown-linux-musl, once each
sha256 = "<64 lowercase hex>"
size = <positive integer>
```
build.rs refuses unknown keys, unknown triples, duplicates, bad hex and a size of zero or less.

## Trust chain (SEC-R2 local side, D34/D39)
1. build.rs (no network) takes the first match:
   - `$VR_SERVER_MANIFEST` (absolute path; kind Dev);
   - `dist/server/manifest.toml`, only when the workspace `Cargo.toml` has `[workspace]` and `.git` is beside it, and only while every listed file still matches its size + sha256 (otherwise a `cargo:warning` and the next source);
   - `server-release.toml`, only when `version == CARGO_PKG_VERSION` (kind Release);
   - otherwise an empty table (kind Missing).

   A broken explicit source fails the build. Rerun triggers: build.rs, server-release.toml, the env var and its file, the deepest existing of `dist/server/manifest.toml` | `dist/server` | `dist` (a missing path would rerun on every build), and the listed binaries. build-server.sh touches server-release.toml so cargo notices a first `dist/`.
2. The compiled `(triple, sha256, size)` is the only anchor. `helper_for` looks in this order: `<exe dir>/../share/vr-ide/server/<t>/vr-server`, `<exe dir>/server/<t>/vr-server`, then in debug builds only `<workspace>/dist/server/<t>/vr-server`. The first one that exists decides: it must be a regular file of exactly `size` bytes with the matching sha256, otherwise `HelperFileMismatch`. A good copy further down cannot rescue a bad packaged file. The file is opened with O_NONBLOCK and checked with fstat, so a planted FIFO or a directory refuses without hanging. Reads stop at size+1 bytes.
3. Next comes the cache `<cache>/vr-ide/server/<version id>/<t>/vr-server`; a cached file that does not match is skipped. Then:
   - kind is not Release → `NoHelperBuild` (dev hashes never download);
   - `download == false` → `DownloadOff`;
   - otherwise the downloader writes to the cache path, the result is checked again, and a mismatch deletes it → `DownloadMismatch`.
4. `HelperFile::read_verified()` reads the bytes again and checks them. R14 should upload those bytes and not open the path again, which closes the TOCTOU gap.

## Notes for the leader / later tasks
- `ConnectError` is defined in `builds.rs`, because R4 is the first task that returns it (`error.rs`/`lib.rs` belong to R6). Variants: NoHelperBuild, HelperFileMismatch, DownloadOff, DownloadFailed{why: String}, DownloadMismatch, NoCurl, Cancelled. R6/R14 add the rest; if R6 moves the enum to `error.rs`, builds.rs needs a `use`.
- R33 wiring: `helper_for` passes a downloader closure that returns `NoHelperBuild` for now. R33 swaps it for its fetch function `(build, dest, progress, cancel) -> Result<(), ConnectError>`, a one-line change in builds.rs. R33's board row does not list builds.rs, so that line has to be added. lookup already re-verifies the download and deletes it on mismatch.
- `HelperOptions.cache_dir` is the base cache dir (`~/.cache`); `cache_path` adds `vr-ide/server/...`.
- Early musl proof is on the skeleton: `main` is empty, so the dependencies are not linked in yet. The leader repeats the proof on the full helper before R30, as the plan says.
- install.sh was **not run** (`not-run`): it would `cargo install` into the user's real `~/.cargo` and build all of vr-ide in release mode. It was checked with shellcheck and by review. What it does:
  - refuses to run as root or under sudo;
  - when WebKitGTK/GTK are missing, prints `sudo apt install …` for the user to run (it never runs it) and offers `--no-login-window`;
  - builds the helpers before `cargo install`, so the installed app carries their hashes;
  - copies the helpers to `<root>/share/vr-ide/server/<t>/`;
  - without zig, removes stale helpers from an earlier install (they would block connects) and says whether a download is possible.

## Commands (real output, trimmed)
- red: `run-heavy.sh cargo test -p vr-remote builds::` → `test result: FAILED. 4 passed; 30 failed` (qa-artifacts/R4/red.txt)
- final: `run-heavy.sh cargo test -p vr-remote builds::` → `test result: ok. 34 passed; 0 failed` (final-test.txt). `compiled_dev_hashes_match_the_dist_files` ran for real against dist; the generated table starts `// Generated by build.rs from dist/server/manifest.toml.` / `ManifestKind::Dev`
- `run-heavy.sh scripts/build-server.sh` → `Finished release profile ... in 1m 18s`, `ok x86_64-unknown-linux-musl ... 353096 bytes`, `ok aarch64-unknown-linux-musl ... 337144 bytes`, `build-server: check passed` (build-dev.txt). `file`: `ELF 64-bit LSB executable, x86-64 ... statically linked, stripped` / `ARM aarch64 ... statically linked, stripped`
- `scripts/build-server.sh --check` → `build-server: check passed` (re-run after final code)
- `--release` with `VR_SERVER_DIST`/`VR_SERVER_RELEASE_MANIFEST` pointing at qa-artifacts/R4/rel-dist → release files + SHA256SUMS + manifest written; hashes equal the dev build (the release run reused the cached build artifacts, so this is no reproducibility proof; claim withdrawn in round 1); publish steps printed (build-release.txt). The committed manifest was not touched: `cmp crates/vr-remote/server-release.toml qa-artifacts/R4/server-release.toml.orig` → identical
- `VR_SERVER_MANIFEST=<release-format file> run-heavy.sh cargo build -p vr-remote` → Finished, table `from VR_SERVER_MANIFEST`. With a riscv triple → exit 101, `helper manifest: VR_SERVER_MANIFEST: unknown triple "riscv64gc-unknown-linux-musl"`
- `run-heavy.sh cargo clippy -p vr-remote --all-targets -- -D warnings` → exit 0
- shellcheck 0.9.0 `scripts/build-server.sh scripts/install.sh` → no findings
- Guard as written: `cargo fmt --all --check` → exit 0; `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → exit 0, `Finished dev profile ... in 18.57s`, 0 `error` lines (guard.txt). Only R1's known `unused dependency` manifest warnings remain.
- Edit methods: Write for new files and the stub rewrite, Edit tool, `perl -pi -e` for one-liners; `rustfmt` only on build.rs + builds.rs; no python.

## Reuse
| Need | Looked | Result |
|---|---|---|
| sha256 | workspace deps | reused `sha2` (R1 dep + build-dep) |
| manifest parse | build-deps | reused `toml` (R1 build-dep) |
| FIFO-safe open | rustix | reused `rustix::fs::OFlags::NONBLOCK` (existing dep) |
| build/install script | `scripts/` (only bench-startup.sh), capabilities.md | new: nothing fit |

Proposed capabilities line for the leader (it goes in the main-tree file): `crates/vr-remote/src/builds.rs`: `helper_for(triple, &HelperOptions, progress, cancel) -> HelperFile` (verified local helper), `HelperFile::read_verified()`, `version_id`, `cache_path`, `compiled_builds`/`manifest_kind`; `scripts/build-server.sh [--check|--release]`, `scripts/install.sh`.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only build.rs, builds.rs, the two scripts and the notes; server-release.toml content unchanged |
| BASE-2 | pass | `HelperOptions{exe_dir,cache_dir,download}`, `helper_for(triple,&opts,&dyn Fn(u64,u64),&AtomicBool) -> Result<HelperFile,ConnectError>` as in the plan; ConnectError placement noted above |
| BASE-3 | pass | red.txt: 30 failed before the code; final: 34 passed |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | tests, builds and clippy through run-heavy.sh |
| BASE-6 | pass | English; comments explain why |
| BASE-9 | pass | strict manifest validation, absolute env path, hash/size checked before use, no secrets |
| BASE-10 | pass | only `builds::` tests, crate clippy and the guard |
| BASE-11 | pass | no checkout/restore/stash/reset (only a fast-forward of this worktree's own branch) |
| BASE-14 | pass | long runs as background tasks with the turn ended; no polling |
| BASE-15 | pass | nothing killed; own background tasks all finished |
| BASE-16 | pass | Reuse table |
| BASE-17 | pass | no tool installed; zig and cargo-zigbuild were already present |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start, progress lines with `date` times |
| BASE-24 | pass | no git index or history command |
| BASE-25 | pass | guard as written, both parts exit 0 |
| BASE-32 | pass | D34/D39: release files + SHA256SUMS + committed manifest; dev hashes never download (`dev_hashes_never_download`); build.rs makes no network calls |
| BASE-38 | pass | rustfmt only on the two changed .rs files |
| BASE-49 | pass | no program run with --help to learn its usage |
| BASE-51 | pass | server-release.toml copied to qa-artifacts/R4/server-release.toml.orig before the release run; `cmp` → identical (`--release` wrote to an override path) |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-3 | pass | no sleep/poll loops |
| COST-8 | pass | Edit tool and perl; no python heredocs |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: the builds.rs tests are the only tests that name build.rs, builds.rs or build-server.sh |
| COST-13 | pass | throwaway files only in qa-artifacts/R4/ |
| COST-16 | pass | full logs in qa-artifacts/R4; only summaries read |
| TOOL-1 | pass | cargo-zigbuild 0.24.1 + zig 0.17.1 as in local.md tools_cross |
| TOOL-2 | pass | no pre-release |
| TOOL-3 | pass | no lockfile change; `--locked` builds |
| AC-R21 | pass (R4 part) | static helpers for both triples + manifest; the app built afterwards carries their sha256 (`compiled_dev_hashes_match_the_dist_files`); `--release` writes the release files + SHA256SUMS + manifest with sha256/size; a non-matching file beside the app refuses (`tampered_or_truncated_file_beside_the_app_refuses`). The download half is R33's |
| SEC-R2 (local side) | pass | hash comes only from the compiled table; local file size- and hash-checked, mismatch refuses (`tampered_*`, `symlinked_candidate_*`, `non_regular_candidate_*`); `read_verified` re-checks before upload |

n-a: TOOL-4 (no tool held back) · BASE-7 (no commit) · BASE-8 (no dependency added) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted; dist/ is generated output) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-22 (`VR_SERVER_MANIFEST` comes from the plan; `VR_SERVER_DIST`/`VR_SERVER_RELEASE_MANIFEST` follow the `VR_SERVER_*` neighbours) · BASE-23 (one entry path per script) · BASE-26 to BASE-31, BASE-33, BASE-34, BASE-36, BASE-37, BASE-39 to BASE-48, BASE-50 (no rewrite, shared data, UI, browser, container, schema, outward write, CI or verifier work) · BASE-35 (USER-1..6 cover keys and UI) · COST-2, COST-4 to COST-7, COST-11, COST-12, COST-14, COST-15, COST-17 to COST-21 (no suite run, browser, audit, e2e, CI, goldens or qc work)

## Round 1
- progress 13:26: resumed after ENOSPC stop; no round-1 change had been applied; writing red tests for findings 1-3, 5, 6
- progress 13:30: r1 red 10 failed/34 passed (r1-red.txt); green 44 passed (r1-green.txt); mutation of check_binary -> 2 tests red, restored (cmp identical); running clippy + guard
- progress 13:30: `file -bL` (judge a symlink by its target), tests assert the refusal reason; final tests, clippy and guard green

### Findings and fixes
| # | Fix | Proof |
|---|---|---|
| 1 major | `load`: NotFound **and NotADirectory** = absent. lookup has 4 candidates `(path, packaged)`: share/ and exe_dir/server are packaged and hard-refuse on a real mismatch; dev `dist/` and the cache are skipped on a mismatch | `a_plain_file_named_server_beside_the_exe_is_no_candidate` (plain `bin/server` + `share` as a file → DownloadOff, then the cache is used); `a_stale_dev_dist_is_skipped_like_the_cache` (stale dist → DownloadOff / cache; dist as a file → cache) |
| 2 major | install.sh with no zig: if `dist/` passes `build-server.sh --check` → copy those helpers, as on the zig path; otherwise `export VR_SERVER_IGNORE_DIST=1`, so build.rs skips dist and the app gets the release hashes (or none), stale share/ helpers are removed, and it says which case happened. It now also unsets `VR_SERVER_MANIFEST`, `VR_SERVER_DIST`, `VR_SERVER_RELEASE_MANIFEST` and `VR_SERVER_IGNORE_DIST` from the caller's environment. build.rs: `use_dist(checkout, $VR_SERVER_IGNORE_DIST)` + `rerun-if-env-changed` | `install_without_zig_uses_a_matching_dist`, `install_without_zig_ignores_a_stale_dist_and_says_a_download_follows`, `install_without_zig_or_dist_or_release_says_no_helper` run install.sh in a throwaway copy of the repo layout with a fake `cargo` that logs args/env and a fake `pkg-config`, PATH without zig; `dist_can_be_switched_off_for_an_install_without_zig` |
| 3 major | `check_binary` (also as `--check-binary <file>`) is never skipped. With `file -bL`: ELF, statically / static-pie linked, not "not stripped". Without `file`: readelf, refusing on INTERP, NEEDED entries or a `.symtab`. A static-pie binary has a DYNAMIC section but no NEEDED, so "needs shared libraries" is the static test rather than DYNAMIC itself. Without either tool it dies. readelf output is held in variables (a `| grep -q` under pipefail can turn a match into a miss through SIGPIPE) | `check_binary_refuses_a_dynamic_or_unstripped_binary` (/bin/sh and the test binary; `file` and readelf-only PATH; asserts "not statically linked"), `check_binary_accepts_the_static_helper_with_file_or_readelf` (real dist helper), `check_binary_never_skips_when_no_inspection_tool_exists`; real runs: both dist helpers `ok ... static, stripped`, `/bin/sh` → `not statically linked: ELF 64-bit LSB pie executable ... dynamically linked` |
| 4 minor | The reproducibility claim is withdrawn: the release run reused cached artifacts. Not proven with two clean target dirs (≈2 extra full cross builds plus disk, just after an ENOSPC stop) | notes line under Commands reworded |
| 5 minor | `decide`: when dist/ passes and this version's release manifest lists exactly the same builds (order-insensitive), the result is Release / `server-release.toml`, so an app built in the checkout right after `--release` can download. Release-manifest step 4 reworded to match | `dist_equal_to_this_versions_release_counts_as_release` (equal → Release; other version → Dev; only one triple released → Dev) |
| 6 minor | `HelperFileMismatch` now comes only from packaged files, and its text names them (share/vr-ide/server or server/ beside the binary). New variant `HelperFileChanged { path }` for `read_verified` ("… {path} changed after vr-ide checked it: connect again") | `read_verified_returns_the_checked_bytes_and_refuses_a_swap` (variant, path in the text, no "reinstall") |

`ConnectError` now has 8 variants (adds `HelperFileChanged { path: PathBuf }`). New env name `VR_SERVER_IGNORE_DIST` follows the `VR_SERVER_*` neighbours (BASE-22).

### Commands (round 1, real output, trimmed)
- red: `run-heavy.sh cargo test -p vr-remote builds::` → `FAILED. 34 passed; 10 failed` (r1-red.txt). Compile-red first; minimal stubs (new variant unused, `use_dist` = checkout) gave the behavioural red. `check_binary_refuses_a_dynamic_or_unstripped_binary` passed trivially there (unknown option → exit 2), so it got a mutation proof:
- BASE-51: `cp scripts/build-server.sh qa-artifacts/R4/build-server.sh.r1`; mutation `return 0` at the top of `check_binary` → `check_binary_refuses_…` and `check_binary_never_skips_…` FAILED (r1-mutation.txt); `cp` back; `cmp scripts/build-server.sh qa-artifacts/R4/build-server.sh.r1` → identical
- final: `run-heavy.sh cargo test -p vr-remote builds::` → `test result: ok. 44 passed; 0 failed` (r1-final-test.txt)
- `run-heavy.sh cargo clippy -p vr-remote --all-targets -- -D warnings` → exit 0
- shellcheck 0.9.0 both scripts → clean
- `scripts/build-server.sh --check` → `build-server: check passed`
- Guard as written: `cargo fmt --all --check` → exit 0; `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → exit 0, 0 error lines (r1-guard.txt)
- rustfmt only on build.rs + builds.rs; edits via the Edit tool and perl. Build output only in the worktree's `target/`.

### Rule compliance (round 1 delta; every other row as in the table above)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | r1-red.txt 10 failed before the fixes; mutation proof for the one trivially passing test |
| BASE-4 | pass | round-1 Commands |
| BASE-10 | pass | only `builds::` tests, crate clippy, guard |
| BASE-14 | pass | no long command left waiting; runs went through run-heavy.sh in the foreground |
| BASE-19 | pass | progress lines 13:26 and 13:30 |
| BASE-22 | pass | `VR_SERVER_IGNORE_DIST` follows `VR_SERVER_MANIFEST` / `VR_SERVER_DIST` |
| BASE-25 | pass | guard as written, exit 0 |
| BASE-38 | pass | rustfmt on the two changed .rs files only |
| BASE-51 | pass | build-server.sh mutation restored by cp, cmp identical |
| COST-9 | pass | nothing left running |
| SEC-R2 (local side) | pass | packaged mismatch still refuses (`tampered_or_truncated_file_beside_the_app_refuses`); absent paths no longer block a verified cache copy/download; `--release` can no longer record a dynamic/unstripped hash |
| AC-R21 | pass (R4 part) | install paths always leave the app able to get a helper (3 install tests); app built after `--release` in the checkout compiles Release |
