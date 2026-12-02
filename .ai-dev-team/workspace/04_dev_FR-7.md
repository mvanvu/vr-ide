# FR-7 notes — install.rs flake (NoSsh instead of BadDir)

Tools available: Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch, SubagentHandback.

## Root cause
`Host::with_padding` copied tests/bin/fake-ssh into each temp dir with `fs::copy` (opens a write
handle). Test threads fork in parallel; a fork between open and close leaks the write handle into
a child, and `exec` of that file fails with ETXTBSY, which the product maps to `RunFail::Spawn` ->
`ConnectError::NoSsh`. The product is right; the test is wrong. Seen in 3 tests
(unsafe_folders, missing_parent_of_nested_setting, cancel_during_upload).
A second, separate race: `install_cancel_during_upload_stops_ssh` cancelled as soon as the first
bytes were piped, possibly before fake-ssh wrote upload.pid -> "upload pid" expect failed.

## Fix (crates/vr-remote/tests/install.rs only)
- symlink the fake ssh instead of copying it (no write handle, no ETXTBSY; fake-ssh uses dirname $0).
- cancel callback waits (deadline-bounded condition wait, no sleep) until upload.pid exists.

## Proof (8 busy loops + binary with --test-threads=16, scripts in qa-artifacts/FR-7/)
- Before: 3 failing runs / 30 (NoSsh x2 tests, upload pid x2).
- After symlink only: 1 / 30 (upload pid).
- After both fixes: 0 / 40.
- `cargo test -p vr-remote` whole via run-heavy: lib 66, fetch 21, fs_conformance 51, git 17,
  install 30, pty 16, search 18, session 50, testkit 6 — all passed.
- Guard as written: `cargo fmt --all --check` OK; clippy --workspace --all-targets -D warnings OK.
- Residual (not changed): `remote_path` extras still write+exec scripts (same theoretical ETXTBSY
  window); not seen in 70 loaded runs.
- Nothing left running (busy loops killed by the script, timeout-bounded).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff is crates/vr-remote/tests/install.rs only (`git diff --stat`: 1 file) |
| BASE-2 | pass | no contract touched; product NoSsh mapping left as is |
| BASE-3 | pass | flake seen failing first: qa-artifacts/FR-7/loaded.sh 3/30 failing runs, then 1/30 after step one, 0/40 after both fixes |
| BASE-4 | pass | trimmed output above: whole `cargo test -p vr-remote`, fmt, clippy |
| BASE-5 | pass | final whole-package test and clippy ran through run-heavy.sh; repro loops were my own timeout-bounded runs |
| BASE-6 | pass | code, comments and notes in English |
| BASE-7 | pass | no commit made |
| BASE-10 | pass | related test = install binary, then whole vr-remote package as the brief requires |
| BASE-11 | pass | no stash/checkout/restore/reset; `git merge master` was already up to date |
| BASE-14 | pass | final long runs were background tasks; repro loops were timeout-bounded foreground runs with no sleep polling |
| BASE-15 | pass | busy loops were `timeout 600` children killed by loaded.sh via `kill $(jobs -p)`; no pkill/killall |
| BASE-16 | pass | no new helper built; reused existing `symlink` import and `Host` helpers (no capability to add) |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes written, with progress recorded; file at $TEAM_WS/04_dev_FR-7.md |
| BASE-24 | pass | no git index/history command run (no add/commit) |
| BASE-25 | pass | guard as written: `cargo fmt --all --check` OK and `cargo clippy --workspace --all-targets -- -D warnings` OK |
| BASE-38 | pass | `rustfmt --edition 2024 crates/vr-remote/tests/install.rs` on my file only |
| BASE-51 | pass | no mutation or debug edit of project files; only the final fix applied |
| COST-1 | pass | final test and clippy via run-heavy.sh |
| COST-2 | pass | developer ran only related tests plus the whole package the brief demanded |
| COST-3 | pass | no sleep loops; the pid-file wait is a deadline-bounded condition wait in the test |
| COST-5 | pass | busy loops stopped by loaded.sh; no servers/browsers started |
| COST-8 | pass | edits via Edit tool and perl -pi -e, no python heredoc edits |
| COST-9 | pass | nothing left running (loops timeout-bounded and killed, run-heavy finished) |
| COST-13 | pass | scripts in $TEAM_WS/qa-artifacts/FR-7/ (loop.sh, loaded.sh, bin.txt) |
| COST-16 | pass | test output was filtered with grep/tail before reaching context |

