# M2 — Monitor collector (dev notes)

Worktree: .claude/worktrees/m2 (branch team/m2). Files: `crates/vr-ide/src/orch/mon_collect.rs`, `crates/vr-ide/src/orch/testdata/monitor/{leader.jsonl,subagent.jsonl,subagent.meta.json,hostile.jsonl}`, plus 3 added lines in the shared `crates/vr-ide/src/place_audit_tests.rs` (the `orch/mon_collect.rs` entry beside `orch/mon_store.rs`; the guard fails without it).

## Progress
- 2026-11-30 08:22 started; read plan rev 5 (M2 row, AC-M2, Architecture mon_collect), threat model (SEC-M2, SEC-M11), D114, USER-13, BASE incl. BASE-55, M1 mon_model.rs / mon_store.rs, monitor-scan.py.
- 08:40 fixtures written, shaped like real claude 2026-11 transcripts (user/assistant/attachment/api-request/file-history-snapshot entries, `subagents/agent-<id>.jsonl` + `.meta.json` with `agentType`); synthetic content, no user data. Public API with a stub body + 12 tests.
- red: `cargo test -p vr-ide --lib -- orch::mon_collect` on the stub → `test result: FAILED. 0 passed; 12 failed`.
- implementation written; green: `test result: ok. 12 passed; 0 failed`.
- fmt fixed on mon_collect.rs only (rustfmt on the file); clippy clean; full lib run found place_audit missing the new file → line added; full lib + remote_guard green.
- 09:15 `cargo clean --target-dir target-m2` (6.0 GiB removed). Done.

