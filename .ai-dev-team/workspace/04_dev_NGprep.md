# NG-prep notes

Generated output only; no code edits.

## Commands (all through run-heavy.sh, one at a time, CARGO_TARGET_DIR under qa-artifacts/NOAI/target)
1. `VR_PROTO_BLESS=1 cargo test -p vr-proto --test golden` exit 0.
2. `cargo test -p vr-proto --test golden` exit 0.
3. `scripts/build-server.sh` exit 0 (both musl binaries static, stripped; embedded check passed).
4. `scripts/build-server.sh --check` run after the build (result in the report).

## Golden diff (crates/vr-proto/tests/golden/client.txt, server.txt)
- Hello and Welcome: PROTO 02 to 03.
- PtyOpen without the agent field; PtyOpen.Codex removed.
- Which and Found removed; tags after them shifted down by one; Err.NoTool renamed Err.Retired (tag 0x11).
- Err.Proto, Err.Io, Err.BadRequest bytes unchanged.
- The coordinator confirmed these as intended under the PROTO bump.

## dist/server
- x86_64-unknown-linux-musl/vr-server: 4186344 bytes, sha256 44d41b0300b849df73a702e4f4a5e08ccf61738fda41aa57090c63aeebb837b7
- aarch64-unknown-linux-musl/vr-server: 3722440 bytes, sha256 30bd58f1036a819f50485ce22368205a4620d8860c4c29da9ebfc4635b5ee4e3
- manifest.toml rewritten; it has no proto/version line, only triple, sha256 and size per build.
- crates/vr-remote/server-release.toml not edited and no --release run (D-NOAI-7).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| USER-4 "vr-ide stays self-contained" | pass | No tool installed; zig and cargo-zigbuild were already present. |
| USER-20 "Rust builds never run in parallel and never per task" | pass | Every cargo/build command ran through run-heavy.sh, one at a time. |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | None named in these notes. |
| BASE-11 | pass | No checkout, restore, stash or switch on the main tree. |
| BASE-51 | n-a | No mutation or experiment. |
| COST-15 | pass | Goldens blessed once. |
