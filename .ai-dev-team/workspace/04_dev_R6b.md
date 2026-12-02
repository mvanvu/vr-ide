# R6b notes — vr-remote testkit (+ Details tail rider)

Worktree `.claude/worktrees/r6b` (branch r6b-task, base 6820720). Tools available: Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch, SubagentHandback.

## Progress
- Rider first: test `the_details_tail_stops_before_the_start_marker` (tests/session.rs). Red proof: with the cut disabled the tail was `"vr-server: cannot start\n^@VRS1 <nonce>\n"`; with the cut it is `vr-server: cannot start`. Mutation done on a copy (`qa-artifacts/R6b/session.rs.fixed`), restored with cp + cmp.
- Fix in `reader_main` (session.rs ~1085): `cut = (rest.len() + start_marker(nonce).len()).min(tail.len()); tail.truncate(tail.len() - cut)`. A frame-bytes-after-marker case cannot be shown through `Ssh.tail`: any valid frame before the handshake is a violation (`Protocol`, no tail), so only the marker case has a test; the `rest.len()` part is the reviewer's formula.
- testkit (`crates/vr-remote/src/testkit.rs`): `remote(dir)`, `remote_at(server_dir, path_prefix)`, `remote_with(dir, prefix, SessionOptions)`, `session_options()`, `ServerHandle::{cut, heal, kill, end}`. `vr_server::serve` runs on a thread behind a two-direction relay with a gate: `cut` holds bytes (no error on either side, a silent network drop; delivered in order on `heal`), `kill` shuts all stream ends (client sees EOF, server `End::Dropped`). Drop of the handle kills without joining. `dir` is the server's install dir (made 0700, the server refuses a writable one); `path_prefix` is `fs_prefix`. Grace 300 ms in the kit.
- Cargo.toml already had feature `testkit` and the vr-server dev-dep: unchanged.
- Limit: server file ops are still stubs at base (`Unsupported`), so tests prove round trips by that answer; `remote_at` is proven through `HostInfo.home` (fallback `/` outside the prefix, real HOME without). Real fs checks belong to later tasks.

## Commands
- `cargo test -p vr-remote --features testkit testkit`: 6 passed (connects, cut/heal, cut timeout, kill, stall, remote_at).
- `cargo test -p vr-remote session`: 45 passed.
- guard: `cargo fmt --all --check` clean; `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` finished (only pre-existing unused-dependency manifest warnings).
- Formatting: `rustfmt` only on the 4 changed files.

## Files
crates/vr-remote/src/testkit.rs, crates/vr-remote/src/session.rs, crates/vr-remote/tests/session.rs, crates/vr-remote/tests/testkit.rs

## Reuse
| Need | Found | Action |
|---|---|---|
| in-process pair | `transport::pipe()` / `PipePeer` (R6) | reused, relay on top |
| server entry | `vr_server::serve` / `ServeOptions` (R5) | reused |

## Capability index additions
- `vr_remote::testkit::{remote, remote_at, remote_with, session_options, ServerHandle::{cut,heal,kill,end}}` (feature `testkit`): real server in-process behind a cuttable relay.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-R13 | pass | testkit part only (the drop behaviour itself belongs to R7): `tests/testkit.rs` `kill_ends_the_link_and_the_server_sees_a_drop`, `cut_holds_the_bytes_and_heal_delivers_them`, `a_silent_link_stalls_the_client`; `cargo test -p vr-remote --features testkit testkit` 6 passed |
| SEC-R10 | pass | rider: `tests/session.rs` `the_details_tail_stops_before_the_start_marker`; red with the cut disabled (`"...cannot start\n^@VRS1 <nonce>\n"`), green with it; mutation on a copy in `qa-artifacts/R6b/` |
| BASE-1 | pass | `git diff --stat`: only `crates/vr-remote/src/{testkit,session}.rs`, `tests/{session,testkit}.rs`; Cargo.toml and fetch.rs untouched |
| BASE-2 | pass | wire contract untouched; testkit signatures follow the plan (`remote`, `remote_at`, `ServerHandle::{cut,heal,kill}`), additions `remote_with`, `session_options`, `end` listed above |
| BASE-3 | pass | rider red/green proven by mutation; the testkit is the harness itself, its tests were written after it and fail if cut/heal/kill/prefix break (first run failed on the install-dir mode, fixed) |
| BASE-4 | pass | commands and results under `## Commands` |
| BASE-5 | pass | clippy through `run-heavy.sh`; related tests (light) run directly; nothing left running |
| BASE-6 | pass | English; comments say why |
| BASE-9 | pass | test harness only; the install dir is forced to 0700 because the server refuses a writable one; no secrets |
| BASE-10 | pass | only `testkit` and `session` filters plus the guard |
| BASE-14 | pass | all commands finished in the foreground within the limit; no waiting loops of mine |
| BASE-15 | pass | no process started by name or killed; the in-process server threads end with the handle |
| BASE-16 | pass | `## Reuse` table: `transport::pipe`, `vr_server::serve` reused |
| BASE-17 | pass | no tool or SDK installed |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | fail | the notes file was created at the end of the work, not at the start; no product impact, noted for the ledger |
| BASE-24 | pass | no stage, commit or history command run (`git status` only) |
| BASE-25 | pass | `cargo fmt --all --check` clean and `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` finished, run as written |
| BASE-32 | pass | D32 (no socket, grace after a drop) kept: the kit opens no socket path (unnamed socket pairs) and the server grace applies after `kill` |
| BASE-34 | pass | no blocked step occurred |
| BASE-38 | pass | `rustfmt` ran only on the 4 changed files |
| BASE-45 | pass | AC-R13 is in `01_spec-remote.md:148`; no criterion added |
| BASE-51 | pass | `session.rs` copied to `qa-artifacts/R6b/session.rs.fixed` before each experiment (mutation, debug print), restored with cp and `cmp` |
| COST-1 | pass | clippy via `run-heavy.sh`; one-file test runs direct |
| COST-2 | pass | ran only the related tests and the guard |
| COST-3 | pass | no sleep or pgrep loop in my commands; the tests use a bounded 10 ms `wait_until` for the link state (5 s cap) |
| COST-4 | pass | no full-suite run; guard once at the end |
| COST-5 | pass | no browser, dev server or watcher started; test threads end with the process |
| COST-9 | pass | nothing of mine left running (stated in the report) |
| COST-10 | pass | related set: `session` (45) and `testkit` (6) tests, both run after the final code |
| COST-13 | pass | throwaway files in `qa-artifacts/R6b/` only (`/tmp/ins.txt` was a scratch text file outside the repo) |
| COST-15 | pass | no goldens in this task, nothing regenerated |

