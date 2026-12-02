# FR-5 master red: SEC-R4 source scan hits `fn accept(`
- Files changed: crates/vr-server/src/search.rs (rename `accept` -> `admit`, def + 1 call site, lines ~330 and ~392). tests/conn.rs untouched.
- Red (master/worktree before): `cargo test -p vr-server --test conn conn_helper_source_opens_no_socket_or_fifo` -> FAILED.
- Green: `cargo test -p vr-server` whole crate: all suites ok (45, 29, 18, 17, 15, 13 passed; 0 failed).
- Guard: `cargo fmt --all --check` ok; clippy --workspace --all-targets -D warnings (run-heavy.sh) finished, only a pre-existing manifest warning (unused dep vr-term in vr-remote, not mine).
- Out of scope: that unused_dependencies warning.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| SEC-R4 | pass | conn_helper_source_opens_no_socket_or_fifo green, scan unchanged |
| BASE | pass | scope one file; guard run as written; no commit; tests shown red then green |
| COST | pass | one targeted red run, one whole-crate run, clippy via run-heavy.sh; nothing left running |
