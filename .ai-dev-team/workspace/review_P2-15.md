# Review P2-15 (restore team Board/Agent views)

Verdict: APPROVE. Blockers 0, majors 0, minors 1, nits 0.

Checked
- Stored data: `[view]` holds `kind` + `task` only (task skipped when empty); no path, token, handle or board data. OK.
- Old session files: `view` is `Option` with `#[serde(default)]`; the hostile/old-file test covers load. OK.
- Remote: `sanitize` sets `view = None` in the remote branch; `restore` hands the view out only via the saving keeper; `capture_view` and `restore_view` both return early on `is_remote()`. R29b [remote] rules untouched. OK.
- Missing task or board: Board opens plus one `session.view_missing` warn (tests for both). OK.
- Hostile task ID: `sanitized()` allows kind board|agent only; task <= 64 bytes, [A-Za-z0-9-_.]; the ID is only compared to board row ids, never used as a path. OK.
- Tests: `cargo test -p vr-ide --lib -- session restore orch_board orch_agent` via run-heavy.sh: 142 passed, 0 failed, 1 ignored. target-rev deleted.

Minor
- m1: `kind=agent` with empty task passes `sanitized` and just yields the notice; harmless, could be mapped to Board in `sanitized`.
