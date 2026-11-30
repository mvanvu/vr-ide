# R2 vr-proto: frame codec, field bounds, start marker, every message of the contract

## Progress
- 12:43 started; read board row, plan `### Wire (vr-proto)` + `## Proxy review`, threat model SEC-R5/6/7/16, spec AC-R22, decisions D32–D43, R1 notes, rule packs BASE §3 + COST.
- 12:50 red: tests/codec.rs + tests/golden.rs written first; `cargo test -p vr-proto` fails to compile (unresolved imports vr_proto::frame/limits/marker/msg, ProtoError, PROTO) — API absent.
- 12:54 green: src/{lib,frame,limits,msg,marker}.rs written; codec tests 29/29 pass (golden-mutation test skipped until goldens exist); worst-case decode allocation 606212 bytes. Proptests split per decoder to 100k cases each.
- 12:56 clippy fixes (as_chunks, test lints); proptest pinned `=1.12.0`; goldens blessed once (tests/golden/{client,server,marker}.txt, 88 lines); full `cargo test -p vr-proto` green (37 tests); red proofs M1/M2/M3b in qa-artifacts/R2/red.log, each file restored with cp + cmp identical.
- 13:01 rustfmt on the 7 own files only; guard as written green; `cargo build --workspace` green (Cargo.toml guard map); capabilities.md gained a vr-proto section. Note: master moved during the task (R3 merged, HEAD 353efd1), so `rule-checks.sh task-diff R2` against 0b45d91 also lists R3's files; my own changes are `Cargo.toml` (1 line) and `crates/vr-proto/**`.

## Files changed
- `Cargo.toml` — `proptest = "=1.12.0"` (review minor of R1). `Cargo.lock` unchanged (same version).
- `crates/vr-proto/src/lib.rs` — crate doc, `PROTO = 1`, `ProtoError` (kinds and field names only, never peer bytes); `#![forbid(unsafe_code)]`, clippy `deny(unwrap_used, expect_used, panic, indexing_slicing, unreachable, todo, unimplemented)`.
- `crates/vr-proto/src/frame.rs` — header `len u32 LE · stream u32 LE · kind u8`, `Kind`, `Side`, `check_header`, `encode_frame`, `read_frame`, `FrameDecoder`.
- `crates/vr-proto/src/msg.rs` — every type of the contract + `ClientMsg` / `ServerMsg`.
- `crates/vr-proto/src/limits.rs` — caps, the bound table (66 rows), `Bounded` impls, `de_list`.
- `crates/vr-proto/src/marker.rs` — `VRC1` line and `\0VRS1` marker, `MarkerScanner`.
- `crates/vr-proto/tests/codec.rs` (33 tests), `crates/vr-proto/tests/golden.rs` (4 tests), `crates/vr-proto/tests/golden/{client,server,marker}.txt` (33 + 53 + 2 lines).

## Contract summary (as built)
- Handshake: client writes `VRC1 <32 lowercase hex>\n` (38 bytes) first on stdin; helper reads exactly 38 bytes (`read_start_line`, never a frame byte) and writes `\0VRS1 <hex>\n` (39 bytes). Client `MarkerScanner` drops everything before the marker of *its* nonce (MOTD, fake frames, a marker with another nonce), at most 64 KiB (`StartGarbage` beyond), keeps the last 4 KiB raw for R6 to sanitize. The 15 s deadline is R6's.
- Frame: body cap 262144 (plan) — stricter than the threat model's 16 MiB, which is the resolution the Proxy review kept (plan text after P-6/P-13 still says 0..=262144; file data is chunked in Data ≤ 65536). Header rules decided before any body byte is read or allocated: oversize, unknown kind, direction (Req/Cancel/Credit/Ping client only; Res/Evt/Pong server only; Data/End both — no server→client request kind, SEC-R7), per-kind body size (Req/Res/Evt > 0, Data ≤ 65536, End/Cancel = 0, Credit = 4, Ping/Pong = 8), stream 0 for Ping/Pong only.
- Messages: D32 shape — no `Hello.resume`, `Resume`, `Welcome.{session,secret,resumed}`, `PtyGap`, `ResumeRefused`; `Event::DirBatch` + `Response::Dir { truncated }`; `Root { root, real, dev, ino }`; `Program::{Shell, Agent { tool: AgentTool::{Claude, Codex}, args }}`; `RpcError::NoTool`. Decode is strict (`take_from_bytes` + no trailing bytes) and followed by `Bounded::check`; encode runs `check` first, so a sender gets `Bound(field)` before anything reaches the wire.
- Types the plan names without fields, defined here (from the vr-fs / vr-core / vr-search types they carry): `EntryKind::{File, Dir, Link(LinkTo::{File, Dir, Loop, Broken}), Other}` (vr-fs `NodeKind`), `FileStat { kind, stamp }`, `DirEntry { name, kind, ignored }`, `PathProbe { is_dir, len, mtime_ns: i128, head }`, `WatchItem { root, rel, mode: WatchMode::{Path, Dir} }` (vr-core `watch` / `watch_dir`), `QueryWire { pattern, regex, case_sensitive, whole_word }` (vr-search `Query`), `MatchWire { root, rel, line: u64, col: u32, line_text, range: (u32, u32) }` (vr-search `ProjectMatch`), `FsWire::{Modified, Created, Removed, Renamed, Rescan}((u32, rel))` + `Error(String)` (vr-core `FsEvent`), `PtySig::{Hup, Kill}`.

