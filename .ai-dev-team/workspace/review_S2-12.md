# Review S2-12 — dialog widgets (commit ded7cc30, diff 63a5f941..ded7cc30)

Reviewer (opus). Modes: code + security (SEC-S2-8, SEC-S2-17) + design QA against UI spec v2 (S3, S4, S9, Components, §F).

## Findings

[major] crates/vr-ide/src/ui/dialog.rs:1565-1568 — REAL-12: the invalid mark `!` is cut off for 12-cell labels
Scenario: the label is drawn into `label_w - 1` = 13 cells. `"Start folder" + " !"` is 14 cells (en), and so is
`"Cụm mật khẩu" + " !"` (vi Passphrase, §I f_passphrase). Example: Save with Host invalid and Start folder `~/x`. Host
gets the focus and its message. Start folder should show `!` after its label (S3-c), but it draws `Start folder `
with no mark. The user gets no sign the field is wrong until they fix Host and Save again. The existing test only
checks the 4-cell `Port !`.
Fix: always keep the mark. Truncate the label text to `label_w - 2` cells and draw `" !"` after it, letting the mark
use the gap cell: e.g. `let lw = if f.invalid { label_w } else { label_w - 1 }` with the label part clipped to
`label_w - 2` before `" !"` is added. Add a test to `form_errors_mark_and_clear_on_edit`: `fields[8].invalid = true`
at 80×24 → `find(&t, "Start folder !")` is Some, and the same for a 12-cell label like `Cụm mật khẩu`.

[minor] crates/vr-ide/src/ui/dialog.rs:451-455 (with :442, :517) — the guard's start button depends on builder order
Scenario: `guarded()` stores `start: self.selected` when it is called. If an owner (S2-15) writes
`ConfirmDialog::new(..).guarded(0, ..).starting_on(1)`, `start` is 0 (= accept). Line 517 then makes Enter on
[Accept] always Pending, so S4 can never be accepted by keyboard. This fails safe, but S4 is broken and nothing
points to the cause.
Fix: in `starting_on`, also set `guard.start` when a guard exists (or have `guarded` take the start index). Add a
test that uses the reversed order.

## Developer-declared choices
1. PartialEq/Eq dropped from PromptDialog/DialogWidget — accepted. Nothing compares them (check is green), and a
   secret field has no meaningful equality.
2. Guarded Left/Right stop at the ends, Tab/Shift+Tab wrap — accepted. It matches S4: from [Cancel], Right never
   reaches [Accept], and the hint "Left, then Enter" holds.
3. Guard also ignores Esc — accepted (S4: "every key and click is ignored"). Esc only cancels, so ignoring it for
   500 ms costs nothing.
4. No i18n keys; owners pass the texts — accepted. The keys are in §I and belong to S2-14/S2-15's files.
5. Wiring for S2-14/S2-15 — the API makes correct wiring possible: `_at(now)` entry points, `tick`/`next_wake`,
   `take_secret` by move, and `answer()` gets the widget by value. Pitfalls the S2-15 brief should name:
   (a) builder order (minor above).
   (b) Use one clock: `guarded`/`timing_out`/`tick` with `app.now()` and keys stamped when they are read via
   `handle_key_at`. The plain `handle_key` uses `Instant::now()`, so mixing the two breaks fake-clock tests and judges
   queued keys by when they are handled, not when they were typed.
   (c) Without `tick` in the loop and a wake at `next_wake`, the 120 s timeout never fires. S2-15 needs a loop-level
   test.
   (d) Zeroize the pasted `String` in the app after `handle_paste` on a secret prompt or form field.
   (e) Call `take_copy_refused()` after every key for the `secret_no_copy` notice.

## Checks that passed (failure cases of the brief)
- The mask is a fixed 8 cells. The cursor is at 0 when empty and at 8 otherwise, so it never shows the length.
- The buffer is reserved at `MAX_SECRET_LEN`. Pushes are capped, so it never grows. A paste over the cap adds nothing.
  `take` moves the buffer, `clear` zeroizes it, and drop zeroizes it through `Zeroizing`. `Debug` prints `***`, a
  `Clone` holds no value, and `Outcome::SubmittedSecret` carries no value.
- Enter on the start button never accepts. Each focus move restarts the guard. A key inside the guard is dropped,
  not delayed. A timeout result that names the guarded button becomes Cancelled.
- An unguarded confirm draws and answers as before (the only render change is behind `guard_running`).
- Tab order skips hidden rows (`order()` filters them, and `fix_focus` moves the focus off a hidden row). Scrolling
  keeps the focused field and its messages in view.
- S3 layout: inner 60, a 14-cell label column, `›` in the padding cell, a 46-cell input, a result line of up to
  2 rows, the [Test connection] … [Save] [Cancel] split, and a dim hint.

