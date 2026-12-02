# Review S5 quick pass 1: APPROVED

No findings.

- Minor 1 (`At::on` doc): fixed. The doc in crates/vr-core/src/place.rs now names the second caller, `spawn_remote`, and says a path of another place gives `None`. It is doc only, with no behaviour change.
- Minor 2 (sentinel bound): fixed. In places.rs, `MAX_ID = u32::MAX - 1` and `reserve_id` asserts `next <= MAX_ID` before it increments. `UNNAMED_SERVER = PlaceId(MAX_ID + 1)` has a compile-time assert that it is above `MAX_ID`. No overflow is reachable: `next` reaches at most `u32::MAX`, and the following call is stopped by the assert. The signature is unchanged. `tab_place` maps the marker to the window place, so there is no regression.
- The bound test is red under mutation. It asserts the exact panic message "SSH place ids used up". A mutated `|| true` bound would panic with "attempt to add with overflow" in a debug build, and that fails the equality. The red proof in the notes matches (0 passed; 1 failed).
- The QC tests assert real behaviour. They check the place, the cwd and the server `$PWD`, including decoy paths that look like the other place's folder. The reload test passes because `foreground_command` returns `Idle` for any non-local place. That is a real guard, though it does not prove the server tab runs the sleep.
- `git diff master...HEAD | grep -nE '\|\| true|&& false'`: empty.
- B5: no behaviour change for a local-only window. The new code only changes `tab_place` and the per-place spawn, and local tabs still map to LOCAL. remote_guard 11/11 per the notes. I did not rebuild.
- USER-13: the bound and the place and folder choice are decided by code.

## Rule check S5 qp1
| Rule | Result |
|---|---|
| USER-13 | pass |
| SEC-S6 | pass |
| AC-S1 | pass |
| B5 | pass |
