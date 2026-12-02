# GFX-B: latency harness fix

## Cause
`App::open_path` opens a file tab in read mode (crates/vr-ide/src/app.rs:1114-1148, `sync_mode`: `v.edit = d.path.is_none() && !d.read_only`, so only untitled buffers start in edit mode, D145). In read mode `App::editor_doc_mut` (app.rs:1098-1101) returns None for a plain letter and only shows a hint, so the 'x' keys sent through `event_loop::step` never edited the 5k-line document. The assert at tests/cleanup_latency.rs:374 caught this correctly.

## Fix
crates/vr-ide/tests/cleanup_latency.rs, `Typist::new`: call `app.enter_edit_mode()` (public, app.rs:1168; it runs `sync_mode` first so the first step does not reset the mode) right after `open_path`, plus an assert that `app.edit_mode()` holds. The sanity assert on the screen stays. The measurement is unchanged: `event_loop::step` + TestBackend + real Throttle.

## Check
`run-heavy.sh cargo check --workspace --all-targets`: Finished, no errors (USER-20: no cargo test; the gate re-runs the latency test). rustfmt --check on the changed file: clean.

## Rule compliance
| Rule | Status |
|---|---|
| BASE-11 | pass (no git write) |
| BASE-24 | pass (nothing staged) |
| BASE-37 | pass (the gate's exact failure: keys not reaching the buffer, fixed at its cause) |
| COST-8 | pass (Edit/Write only) |
| USER-20 | pass (one queued cargo check, no cargo test) |

Nothing left running.