## Files read
- crates/vr-ide/src/ui/dialog.rs (diff; `wrap`, `LineInput::handle_key`, `ConfirmDialog::new`)
- crates/vr-ide/src/dialog_tests.rs (diff: helpers, s3_form, reallocation, layout, errors tests)
- crates/vr-ide/src/app.rs (Dialog, open_dialog, answer_dialog, key routing 1640-1680)
- crates/vr-ide/src/commands/dialog.rs (answer, reopen_with_error)
- crates/vr-ide/src/ssh_conn/model.rs (Secret::new)
- $TEAM_WS/04_dev_S2-12.md; 02_ui-spec-ssh2.md S3, S4, S9, Components, §I labels, §F; 02_threat-model-ssh2.md
  SEC-S2-8, SEC-S2-17; 02_tasks-ssh2.md row S2-12; decisions.md D-SSH2-4/5; user-rules.md USER-5/13/21

## Rule check S2-12
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-8 | pass | dialog.rs SecretInput: 8-cell mask, cursor 0 or 8, Backspace/Delete clear all, no cursor moves or undo, ctrl+c/x → CopyRefused (App spy test), buffer reserved and zeroized, Debug/Clone/Outcome carry no value; tests secret_* and form_secret_mask_hides_the_length |
| SEC-S2-17 | pass | starting_on(1) + guarded: 500 ms after open and after each focus move, key/click dropped, Enter on the start button never accepts, Accept dim; tick maps Chosen(accept) → Cancelled; tests host_key_* (builder-order hazard filed as minor) |
| REAL-12 | fail | `!` mark cut for 12-cell labels (Start folder en, Cụm mật khẩu vi), dialog.rs:1567 — major above |
| REAL (other) | pass | S3-a layout measured by form_draws_the_s3_layout at 80×24 and 160×48; S9 mask row; S4 guarded dim |
| EASE | pass | Enter = Save from any field, error at the field cleared by an edit with the typed text kept, focus shown by `›` and the cursor, not by colour alone |
| USER-5 | pass | no keymap key added; the keys are built into the widget (Tab/Enter/Esc/arrows), and copy/cut are refusals |
| USER-13 | pass | guard, timeout, mask, focus and hidden-row skipping are all decided in widget code |
| USER-21 | pass | test data are spec placeholders (web-prod, host.example, deploy, CANARY-PW-s2-12); local.md has no `## Private terms` list to grep with |

CHANGES_REQUESTED

## Re-check round 1 (4848194e)
Scope: `git diff ded7cc30 4848194e`, which changes ui/dialog.rs (+25/-6) and dialog_tests.rs (+111). I also read the
notes' "## Fix round 1" and the reused `ui::explorer::fit` (explorer.rs:248).

- [major] REAL-12 mark cut — **fixed.** An invalid label is now drawn as `fit(label, label_w - 2) + " !"` in
  `label_w` cells. `fit` returns at most `width` cells, ending in `…` when it cuts, so the mark is always visible. A
  valid label keeps the round-0 text and width (`label_w - 1`), so valid rows and the input column (x0+14) do not
  move. Test `form_mark_shows_after_every_label_length` covers 80 and 60 cols, valid and invalid rows, and both
  12-cell labels with their inputs at x0+14; at 30 cols it shows `Start fold… !`. The notes say it was red on
  ded7cc30 and 53 dialog tests now pass. With room 0 (label column < 2, only on a screen about 8 cells wide) nothing
  is drawn, which is acceptable.
- [minor] builder order — **fixed.** `starting_on` now also sets `guard.start`; `until`, `accept` and `span` are
  untouched, so the guard still counts from `guarded(.., now)`. Test `host_key_guard_start_ignores_builder_order`
  runs the before, after and twice orders, and they give identical outcomes. From Cancel, Enter cancels and
  Left → (after the guard) Enter accepts; Enter on the start button never accepts.
- Nothing new broke. SEC-S2-8 code paths are untouched. The SEC-S2-17 change is limited to `start`, and the Enter rule
  at :517 behaves the same in every builder order. No other render or key path changed.

## Rule check S2-12
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-8 | pass | SecretInput code unchanged in 4848194e; round-0 evidence stands |
| SEC-S2-17 | pass | dialog.rs starting_on sets guard.start only; host_key_guard_start_ignores_builder_order |
| REAL-12 | pass | dialog.rs label closure: invalid = fit(label, label_w−2)+" !" in label_w cells; form_mark_shows_after_every_label_length |
| REAL (other) | pass | valid rows unchanged (label_w−1, input at x0+14); form_draws_the_s3_layout unchanged |
| EASE | pass | every invalid field shows its `!` mark at 80, 60 and 30 cols |
| USER-5 | pass | no key added |
| USER-13 | pass | mark and start decided in widget code |
| USER-21 | pass | new test data: spec labels and placeholders only |

APPROVED
