# Review S2-14 — Connection form S3 (Add/Edit)

Diff: `git -C .worktrees/s2-14 diff 910949e7 ab8f8dae` (9 files, commit ab8f8dae). Reviewer: opus. Mode: code + security + design QA against S3.

## Findings

[major] crates/vr-ide/src/commands/ssh_form.rs:901-904, 962-996 — SEC-S2-9: replacing a saved secret leaves it in the keyring while the entry says none is stored
Scenario: Edit an entry that has a saved password, binding unchanged, type a new password, Save. `overwritten` is true, so no delete runs. The entry is rewritten with `has_password = false` (`kept` is false because the field was touched). Then `secrets.set` fails (unlock prompt dismissed → `Locked`, or `Timeout`). The keyring still holds the old password, but the store flag says there is none, and the text says "Saved without the password". From then on `had(Password)` is false, so a later host/user/port/sign-in Edit never deletes that secret (the S3-b rule), the form never shows "saved", and only Remove clears it. A second path has the same root cause: `set` succeeds and `set_secret_flag` fails (l.985). The secret is stored but the flag is false, and the line `save_failed` ("Not saved: the connection list could not be written") is wrong, because the entry was written.
Fix: drop the `overwritten` exception and delete whenever `had(kind) && !kept(kind)`, before `store.save` (the order S3-b states). On a `set_secret_flag` failure, call `secrets.delete(&conn.id, kind)` as a best effort and show `save_secret_failed`. Add tests with a spy store whose `set` fails, and one whose flag write fails. Each test asserts that `holds(id, kind)` equals the stored flag.

[minor] crates/vr-ide/src/commands/ssh_form.rs:883-1003 — Save runs the keyring calls on the UI thread (deviation 4)
Scenario: on a locked keyring the window freezes for up to 30 s, or up to ~15 s when the Secret Service does not answer (2 deletes + 1 set at 5 s each). During that time no "Saving…" line shows and terminal panes stop updating. Keys queue up and act after Save returns, for example an Esc that lands on the explorer.
Fix (for the user to decide): (a) accept it and note it in the UI spec; (b) move delete/rewrite/set to a worker that shows a `Saving…` line in the result row and has the buttons off (about one small task).

[minor] crates/vr-ide/src/commands/ssh_form.rs:276-318 — BASE-16: `port_of` / `identity_of` / `conn_of` copy store.rs `port_value`, the `key_file` `~/` expansion and the `Valid` build
Scenario: the SEC-S2-9 binding comparison (`binding_differs`) relies on these copies reading the draft exactly as `Store::save` does. They match today, but a later change to the store (trim, a different expansion) would silently stop the delete on a binding change.
Fix: expose one `store::resolve(draft, home) -> Result<SavedConnection-like, Vec<Problem>>` in store.rs (an S2-7 file, so it needs a leader grant) and use it for both the Test entry and the binding comparison.

[minor] crates/vr-ide/src/commands/ssh_form.rs:1006-1025 — after a partial Save, the form is now an Edit but still has the "Add SSH Connection" title
Fix: in `reopen_as_edit`, set `form.dialog.title` to `form_edit_title` with the sanitized saved name.

[minor] crates/vr-ide/src/commands/ssh_form.rs:800-805 — `ok.user` / `ok.host` reach the result line without `safe_text::sanitize`
Scenario: the user comes from `ssh -G` (the ssh_config `User`), which the `Target` rules do not check. The name and the host-key hint are sanitized; these two values are not.
Fix: sanitize both before `tf`.

[minor] crates/vr-ide/src/ssh_form_tests.rs:837-839 — the 80×24/60 check `row.chars().count() <= cols` is always true on a `TestBackend`
Fix: assert on what must show (the keys hint row and the focused field after scrolling), or leave the fit check to qc's measured pass and remove the line.

