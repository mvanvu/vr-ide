# MERGE-FRDISC
Conflict: crates/vr-ide/src/ssh_conn/lifecycle_tests.rs, one hunk at file end. Both sides appended tests sharing the trailing wait_closed + closing brace.
Resolution: kept FR-DISC test (closed with its own wait_closed + brace), then all FR-HELD content (GatedSets, helper_gate, held-secret tests). No logic changed, no duplicate helpers.
Tests: 649 passed, 0 failed, 2 ignored. Log: .ai-dev-team/workspace/qa-artifacts/MERGE-FRDISC/test.log. rustfmt --check clean; 0 markers.