## Fix round 1 (review CHANGES_REQUESTED + M3 review items)
- [major] oversize decided by the line's own length (≥ LINE_BYTES = 4 MiB), never by the window left: `tail` keeps at most `window`, a line that does not fit the window but ends within the cap is left with a `<key>#wait` flag and costs no budget; waiting files are read first next pass (full window). Budget counts only kept bytes; bytes read and dropped come out of a separate SCAN_BYTES (16 MiB) per pass.
- owner check pinned per level: test-only `Owner.foreign` name hook; new test refuses one foreign file/folder under owned roots.
- worker tap carries typed `StreamLine` (Tool {name, input}); `StreamItem::from_event` maps a parsed stream event; text built by the shared `tool_text` (`Bash: git add -A`), never parsed back.
- `clean_line` replaces `display_line` for event text: control chars (ESC, NUL, C1, DEL), zero-width and BIDI characters dropped, blanks folded.
- new tests: shared budget, long subagent line behind a busy leader, oversize subagent line behind a busy leader, MAX_EVENTS, MAX_SUBAGENTS, worker line contract, ESC-split secret, foreign file per level.
- green: `orch::mon_collect` → `test result: ok. 20 passed; 0 failed`.
- red (BASE-51 experiment): file copied to `.vr-team/workspace/qa-artifacts/M2/mon_collect.rs.orig`; mutations reintroducing the old behaviour (budget charged by window, oversize only on a full window, no wait flag, plain uid check without the per-name hook, MAX_EVENTS/MAX_SUBAGENTS caps off, `display_line`, untyped worker text) → `FAILED. 8 passed; 12 failed` (all 8 new tests among them); restored with `cp` from the copy, `cmp` identical (no output). Then rustfmt on the file.
- fmt --check clean; clippy -D warnings exit 0; `--test remote_guard` `ok. 11 passed`; full lib: `2160 passed; 6 failed` on a loaded machine (649 s) — blame, git, heavy, watchdog, remote_ai, remote_lifecycle timing tests, not mine; rerun of those + place_audit: all pass except `remote_ai_server_session_reads_no_local_account_state` (fake server PTY "waiting for FAKE ready", passed in round 0's full run; no app/remote code in this diff) — reported as not mine (BASE-10). place_audit all pass.
- 11:40 `cargo clean --target-dir target-m2` (6.0 GiB).

## Fix round 2 (re-check major: unbounded probe read)
- `tail`: the probe read is capped by the scan bytes left (`min(window, scan)`); the dropped part of every read (the bytes after the last newline, or the whole read without a newline) is charged to `scan`; with `scan` at 0 a file that has new bytes is marked `#wait` without being read. Every byte read is now kept (≤ PASS_BYTES for transcripts) or dropped (≤ SCAN_BYTES), and `Counts.read` reports the total.
- the subagent `.meta.json` is read only when its transcript gave lines, with the meta cap at 4 KiB (was 64 KiB on every pass).
- new test `many_waiting_files_never_read_more_than_the_caps_in_one_pass` (busy leader + 12 waiting 2 MiB lines; every pass `counts.read ≤ PASS_BYTES + SCAN_BYTES`, every file read in the end).
- red (copy `qa-artifacts/M2/mon_collect.rs.r2`, scan cap on the probe and wait-on-zero-scan removed): `pass 0 read 24116105 > 20971520`, `FAILED. 0 passed; 1 failed`; restored with `cp`, `cmp` identical.
- green: `orch::mon_collect` `ok. 21 passed`; fmt --check clean; clippy exit 0; lib (skip remote_ai_server_session_reads_no_local_account_state, fails on master per coordinator) `2162 passed; 4 failed` timing tests in other modules (ai_switch, blame, tools agents, remote_lifecycle) under load, rerun `ok. 4 passed`; remote_guard `ok. 11 passed`. `cargo clean` 6.0 GiB.
- ESC request from the M3 review: already handled in round 1 (`clean_line`, no `display_line` left; test `control_characters_are_dropped_so_secrets_stay_whole` turns `gh\x1bp_` + 36 chars into `ghp_…`).
- Security: no command changed modes, owners, links, env or permissions; no check loosened in the final code (the probe read is now tighter).

### Security accounting (leader request)
- Commands changing modes, owners, links, env or permissions: none. Outside the worktree: only `mkdir -p .vr-team/workspace/qa-artifacts/M2` and the `.orig` copy there (main repo team folder), plus these notes. Symlinks are created only inside test tempdirs by the tests.
- Checks loosened in the final code: none. NOFOLLOW, regular-file/dir kind, per-level owner check, PASS_BYTES (kept bytes), FILE_PASS_BYTES, MAX_SUBAGENTS, MAX_EVENTS, TAP_CAP and the 500/300-char caps are all in place. Added: SCAN_BYTES (16 MiB/pass) bounds bytes read and dropped (skip and line-end scans), which round 0 did not bound separately. The `Owner.foreign` hook is `#[cfg(test)]` only.
- Temporarily loosened: the red-proof mutations above (owner check, caps, budget) existed only for one test run and were restored from the copy, verified with `cmp`.
- Test assertion changed: the 50 MB test bound per pass went from `≤ PASS_BYTES` to `≤ PASS_BYTES + SCAN_BYTES` because skipping an oversize line now scans without keeping (the kept bytes stay ≤ 4 MiB); the test still requires the line skipped, counted once, and the next line read.

## Design
- `collect(&Sources, &Cursor) -> Collected {events, cursor, notes, counts}`: pure over its inputs, never stores a cursor (test: same input cursor → identical result). The runtime (M6a) commits `Collected.cursor` after the digest is written.
- Transcripts: `<history>/<slug(canonical repo)>/<session>.jsonl` + `<session>/subagents/*.jsonl`; session id validated (`[A-Za-z0-9-]{1,64}`), subagent names validated; every component opened with O_NOFOLLOW, fstat kind and owner checked; 4 MiB per pass across all transcripts. Port of `entries`: user/says/tool/result/error lines, `Agent[<type> model=<model|None>]`, results capped at 150 chars, all text via `stream::display_line` (sanitized one line, 300 chars). Actor of a subagent: `<agentType>#<9 chars of id>` (no whitespace). Unknown entry types and non-JSON lines are counted; known non-content types are skipped quietly.
- Byte-offset tails cut at the last newline (a line still being written waits). A line longer than a whole pass window is counted `oversize` and skipped across passes with a `<key>#skip` cursor flag; a file shorter than its cursor is read from the start with a note.
- Worker streams / outcomes: `Tap<T>` bounded queue with `(epoch, seq)` in the cursor; items lost to the cap are counted and noted; another epoch reads from the start. Outcomes: heavy exit (124 wall, 75 no slot), merge gates passed/failed, ask_user/ask_leader (counted).
- Board: per-row fingerprint `(status code << 32) | rounds` in the cursor (`board.row:<id>`), so a restart diffs from the stored cursor alone: added / status old → new / rounds / removed; same revision → nothing; 512 rows cap.
- Team files: `.vr-team/user-rules.md`, `.vr-team/workspace/{decisions.md,rule-violations.md,notes-<feature>.md}`, 512 KiB per file per pass.
- Missing or refused sources: one note each, never an error.
- Out of scope / for later rows: claude shortens very long project slugs (it adds a hash); the slug here is the plain `monitor-scan.py` rule. M6a/M6b wire the taps and sources.

## Reuse
| Need | Looked in | Result |
|---|---|---|
| sanitize + cap one line | orch/stream.rs | reused `display_line` |
| feed item type | orch/stream.rs | reused `Feed`, `FeedKind` |
| row id check, status parse | orch/board.rs | reused `valid_id`, `Status` |
| date → unix secs | ai/usage.rs | reused `days_from_civil` |
| cursor type | orch/mon_model.rs | reused `Cursor` |
| no-follow fd opens | orch/mon_store.rs (private fns) | new — store's helpers are private and return store errors; same pattern |

## Evidence
- `cargo test -p vr-ide --lib -- orch::mon_collect`: `test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 2159 filtered out`
- `cargo fmt --check`: clean (no output)
- `cargo clippy -p vr-ide --all-targets -- -D warnings`: `Finished dev profile` exit 0
- `cargo test -p vr-ide --lib --test remote_guard` (includes place_audit): lib `ok. 2158 passed; 0 failed; 13 ignored`; remote_guard `ok. 11 passed; 0 failed`
- every command run through run-heavy.sh with `CARGO_TARGET_DIR=<worktree>/target-m2`, `--manifest-path` to the worktree.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: mon_collect.rs, testdata/monitor/**, +3 lines in place_audit_tests.rs (needed by the guard) |
| BASE-2 | pass | uses mon_model::Cursor unchanged; no M1 type changed |
| BASE-3 | pass | 12 tests failed on the stub (0 passed; 12 failed), pass after |
| BASE-4 | pass | Evidence section |
| BASE-5 | pass | all cargo runs via run-heavy.sh; nothing left running |
| BASE-6 | pass | English code, comments and notes |
| BASE-9 | pass | session id/file names validated before use as path parts; no-follow + owner checks; caps |
| BASE-10 | pass | related tests + the guard's lib/remote_guard runs only |
| BASE-11 | pass | no stash/checkout/reset |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | this file from the start, a line per step |
| BASE-24 | pass | no git index command |
| BASE-25 | pass | fmt --check, clippy -D warnings, lib tests incl. place_audit, remote_guard all passed |
| BASE-38 | pass | rustfmt only on mon_collect.rs |
| BASE-54 | pass | own target dir target-m2, cleaned with cargo clean |
| BASE-55 | pass | all collection decisions (caps, skip, routing of sources, actor naming) in code; no model involved |
| AC-M2 | pass | resume/cursor/pure/caps/missing-source tests |
| SEC-M2 | pass | symlink, foreign owner, 50 MB line, hostile ESC/BIDI/fake header tests |
| SEC-M11 | pass | per-pass caps: 4 MiB transcripts, 512 KiB per file, tap cap, 512 rows, 20k events |

n-a: BASE-7 (no commit; leader commits) · BASE-8 (no dependency) · BASE-12, BASE-13, BASE-17, BASE-20, BASE-21, BASE-22, BASE-26..BASE-31, BASE-33, BASE-36, BASE-37, BASE-39..BASE-44, BASE-47..BASE-53 (no such work in this task) · BASE-14 (heavy runs in background, turn ended while waiting) · BASE-15 (stopped no process) · BASE-18 (no sub-agents) · BASE-23 (one entry: `collect`) · BASE-32 (D114 / USER-13 kept: code decides) · BASE-34 (no blocked step) · BASE-35 (USER-13 held) · BASE-45 (AC-M2 is in the plan) · BASE-46 (no runtime evidence needed) · COST (single opus task, related tests only)