Note (not this diff's code): "Start folder !" (en) and "Cụm mật khẩu !" (vi) fill all 14 label cells, so the `!` touches the input with no gap cell (ui/dialog.rs:1570-1577, the S2-12 widget). Fix in dialog.rs: cut the label to `label_w − 3` cells.

Deviations: (1) `FormState{open, requests}`: accepted, because `Saved` must outlive the closed form. (2) 8 new i18n keys: texts accepted; the leader adds them to UI spec §I. `save_failed` is misused on the flag path (see the major). (3) The shared `st_*` texts with `fail_text`: accepted, and S2-13 must reuse them. (4) Keyring calls on the UI thread: minor above. (5) `Saved` after a secret-write failure with the form left open as Edit: accepted, once the major and the title minor are fixed.

## Files read
- crates/vr-ide/src/commands/ssh_form.rs (whole, new)
- crates/vr-ide/src/ui/ssh_form.rs, app.rs (diff hunks plus route_key/handle_paste/route_mouse context), event_loop.rs (paste), ssh_conn/mod.rs, lib.rs (diff)
- crates/vr-ide/src/i18n/ssh/en_form.toml (whole), vi_form.toml (new keys)
- crates/vr-ide/src/ssh_form_tests.rs (binding, fit and mark tests)
- crates/vr-ide/src/ui/dialog.rs (SecretInput, FormDialog key/paste/secret API, label render), ui/mod.rs (overlay order)
- crates/vr-ide/src/ssh_conn/store.rs (validate, port_value, key_file), model.rs (SecretStore, TestOk), secret_store.rs (kind impls)
- $TEAM_WS: 04_dev_S2-14.md, 02_tasks-ssh2.md (S2-14 row), 02_ui-spec-ssh2.md (S3 a–f, §U, §F, §I), 02_threat-model-ssh2.md (SEC-S2-3, 6–10), 01_spec-ssh2.md (AC-2, 4, 11), decisions.md (D-SSH2-19), review_S2-12.md (wiring notes)

## Rule check S2-14
| Rule | Status | Evidence |
|---|---|---|
| AC-2 | pass | Add defaults (Port 22, Default sign-in, placeholders) ssh_form.rs:153-160, 200-244. Save writes the entry, then stores the secret bound to `conn` (l.920-965). Test add_saves_entry_then_password_bound_to_it |
| AC-4 | pass | Form part only: Test validates (l.740), queues `FormRequest::Test` with a zeroized copy, drops a stale form id (l.791) and shows the S3-d line. The dialog itself belongs to S2-15/S2-19 |
| AC-11 | pass | A binding change deletes the secret before the rewrite (l.899-919). Test binding_change_deletes_secret_before_rewrite covers host, port, user, auth and key file. The set-failure gap is filed under SEC-S2-9 |
| SEC-S2-3 | pass | `validate` (`store::check` plus the secret rules) runs before any keyring or store call (l.892). `Store::save` re-checks under its lock. Messages are fixed texts; the name is sanitized |
| SEC-S2-6 | pass | The store line follows `secrets.kind()` (l.492-508). With no store, a Password/passphrase Save is refused (l.533-548). Store errors map to fixed texts |
| SEC-S2-7 | pass | `RunKeyring` gives the "kept until vr-ide closes" warning line (l.503) |
| SEC-S2-8 | pass | The secret lives only in `SecretInput` or a `Secret`. `copy_secret` moves it out and back (l.775-782). `Form` Debug is non-exhaustive. `clear_secrets` runs on close. The paste String is zeroized (event_loop.rs:324). Copy is refused with a notice |
| SEC-S2-9 | fail | Major above: a replaced secret survives a failed `set` (or a failed flag write) with its flag false, so later binding Edits never delete it |
| USER-13 | pass | Code decides the defaults, store line, binding drop and delete order; no model call |
| USER-21 | pass | `git diff … \| grep -i -E -f <private terms>`: 0 hits. Test data uses host1.example / deploy / web-prod |
| USER-22 | n-a | Nothing removed |
| Design S3 (REAL-12) | pass | Layout per S3-a/b/d/f: buttons Test left / Save, Cancel right, keys hint, store footer, connected note on top, warning note under the secret, `✓`/`✗` result line with the root line, Discard on [Keep editing]. Minors: title after a partial Save; mark flush (S2-12 widget) |

CHANGES_REQUESTED

## Re-check fix 1 (762b7885)

Diff: `git -C .worktrees/s2-14 diff ab8f8dae 762b7885` (8 files). Reviewer: opus. Scope: the earlier findings, D-SSH2-25 and the changed lines only.

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| [major] SEC-S2-9 replaced secret outlives a false flag | fixed | `run_save` (commands/ssh_form.rs): every `had && !kept` secret is deleted before the rewrite (no `overwritten` exception); the rewrite claims the typed secret (`has_* = kept \|\| typed`), so set-then-flag-write can no longer fail; a refused `set` clears the flag; an unsure one (Timeout/Other) deletes first and keeps the flag (`held`) when that delete fails; a failed flag clear leaves the flag on with nothing stored. Traced against secret_store.rs: the keyring worker runs jobs in order, so the delete after a timed-out `set` runs after that write finishes, or is abandoned and returns Timeout (`held = true`). Process death after the claim leaves flag-on/no-secret (safe side). Tests: replaced_secret_never_outlives_its_flag_when_set_fails (refused / no answer / stored-then-late), unsure_set_whose_delete_fails_keeps_the_flag, stored_secret_is_flagged_even_when_the_file_breaks_after_set, refused_set_with_an_unwritable_file_leaves_no_secret; each red in r1_mutA/B/C (checked in the logs) |
| [minor] keyring calls on the UI thread | fixed (D-SSH2-25) | worker thread + `FormState.saving`; key/paste/mouse return early while saving; `poll` takes `saving` once; `close` leaves `saving` alone, so a written entry is still reported (`Saved`) and a replaced form is not touched (form-id check). save_runs_off_the_ui_thread_with_a_saving_line (gated spy; red with Save on the UI thread, r1_mutB). The form has no close path while saving (input blocked; `open_form` has no caller in S2-14) |
| [minor] BASE-16 copies of the store reading | fixed | `store::resolve` (store.rs) used for the Test entry and `binding_differs` (digest of `secret_store::binding`, which has no name, so the cleared name is safe). resolve_reads_a_draft_as_save_writes_it (red in r1_mutA) |
| [minor] title after a partial Save | fixed | `reopen_as_edit` sets `form_edit_title` with the sanitized name; partial_save_retitles_the_form_as_edit (red in r1_mutB) |
| [minor] `ok.user` / `ok.host` unsanitized | fixed | `safe_text::sanitize` on both; test_result_user_and_host_are_sanitized (red in r1_mutB) |
| [minor] always-true fit assert | fixed | the frame's right edge is checked on every row, plus the keys hint; red with frame `inner_w+2` (r1_mutB) |
| Note: dialog gap cell | fixed | ui/dialog.rs: every label drawn in `label_w-1`, invalid label cut to `label_w-3` + " !"; form_mark_shows_after_every_label_length, invalid_mark_on_every_label_en_vi assert the gap cell (red in r1_mutA) |

Secret handling in the changed lines: the typed secret goes into `SaveJob` as a `Secret` (zeroized on drop, also when the spawn fails or the worker returns early); `StoredSecret` is dropped right after `set`; `SaveJob` has no Debug; `SaveOutcome`/`Saving` Debug hold no secret; the field is emptied with `zeroize` on SecretFailed and wiped by `close` on Written.

### New findings

[minor] crates/vr-ide/src/commands/ssh_form.rs:772 — a test result that lands during a Save replaces the "Saving…" line
Scenario: click [Test connection] (only Test goes off), then press Enter in a field: Save starts, "Saving…" shows, all buttons off. The test answer arrives through `show_test_result`, which keeps the buttons off but overwrites `dialog.result` with "✓ Connected as …". For the rest of the Save (up to ~30 s on a locked keyring) the form shows a test result with every button off and no sign that a Save runs; `apply_save` fixes it at the end.
Fix: in `show_test_result`, when `app.ssh.form.saving` is set, keep the "Saving…" line (append the test line under it, or drop it). Or refuse Save while `testing`. Add one test that delivers a test result while a gated Save runs.

## Files read
- fix diff (all 8 files)
- crates/vr-ide/src/commands/ssh_form.rs (had/kept/uses, copy_secret, close, open_form, reopen_as_edit context)
- crates/vr-ide/src/ssh_conn/secret_store.rs (binding, SecretServiceStore call/serve/run, KeyringStore set/delete), model.rs (StoreError, Secret)
- crates/vr-ide/src/event_loop.rs (background_pass, poll_interval), app.rs (route_key order)
- $TEAM_WS: review_S2-14.md, decisions.md (D-SSH2-25), 04_dev_S2-14.md "## Fix round 1", qa-artifacts/S2-14/r1_mutA/B_summary.log, r1_mutC.log, r1_final_test.log

## Rule check S2-14
| Rule | Status | Evidence |
|---|---|---|
| AC-2 | pass | Add writes the entry with the typed secret claimed, then `set`; add_saves_entry_then_password_bound_to_it (red without the claim, r1_mutB) |
| AC-11 | pass | every `had && !kept` secret deleted before the rewrite; binding via `store::resolve` + `binding`; binding_change_deletes_secret_before_rewrite, replaced_secret_never_outlives_its_flag_when_set_fails |
| SEC-S2-3 | pass | `validate` runs on the UI thread before the worker starts; `Store::save` re-checks; `resolve` is the store's own `validate` |
| SEC-S2-6 | pass | outcomes map to fixed texts (save_delete_failed / save_secret_failed with the store reason, save_busy/gone/full/failed); "Saving…" en+vi |
| SEC-S2-8 | pass | Secret in the job zeroized on every path; no Debug on SaveJob; field zeroized on SecretFailed; user/host and the retitle sanitized |
| SEC-S2-9 | pass | no stored secret under a false flag on: set refused, set unsure, unsure + delete fails, flag write fails, flag clear fails, delete fails (nothing written), process death after the claim; tests and red proofs above |
| USER-13 | pass | delete set, claim, clear and `held` decided in code (`run_save`) |
| REAL | pass | S3 title after a partial Save, gap cell before the mark, frame edge asserted; one minor above (Saving line replaced by a test result) |

APPROVED

## Re-check quick pass 1 (77191fa5)
Fixed. show_test_result now clears `testing`, sets `dirty`, and returns before touching `dialog.result`/`disabled` when a Save is running, so "Saving…" stays and the buttons stay off (the Save's start already disabled them). The non-saving path is unchanged (`buttons_off(testing=false, false)` equals the old value; `dirty` is still set once). The new test `test_answer_during_a_save_keeps_the_saving_line` would fail without the fix: the old code overwrote `dialog.result` with the test result line, so the `fx.result()` equality against the Saving line breaks. No other behaviour change in the diff. No new findings.

## Files read
ssh_form.rs (diff hunk), ssh_form_tests.rs (diff hunk)

## Rule check S2-14 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| AC-2 | pass | test-during-Save ends silently, Saving line kept, input ignored; covered by new test |
| REAL | pass | no visible state shows a stale test result over a running Save |

APPROVED