## Bounds table (`limits::FIELDS`, 66 rows; numbers from the plan's bound paragraph unless marked *)
| Rule | Fields |
|---|---|
| Path: absolute, 1..=4096, no NUL | OpenRoot.path, Browse.dir, GitRun.cwd, GitProbe.paths[], Welcome.home, Welcome.shell, Root.real, Found[] |
| Rel: ≤ 4096, no NUL, no leading `/`, no empty / `.` / `..` component, empty = root | List/Stat/Hash/Read/Write/Create.rel, Rename/Copy.from/to, Delete.rels[], WatchItem.rel, Search.scope.rel, PtyOpen.rel, FsWire.rel, MatchWire.rel, Files[].rel |
| Name: 1..=255, no NUL or `/`, not `.`/`..` | DirEntry.name |
| Text ≤ 256 | Hello.client, Welcome.server/os/arch/user/host/git, QueryWire.pattern, SearchDone.errors[], PathProbe.head, FsWire::Error, Busy, BadRequest, Io.msg |
| Text ≤ 4096 * | MatchWire.line_text (sender cuts longer lines) |
| Range * | MatchWire.range: start ≤ end ≤ len, char boundaries (a consumer can slice without panicking) |
| Arg ≤ 4096, no NUL | GitRun.args[], Program::Agent.args[] *, PtyOpen.env[].value *, RpcError::OutsideRoot.target * (link text may be relative) |
| Bytes | GitRun.stdin ≤ 1 MiB, GitDone.stderr ≤ 64 KiB * |
| ToolName `[a-z0-9._-]{1,64}` | Which.names[] |
| EnvName 1..=256, no NUL or `=` | PtyOpen.env[].name |
| Items | Delete.rels 1024, WatchSet add+remove 1024, Search.roots 64, FileList.roots 64, GitRun.args 64, GitProbe.paths 256, Which.names 8, PtyOpen.env 32, SearchDone.errors 32, Program::Agent.args 64 *, Deleted 1024 *, Probes 256 *, Found 8 *, DirBatch 16384 *, Files 16384 *, SearchBatch 4096 * |
Other caps: MAX_BODY 262144, MAX_DATA 65536, INITIAL_PTY_CREDIT 262144, MAX_STREAMS 64, MAX_PTYS 16, MAX_FILE 16 MiB, PRE_MARKER_MAX 64 KiB, PRE_MARKER_TAIL 4 KiB. Fixed-size fields (integers, flags, hashes, ids) are bounded by their type. List lengths are enforced twice: while decoding (`de_list`, so a hostile count cannot allocate past the bound — proven by `hostile_list_lengths_fail_before_allocating`) and in `check`.

