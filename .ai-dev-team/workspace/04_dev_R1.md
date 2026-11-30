# R1 notes: remote crates skeleton

## Versions (BASE-8, TOOL)
Source: crates.io API `versions` list (created_at), checked 2026-11-28; `cargo info` shows 2.0.0-rc.1 as latest for postcard (an RC, not used).
| Crate | Plan | Chosen | Why |
|---|---|---|---|
| postcard | 1.2.0 | `=1.1.3` (`default-features = false`, `use-std`) | 1.2.0 published 2026-11-21 (7 days, under 14); 1.1.3 is the newest 1.x older than 14 days (2025-07-24). 2.0.0-rc.* skipped (RC). |
| sha2 | 0.11.2 (fallback 0.10.9) | `=0.10.9` | 0.11.2 published 2026-11-25 (3 days); 0.10.9 is the plan's fallback and already in `Cargo.lock`. |
| proptest | n/a | 1.12.0 (dev) | published 2026-10-10 (49 days) |
Upgrading postcard to 1.2.0 / sha2 to 0.11.2 is a one-line change in the root manifest once 14 days have passed (or if the user approves them now); the leader decides.

## Files
Root `Cargo.toml` (members, workspace deps), `Cargo.lock`, `.gitignore` (`/dist/`), new crates `vr-proto`, `vr-server` (lib + bin, handler stubs), `vr-remote` (all stub modules, `build.rs`, empty `server-release.toml`), dev/extra deps in `vr-fs` (also `test-util` feature and `vr-core` dep), `vr-git`, `vr-term` (regular `vr-core` dep, needed by the planned spawn fences, plus `vr-core` test-util dev-dep), `vr-ide` (deps `vr-remote`, `vr-proto`; dev-deps `vr-remote/testkit`, `vr-fs/test-util`). `vr-core`, `vr-search`: no change needed (`tempfile` and `vr-core/test-util` already there).
Features: `vr-server/testkit`, `vr-remote/testkit` (enables `vr-server`), `vr-fs/test-util`. rustix in `vr-server`: `fs, pty, termios, process`, no `net`; `cargo tree -p vr-server -e features -i rustix` shows no `net` feature (0 matches).
Stubs are module docs only; `main` is empty.

## Commands (real output, trimmed)
- `run-heavy.sh cargo build --workspace` -> `Finished dev profile`
- `run-heavy.sh cargo build --workspace --no-default-features` -> `Finished dev profile`
- Guard as written: `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` -> exit 0, `Finished dev profile` (output in `qa-artifacts/R1/guard.txt`)
- `run-heavy.sh cargo zigbuild -p vr-server --target x86_64-unknown-linux-musl --target-dir $TEAM_WS/qa-artifacts/R1/target` -> `Finished`; `file`: `ELF 64-bit LSB executable, x86-64, statically linked, with debug_info`. Target dir removed afterwards.
- Noise: cargo 1.100 prints `warning: unused dependency ...` (manifest lint `cargo::unused_dependencies`) for every dependency not yet used by the stubs. It does not fail the guard and disappears as tasks use the deps.

## Reuse
| Need | Looked | Result |
|---|---|---|
| workspace dep layout | root `Cargo.toml`, crate manifests | extended `Cargo.toml` pattern |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the board row's files (`git status`) |
| BASE-2 | pass | build, no-default-features build, musl build and guard ran, output above |
| BASE-3 | pass | no behaviour added; nothing to test |
| BASE-4 | pass | outputs above |
| BASE-5 | pass | builds and clippy via `run-heavy.sh` |
| BASE-8 | pass | postcard `=1.1.3`, sha2 `=0.10.9`, proptest 1.12.0, all older than 14 days (table above) |
| BASE-11 | pass | no checkout/restore/stash/reset |
| BASE-16 | pass | `## Reuse` above |
| BASE-17 | pass | no tool installed; zig and cargo-zigbuild were already present |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes file created at start |
| BASE-24 | pass | no git index command run |
| BASE-25 | pass | guard line as written, exit 0 |
| BASE-38 | pass | no formatter run; `cargo fmt --check` only |
| COST-8 | pass | edits via heredocs and `perl -pi -e`, no python |
| COST-13 | pass | throwaway files only in `qa-artifacts/R1/` |
| TOOL-1 | pass | versions as in the plan's toolchain table, deviations stated and reasoned |
| TOOL-2 | pass | no RC (postcard 2.0.0-rc.1 not used) |
| TOOL-3 | pass | edition 2024, resolver 3, `Cargo.lock` updated |
| TOOL-4 | pass | postcard and sha2 held below latest for BASE-8, reason above |
| AC-R21 | pass | musl static link of `vr-server` skeleton, `file` output above (full AC proven by R4) |

n-a: BASE-6, BASE-7, BASE-9, BASE-10, BASE-12, BASE-13, BASE-14, BASE-15, BASE-20 to BASE-23, BASE-26 to BASE-37, BASE-39 to BASE-51, COST-1 to COST-7, COST-9 to COST-12 (scaffolding: no commit, secrets, removal, UI or shared data touched; every background task finished before the report; no process left running).
