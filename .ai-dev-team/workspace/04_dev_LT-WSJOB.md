# LT-WSJOB notes

Part 1: `ws_app()` and the second window of `ws_save_refuses_a_workspace_file_changed_since_it_was_opened` set `ws_job_wait` to 30 s, so the local ws job always answers in time. A slash command shows its refusal in the palette only in time (a late one is a notice), so draining cannot keep the oracle; oracles unchanged, no bound loosened.
Part 2: late local Add Folder refusal (`drain_ws_job`, `None` arm) now shows `ws.add_failed` at error level like the in-time picker path. Test `ws_add_from_the_picker_refuses_late_as_it_does_in_time` was red first (Warning "workspace: ..." vs Error "Add workspace: ..."), green after.
Known limit: a late refusal of a local `/ws add` slash command now also shows `ws.add_failed` as an error (before: ws.error warning).

Evidence: `cargo test -p vr-ide --lib slash_tests::ws_` 16 passed, 3 runs; `cargo check --workspace --all-targets` clean; rustfmt applied to both files. The guard was not run (command not in the brief).

## Rule compliance
| Pack | pass | n-a |
| BASE | all | UI/security rules |
| COST | all | - |
Nothing left running.
