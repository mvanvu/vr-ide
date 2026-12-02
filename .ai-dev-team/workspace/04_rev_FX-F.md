# Review FX-F (commit 12f263e on a68c8b2) — reviewer opus, saved by the leader (reviewer has no write tool)

Verdict: APPROVED. No blocker or major findings. The `.ssh` scan mask hides only the accessor method name; the rest of the line is still scanned; pinned by forget_code_scan_still_finds_a_dot_ssh_path. Oracle not loosened.

## Findings
- [minor] remote_forget_tests.rs:381–383 — vi check of forget_in_use_notice_names_both_reasons passes even if a reason is dropped ({dir} contains "vr-ide"). Fix: dir without vr-ide (e.g. /opt/h) and assert both vi reason phrases, or assert_eq the whole vi string.
- [minor] remote_forget_tests.rs:349–350 — mask `places.ssh(` also matches receivers ending in `places`; anchor on `app.places.ssh(` / `app.places.ssh_mut(`.

## Notes
- Merge condition: place_audit_tests.rs MARKED row ("remote/forget.rs", "local-state", 4) owed (sent to FX-R).
- Untracked *.snap.new in the fx-f worktree are not in the commit.

## Rule check FX-F
| Rule | Status |
|---|---|
| Test oracles never loosened | pass |
| BASE-51 | pass |
| D126/D215 | pass |
| D213 | pass (vi test weak — minor 1) |
| Place audit markers | pass (row owed) |
| Uninstall $HOME refusal unchanged | pass (red proof mut_vr_remote.log) |