## Tests (red → green)
- Red: both test files written before any code; `cargo test -p vr-proto` did not compile (unresolved `vr_proto::{frame, limits, marker, msg, ProtoError, PROTO}`).
- Green: `cargo test -p vr-proto` → codec 33 passed, golden 4 passed.
- Mutation red proofs (`qa-artifacts/R2/red.log`): M1 direction check off → `direction_rules_per_kind` FAILED; M2 decode-time list bound off → `hostile_list_lengths_fail_before_allocating` FAILED (`Bound("Response::Deleted")` vs `Decode`); M3 only the dropped-count cap off → still green (the window check also refuses, defence in depth); M3b both pre-marker checks off → `noise_up_to_the_cap…` and `a_megabyte_of_noise…` FAILED. Each file restored by `cp` from the copy; `cmp frame.rs / limits.rs / marker.rs: identical` (copies deleted afterwards).
- Coverage of the brief: per-field bound test `every_field_bound_row_is_tested_at_and_past_its_limit` (each of the 66 rows at its limit, one past, and the rule's edge cases; also asserts the peer-side frame of the bad value is refused on decode; a row without a test fails); `bound_table_names_are_unique_and_lists_match_the_contract`; hostile input 100k cases per decoder (50k random streams with random chunking + 25k random bodies behind a valid header + 25k mutated golden frames), each also asserting the per-thread allocation peak ≤ 8 × MAX_BODY (2 MiB; SEC-R6's literal bound 2 × 16 MiB is a compile-time assert above it); `worst_case_bodies_stay_under_the_allocation_cap` (measured worst 606212 bytes); `oversized_length_is_refused_before_reading_the_body` (header only, < 4 KiB allocated for a `u32::MAX` length); SEC-R7 exhaustive variant test `server_to_client_messages_are_answers_and_stream_events_only` (no `_` arm); `codec_source_has_no_panicking_calls` (no `.unwrap()`, `.expect(`, `panic!(`, `unreachable!(`, `todo!(`, `unimplemented!(`, `unsafe ` in src) plus the clippy denies; marker tests (strict line, exact 38-byte read, MOTD + fake frames + wrong-nonce marker + cut-off marker at chunk sizes 1/3/38/39/40/4096, 64 KiB accepted / +1 refused, 1 MiB noise refused with < 13 KiB held, nonce not in Debug); golden bytes for all 24 requests, 15 responses, 21 errors, 6 events, the remaining Fs/Stat/Program/Expect/PtySig variants, every simple frame, VRC1 line and VRS1 marker.

## Commands run (final, trimmed)
- `run-heavy.sh cargo test -p vr-proto` → exit 0
  - `Running tests/codec.rs … test result: ok. 33 passed; 0 failed … finished in 36.89s`
  - `Running tests/golden.rs … test result: ok. 4 passed; 0 failed`
- `cargo clippy -p vr-proto --all-targets -- -D warnings` → `Finished dev profile` (no warnings)
- Guard as written, `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (clippy part via `run-heavy.sh`): `fmt exit 0`, `clippy exit 0`, `Finished dev profile … in 1m 02s` (only the known cargo `unused dependency` notes from R1's scaffolding; full log `qa-artifacts/R2/guard.log`)
- `run-heavy.sh cargo build --workspace` → exit 0, `Finished dev profile … in 31.43s` (guard map for `Cargo.toml`)
- `rule-checks.sh related-tests R2` → 63 files; the vr-proto ones (codec.rs, golden.rs, golden/*.txt) ran above; the rest are listed only because `Cargo.toml` changed, which the profile's guard map covers with the full guard + workspace build.
- Golden files written once: `VR_PROTO_BLESS=1 cargo test -p vr-proto --test golden` → 4 passed (after the code was final; rustfmt afterwards changed no wire bytes, golden test green).

## BASE-8 spot check: crates proptest added to Cargo.lock in R1 (crates.io `created_at`; R1 added them 2026-11-28 ~12:40)
| Crate | Published | Age at add |
|---|---|---|
| proptest 1.12.0 | 2026-10-10 | 49 d |
| **rand 0.10.4** | **2026-11-15 13:54** | **12 d 23 h — under 14 days** |
| rand_core 0.10.1 | 2026-04-13 | ok |
| rand_xorshift 0.5.0 | 2026-02-02 | ok |
| chacha20 0.10.2 | 2026-08-27 | ok |
| cpufeatures 0.3.1 | 2026-08-26 | ok |
| rusty-fork 0.3.1 | 2025-10-04 | ok |
| quick-error 1.2.3 | 2020-01-02 | ok |
| wait-timeout 0.2.1 | 2025-02-03 | ok |
| unarray 0.1.4 | 2022-11-30 | ok |
| borsh / borsh-derive 1.8.1 (via bit-vec) | 2026-08-26 | ok |
rand 0.10.4 is younger than 14 days. Not changed here (the brief asks to report). Fix for the leader: `cargo update -p rand --precise 0.10.3` (0.10.3 published 2026-09-20, not yanked; proptest 1.12.0 asks for rand 0.10). Dev-dependency only (proptest), not in any shipped binary.

## Deviations / interpretations (for review)
- Frame cap: the plan's 262144-byte body, not the threat model's 16 MiB (the plan as amended by the Proxy review keeps 0..=262144; stricter than SEC-R6, so both hold).
- Stream 0 is reserved for Ping/Pong; every other kind on stream 0 is a protocol error (the plan says client ids rise; it does not name 0 — R6 must start at 1).
- `Rel` also refuses empty components (`a//b`, trailing `/`), and `Path` must be absolute: stricter readings of "no leading `/`, no `.`/`..`" and "paths". Containment stays the helper's job.
- Fields marked * in the bounds table had no number in the plan (types it names without fields, or lists the plan bounds only through the frame); every one now has a row, as P-6 asks.
- `MarkerScanner::tail()` returns raw bytes; sanitizing (SEC-R10) is R6's job.
- Data frames and `Credit` amounts carry no semantic checks here (credit accounting, the 64-stream cap, unknown-stream and first-request-is-Hello rules are session rules for R5/R6).

