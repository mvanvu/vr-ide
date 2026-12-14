
## Quick pass 1
- Cause: no source defect. The shared target dir (MERGE-S2-9b/target) had a vr-ide test binary with CARGO_MANIFEST_DIR baked to the other tree, so the audit scanned that tree's unmarked askpass.rs (line numbers 496/501 vs 498/503 here). The fr-audit askpass.rs has all 18 lines marked `local-state`, matching the MARKED row (18).
- Fix: touched crates/vr-ide/src/lib.rs and place_audit_tests.rs to force a rebuild of vr-ide in this worktree; no file content changed.
- Results: `cargo test -p vr-ide --lib place_audit` 22 passed, 0 failed; `cargo check -p vr-ide --all-targets` ok; no files modified, so rustfmt n/a.
- Left: none. Note for the leader: reusing a target dir across worktrees needs a touch of vr-ide sources, or the path-baked tests read the wrong tree.