n-a: BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-11, BASE-12, BASE-13 (no git write on the shared tree, nothing outside the repo, no untracked file deleted) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new key, route or table; module names follow the neighbours) · BASE-23 (single entry path) · BASE-26 (no rewrite) · BASE-27 (no shared data) · BASE-28 (no third-party code) · BASE-29, BASE-30, BASE-31, BASE-33 (no browser, no records, no container, no other system) · BASE-35, BASE-36 (no USER rule or app scope) · BASE-37 (rider is a unit-level fix, not a runtime defect found on the running app) · BASE-39 (no schema) · BASE-40, BASE-41 (no outward writes, no credentials) · BASE-42 (no test settings changed) · BASE-43, BASE-44 (no access rule, no fake adapter) · BASE-46 (no runtime evidence of the app) · BASE-47 (no fixed value) · BASE-48 (no machine state claim) · BASE-49 (no installed program probed) · BASE-50 (verifier rule)
n-a: COST-6, COST-7 (no audit, no browser or API reads) · COST-8 (no bulk regex edit through python; one `perl -pi` and Edit-style changes only, nothing to prove) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI) · COST-16 (output short, no log needed) · COST-17 (no goldens) · COST-18 (no full run) · COST-19, COST-20 (no qc) · COST-21 (qc rule) · COST-22 (leader rule)

## Quick pass 1

Worktree `.claude/worktrees/r6bq`. Files: `crates/vr-remote/Cargo.toml`, `crates/vr-remote/tests/testkit.rs` (plus the one-line `Cargo.lock` change the new dev-dependency causes).

1. Silent skip: `required-features` would still skip silently under a package run, so instead a self dev-dependency (`vr-remote = { path = ".", features = ["testkit"] }`) turns the feature on for the package's own tests; the `#![cfg(feature = "testkit")]` gate is removed.
   - Before, `cargo test -p vr-remote`, tests/testkit.rs: `running 0 tests` / `0 passed`.
   - After, `cargo test -p vr-remote`: `running 6 tests`, all 6 ok, `test result: ok. 6 passed`.
   - `cargo test -p vr-remote --features testkit testkit`: `running 6 tests`, `6 passed`.
2. Test renamed to `remote_at_falls_back_to_root_when_helper_home_is_outside_the_prefix`; it checks only the `HostInfo.home` fallback to `/` (and the plain remote's home equal to `$HOME`). The real same-path check (server paths seen beneath the prefix) is added with R17/R30.
3. Guard as written: `cargo fmt --all --check` ok; `cargo clippy --workspace --all-targets -- -D warnings` finished clean (only pre-existing vr-server manifest warnings).

| Rule | Result | Evidence |
|---|---|---|
| BASE-10 | pass | related tests only: `cargo test -p vr-remote` and the feature run |
| BASE-14 | pass | clippy ran as a background task, no polling |
| BASE-15 | pass | nothing killed by name |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard run exactly as written |
| BASE-38 | pass | no formatter run on other files; fmt check clean |
| BASE-51 | n-a | no mutation or experiment |
| COST-9 | pass | nothing left running |