## Out-of-scope issues noticed
- `GitRun.stdin` ≤ 1 MiB (plan) cannot be reached: a `Req` frame body is ≤ 256 KiB, so `encode` returns `Oversized` for stdin above ~256 KiB. R13/R19 should keep stdin under one frame or the plan should chunk it.
- rand 0.10.4 under 14 days (above).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| framing / bounded codec | capabilities.md, `grep -rn "postcard\|read_frame\|FrameDecoder" crates` | new — nothing in the repo frames bytes; postcard (R1 dep) does the body encoding |
| hex for the nonce | `grep -rn "fn hex" crates` | new 10-line helper in marker.rs (vr-proto has no deps beyond serde/postcard/thiserror; adding a hex crate is not worth it) |
| vr-fs / vr-search / vr-core shapes | `crates/vr-fs/src/tree.rs`, `crates/vr-search/src/{lib,project}.rs`, `crates/vr-core/src/watch.rs` | mirrored as wire types (vr-proto depends on none of them) |
| Added to capabilities.md | — | vr-proto section (frame, msg, limits, marker, golden files) |
Edit methods: Write for new files, Edit + `perl -pi -e` for changes, rustfmt on own files; no python.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | own changes: `Cargo.toml` (one line) + `crates/vr-proto/**` (`git status --short`); notes/capabilities are team files |
| BASE-2 | pass | contract per plan + Proxy review (D32 shape, DirBatch, Root.dev/ino, Agent Claude/Codex); interpretations listed above for review |
| BASE-3 | pass | tests written first (compile red), plus mutation red proofs M1/M2/M3b in `qa-artifacts/R2/red.log` |
| BASE-4 | pass | trimmed output above; logs in `qa-artifacts/R2/` |
| BASE-5 | pass | tests, workspace clippy and build via `run-heavy.sh`; nothing left running |
| BASE-6 | pass | English code/comments; comments explain why |
| BASE-8 | pass | R2 adds no dependency or version (Cargo.lock unchanged); proptest pinned `=1.12.0` (49 d); spot check found rand 0.10.4 (added by R1) at 12 d 23 h — fix command above for the leader |
| BASE-9 | pass | every peer input bounded and validated at decode (`check_header`, `from_body` + `Bounded::check`, `de_list`); no secret in errors (`ProtoError` holds kinds/field names), `Nonce` Debug redacted (`nonce_is_not_printed_by_debug`) |
| BASE-10 | pass | ran `cargo test -p vr-proto` (the related set) + guard + workspace build per guard map; no other suites |
| BASE-11 | pass | no checkout/restore/stash/reset; mutations undone with cp + cmp |
| BASE-14 | pass | all commands foreground with `run-heavy.sh` timeout; no waits/loops |
| BASE-15 | pass | no process stopped; none started in background |
| BASE-16 | pass | `## Reuse` above; capabilities.md updated |
| BASE-17 | pass | nothing installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at 12:43, progress lines per step (times from `date`) |
| BASE-22 | pass | `VR_PROTO_BLESS` env var follows the repo's `VR_*` prefix (`VR_IDE_STATE_DIR`, `VR_SERVER_GRACE_MS`) |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | guard line as written, both parts exit 0 (above) |
| BASE-38 | pass | `rustfmt --edition 2024` only on the 7 own files |
| BASE-46 | pass | final test/guard runs after the last code change (rustfmt) |
| BASE-51 | pass | `cmp crates/vr-proto/src/frame.rs …: identical`, same for limits.rs and marker.rs (twice) — `qa-artifacts/R2/red.log` |
| COST-1 | pass | heavy commands via `run-heavy.sh` |
| COST-3 | pass | no polling |
| COST-8 | pass | Write for new files, Edit / `perl -pi -e` for edits, no python |
| COST-9 | pass | nothing left running |
| COST-10 | pass | `rule-checks.sh related-tests R2` run (63 files; see Commands) |
| COST-13 | pass | throwaway files only in `qa-artifacts/R2/` |
| COST-15 | pass | goldens written once, after the code was final |
| COST-16 | pass | test/guard output to logs, only summaries read |
| AC-R22 | pass (contract part) | oversized frame / unknown kind / pre-marker noise over the cap → `ProtoError` without panic: `oversized_length…`, `unknown_kinds…`, `noise_up_to_the_cap…`, 100k-per-decoder proptests; errors carry no peer bytes (`ProtoError` variants). Path-not-beneath-root and "one notice" belong to R10/R6 |
| SEC-R5 | pass (proto part) | `marker_after_noise_fake_frames_and_a_wrong_nonce_is_found`, `noise_up_to_the_cap_is_accepted_and_one_byte_more_is_not`, `a_megabyte_of_noise_fails_with_bounded_memory`, `read_start_line_takes_exactly_the_line`; 15 s timeout is R6 |
| SEC-R6 | pass (proto part) | 100k proptest cases per decoder with allocation ≤ 2 MiB (≪ 2 × 16 MiB); `worst_case…` 606212 B; per-field table test; `codec_source_has_no_panicking_calls` + clippy denies; 64-stream cap is a session rule (R5/R6), constant `MAX_STREAMS` here |
| SEC-R7 | pass (proto part) | `server_to_client_messages_are_answers_and_stream_events_only` (exhaustive match), `direction_rules_per_kind`, `from_frame_rechecks_direction` |
| SEC-R16 | pass (contract part) | `Response::Root { root, real, dev, ino }`, `Welcome.{uid, install_id}` in the contract and golden bytes (`Res.Root`, `Res.Welcome` lines); the fence itself is R21 |

