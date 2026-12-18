---
profiled: 2026-11-24
status: greenfield — commands provisional until T1 (scaffold) is done, then re-profiled
stack: rust (cargo workspace)
ui: tui            # terminal UI (ratatui); web/mobile UI packs do not apply
mobile_platform: none
frontend_arch: none
ui_widths: none
ui_sizes: "terminal 80x24, 120x40, 40x12 (ratatui TestBackend snapshots)"
mockup_dir: none
tests: cargo test
lint: cargo clippy
typecheck: cargo check
check: CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/TASK/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets
build_mode: batch   # user 2026-12-02 14:35 (USER-20 + "áp dụng quy tắc mới"): code + one queued check per task; one build+test gate per batch
max_agents: 5
max_verifiers: 4
test_isolation: per-crate   # crates compile separately; concurrent tasks only in different crates
test_logins: none
design_taste: "minimal, nvim-like density; no decoration that costs space; a colourful themed look (Dracula / Homebrew style) with its own background, not the terminal's default colours (user, 2026-11-24 20:40)"
---

# Project profile — vr-ide

## Commands
| Purpose | Command | Status |
|---|---|---|
| build | `cargo build --workspace` | verified (T1) |
| test (one crate) | `cargo test -p <crate>` | verified (T1) |
| test prerequisite | `strace` on PATH and ptrace allowed: `cargo test -p vr-server` (conn_binary_makes_no_socket_or_fifo_syscalls) fails without it (R5 fix round 1) | verified (/usr/bin/strace) |
| test (one file/module) | `cargo test -p <crate> <module>::` | verified (T1) |
| test (full, sign-off only, heavy) | `$TEAM_BIN/run-heavy.sh cargo test --workspace -j 4` | provisional |
| window test (opt-in, real window) | `bash tests/window/run.sh <path-to-vr-ide>` (needs Xvfb, xdotool, xclip, ImageMagick; exit 2 = tools missing) | verified (TS2) |
| lint changed crate | `cargo clippy -p <crate> --all-targets -- -D warnings` | verified (T1) |
| format changed files | `rustfmt --edition 2024 <files>` | verified (T1: cargo fmt --all) |
| guard | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` | verified (T1) |
| ci (fast) | `cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings` | provisional (2026-12-18, COST-14) |
| ci (tests) | `env -u COLORTERM $TEAM_BIN/run-heavy.sh cargo test --workspace --locked --no-fail-fast -- --skip remote_guard_` + the remote_guard job (`cargo test -p vr-ide --test remote_guard`) | provisional (2026-12-18, COST-14; CI runner has no COLORTERM) |
| release build (heavy) | `$TEAM_BIN/run-heavy.sh cargo build --release -p vr-ide` | verified (T1) |
| install | `cargo install --path crates/vr-ide` | provisional |
| bench (startup/RSS) | `scripts/bench-startup.sh` (added by T1) | verified (T1) |

Toolchain: rustup stable (1.100.0 on 2026-11-24); `PATH` needs `$HOME/.cargo/bin`.

## Conventions
- Code, comments, docs in English. Rust edition 2024. `thiserror` in library crates, `anyhow` only in the binary.
- No blocking I/O on the UI thread; background work talks to the app through channels.
- Rendering tests: ratatui `TestBackend` + `insta` snapshots.

## Guard map
| Changed paths | Run |
|---|---|
| `crates/<c>/**` | `cargo test -p <c>` + `cargo clippy -p <c> --all-targets -- -D warnings` |
| `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` | full guard + `cargo build --workspace` |
| `crates/vr-ide/**` (merge check of a row only, D173) | `cargo test -p vr-ide --test remote_guard` (meta test: no local-state call in an SSH-only window) |

## Environment issues
- Per-user inotify instance limit is 128 on this machine; the user's other programs hold ~40. More than 2 parallel 32-thread vr-ide test processes can exhaust it and show "cannot watch .git (Too many open files)" (EMFILE, not an fd leak — LT-GITMISC measurement). Load runs: at most 2 parallel test processes.
- vr-remote e2e tests (e2e_drop, e2e_install, e2e_sshd) need the built helper under the git-ignored dist/server/; a worktree has no dist/, so a merge check in a worktree first links it: `ln -s <repo>/dist <worktree>/dist` (or build with scripts/build-server.sh).
- 2026-12-18: ssh_e2e needs the git-ignored dist/server helper built at the current workspace version; after a version bump run scripts/build-server.sh in the tree under test before cargo test --workspace (a stale helper fails with 'reports protocol N').