n-a: BASE-8 (no dependency change) · BASE-9 (no input boundary or auth touched; test-only change) · BASE-12 (nothing written outside the repo except team files) · BASE-13 (no untracked file deleted) · BASE-17 (no SDK/tool installed) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new named resource) · BASE-23 (single entry path) · BASE-26 (no rewrite) · BASE-27 (no shared data written; temp dirs only) · BASE-28 (no third-party code) · BASE-29 (no signed-in browser) · BASE-30 (no records created) · BASE-31 (no containers) · BASE-32 (no decisions listed in the brief) · BASE-33 (no other system) · BASE-34 (no blocked step) · BASE-35 (no USER-n rules apply; no screens) · BASE-36 (no app scope) · BASE-37 (not a running-app defect) · BASE-39 (no schema) · BASE-40 (no outward writes) · BASE-41 (no credentials) · BASE-42 (no change to test parallelism settings; --test-threads=16 used only in my repro runs) · BASE-43 (no access rule) · BASE-44 (no client flow) · BASE-45 (no AC-n named) · BASE-46 (no runtime evidence needed) · BASE-47 (no computed value fixed) · BASE-48 (no machine state claimed) · BASE-49 (no program usage inferred) · BASE-50 (verifier-only rule) · COST-4 (no sign-off run) · COST-6 (no audit) · COST-7 (no API data/DOM reads) · COST-10 (the one changed file is a test binary that is its own related set; whole package ran) · COST-11 (no e2e) · COST-12 (leader rule) · COST-14 (no CI) · COST-15 (no goldens) · COST-17 (no images) · COST-18 (no doomed run) · COST-19 (no qc measurements) · COST-20 (no re-check of named cases) · COST-21 (qc rule) · COST-22 (leader rule)

## Quick pass
Review minors fixed in crates/vr-remote/tests/install.rs (master merged first: already up to date):
1. The pid wait now needs non-empty `upload.pid` content and uses `park_timeout(1 ms)` with a 10 s deadline instead of `yield_now`.
2. The `remote_path` extras (mkdir full-disk stub, uname FreeBSD stub) are now committed scripts (crates/vr-remote/tests/bin/fake-mkdir-full, crates/vr-remote/tests/bin/fake-uname-freebsd) linked into the remote PATH, never written at test time; this closes the ETXTBSY window.

Proof: loaded repro (8 busy loops, --test-threads=16) 0 failing runs / 40. `cargo test -p vr-remote` whole via run-heavy: lib 66, fetch 21, fs_conformance 51, git 17, install 30, pty 16, search 18, session 50, testkit 6, doctests 0, all ok. Guard as written: fmt OK, clippy Finished clean. Nothing left running.

### Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff: tests/install.rs plus two committed stub scripts under tests/bin/ |
| BASE-2 | pass | no contract touched |
| BASE-3 | pass | loaded repro 3/30 failing before the first pass; 0/40 now (qa-artifacts/FR-7/loaded.sh) |
| BASE-4 | pass | whole-package test, fmt and clippy results above |
| BASE-5 | pass | whole-package test and clippy via run-heavy.sh |
| BASE-6 | pass | English code, comments, notes |
| BASE-7 | pass | no commit |
| BASE-10 | pass | install binary first, then whole vr-remote |
| BASE-11 | pass | no stash/checkout/reset; git merge master: already up to date |
| BASE-14 | pass | final runs were background tasks; no sleep polling |
| BASE-15 | pass | busy loops are timeout-bounded children killed by loaded.sh; no pkill |
| BASE-16 | pass | reuses symlink import and Host helpers |
| BASE-18 | pass | no sub-agents |
| BASE-19 | pass | notes file kept with progress |
| BASE-24 | pass | no git index/history command |
| BASE-25 | pass | guard as written: fmt --all --check OK; clippy --workspace --all-targets -D warnings clean |
| BASE-38 | pass | rustfmt --edition 2024 on install.rs only |
| BASE-42 | pass | no change to test parallelism settings |
| BASE-51 | pass | no mutation or debug experiments |
| COST-1 | pass | run-heavy.sh for final test and clippy |
| COST-2 | pass | related tests plus the whole package the brief required |
| COST-3 | pass | no sleep loops; the pid wait is a deadline-bounded park_timeout condition wait |
| COST-5 | pass | busy loops stopped; nothing else started |
| COST-8 | pass | Edit tool and perl -pi -e |
| COST-9 | pass | nothing left running |
| COST-13 | pass | scripts in qa-artifacts/FR-7/ |
| COST-16 | pass | outputs filtered before reaching context |

n-a: BASE-8, BASE-9, BASE-12, BASE-13, BASE-17, BASE-20, BASE-21, BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, COST-4, COST-6, COST-7, COST-10, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22 (test-only flake fix: no dependency, schema, UI, browser, container, credential, outward write, CI, golden, qc or leader activity)
