# Review DC6 (0634806) — opus, saved by the leader (reviewer has no write tool)
CHANGES_REQUESTED: 4 major, 7 minor/low.
1. [major] commands/cleanup.rs:884-890 — ctrl/alt chords pass to the keymap and edit the hidden document under the view (ctrl+d/x/v/z/l). Fix: editable_doc() None while cleanup::shown, or swallow edit.* chords; test ctrl+d in edit mode under the view.
2. [major] ui/cleanup_view.rs:150-170 — no age column (plan §3); cat::Item has no age. Fix: add age: Option<u64> to Item (engine) and show it.
3. [major] commands/cleanup.rs:48-50, 604-623 — confirm dialog names at most 6 default-unchecked items (+N more); spec/D129 says every. Test cleanup_view_dialog_names_every_default_unchecked_item_the_user_checked asserts the cap.
4. [major] docs/cleanup.md:37-40, :48; docs/commands.md:267-268 — project rows described as always blocked (code: unblocked cargo_targets auto-checked, removed by move-aside; only blocked rows uncheckable); `s` described as stopping after the current item (it TERMs the child).
5. [minor] ui/cleanup_view.rs:202-231 — status/progress drop "up to" for estimates; use the ask_confirm/summary estimate logic.
6. [minor] commands/cleanup.rs:787, cleanup_tests.rs:983 — running fixture forces [x] the product never shows (Ended sets checked=false); blocked_* snapshots identical to list_* — show a result glyph, align the fixture, assert the cursor row or drop duplicates.
7. [minor] ui/cleanup_view.rs:366-370, 406 — at 80x24 key help vanishes and no "↓ n more" cue.
8. [minor] ui/cleanup_view.rs:281-285, 267 — empty state shows an active "Clean selected…" and "0 selected · 0 B"; hide Clean with no checkable rows.
9. [low, CWE-117] commands/cleanup.rs:1107-1120 — plan line logs item.key/label unescaped; use cat::display or the engine's escape.
10. [minor] commands/cleanup.rs:910-916 — Esc during scan drops the view while its thread holds run.lock; reopening says another cleanup runs. Keep the worker until it ends or say "finishing the last scan".
11. [minor] BASE-16 — clip_start duplicates welcome.rs clip_left / palette.rs keep_end; pass_ctx re-implements cleanup/mod.rs local_roots.
Verified safe: removal only via CleanupRun Chosen(0), modal dialog, exact items, TOCTOU dev/ino checks, run lock, LocalOnly, USER-5, BASE-23, D177 welcome fit. remote_guard: no alarm expected; if it alarms, add "cleanup" to OWN_STATE.