n-a: BASE-7 (no commit in this task) · BASE-12 (no other repository) · BASE-13 (no untracked file deleted except own throwaway copies in qa-artifacts/R2; no shared environment) · BASE-20 (nothing removed) · BASE-21 (no secrets handled) · BASE-23 (one entry path per API; both decoders — blocking `read_frame` and incremental `FrameDecoder` — are tested, `incremental_decoder_matches_blocking_reader`) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared data) · BASE-28 (no third-party code) · BASE-29, BASE-40, BASE-41 (no browser, outward write or login) · BASE-31 (no containers) · BASE-32 (decisions kept: D32 shape, D36 Q8 16 MiB in `MAX_FILE`, D41 16 PTYs; nothing contradicts them) · BASE-33 (no other system) · BASE-34 (no blocked step) · BASE-35, BASE-36 (no UI / user rule touched) · BASE-37 (no runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test-runner settings changed) · BASE-43 (no access rule) · BASE-44 (no fake adapter flow) · BASE-45 (AC-R22 text is in `01_spec-remote.md`) · BASE-47 (no computed value fixed) · BASE-48 (no machine state claimed) · BASE-49 (no unknown program run) · BASE-50 (not a verifier) · COST-2, COST-4 to COST-7, COST-11, COST-12, COST-14, COST-17 to COST-21 (no UI, browser, e2e, audit, CI, deploy or sign-off in this task)

DONE R2
