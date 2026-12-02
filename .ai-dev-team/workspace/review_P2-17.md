# Review P2-17 (code + security)

Reviewer: dev-team reviewer (read-only). Scope: `git diff master...team/p2-17` (14 files, +878/-22),
dev notes `04_dev_P2-17.md`, ACs AC-O1 / AC-O8 / AC-O12, SEC-O6 / SEC-O12 / SEC-O13, USER-2 / USER-5.
I read the code and ran nothing. The developer's results (full lib 2102 passed, remote_guard 11,
vr-config, fmt, clippy) are taken as reported.

## Verdict: CHANGES REQUESTED (one Medium, small fix)

The security properties hold: answer routing, limits, sanitising, remote refusal and the viewer
refusal. One correctness gap needs fixing before merge: a board created by the forced import never
gets the orchestrator's one-time reconcile (M1). The Low items can go in the same pass or later.

## Checklist

| Check | Result |
|---|---|
| SEC-O12: the answer reaches only the asking session | OK. The dialog is bound to `DialogAction::TeamAnswer { id }` (`commands/dialog.rs:144`). `AskBook::answer` (`orch/tools.rs:1205`) needs `a.to == AskTarget::User`, so an `ask_leader` question cannot be answered from the UI. Ids are monotonic (`st.next`) and never reused, so an id kept in an open prompt cannot hit a later question (`answer_gone` path, tested). `collect` hands the answer only to `a.session == session`. The answer goes through `plain(text, MAX_ANSWER)` and stays a string that never becomes a tool call. |
| 1 open per session, 10 per hour | OK. Unchanged in `AskBook::ask` (`orch/tools.rs:1241`). Only the visibility moved to `pub(crate)`. The UI adds no path that bypasses `ask`. |
| SEC-O6: shown text through safe_text | OK. Ask line: `ui/orch_board.rs` `ask_line` → `sanitize` plus newline flattening, used on both render paths. Prompt label: `sanitize` on `from` and the question (`commands/team.rs` `answer`). Notice row: `from` sanitised (`orch/runtime.rs:985`). Orch notices: `sanitize(&n)` (`orch/runtime.rs:967`). Import errors: `sanitize(&e.to_string())`. Feature names are limited to `[A-Za-z0-9-]` by `board_names`. Stalled pid is a `u32`. Tests cover hostile ESC / U+202E / C1 / BEL in the question and in a notice. |
| `a` on the Board tab | OK. Handled inside `board_tab::handle_key`, which already takes every key while the view is shown (`ai/mod.rs:2083`), so `a` never reaches a session. `[ai]` context bindings run first and none is a bare letter. It only acts while a question is shown; otherwise it is swallowed as before. The Agent sub-pane gets keys first. |
| ctrl+f11 free and sent | OK. It is in no keymap table (only `keymap.toml:105`) and not on REMOVED_V2. The F11 exclusion in the old USER-5 no longer applies under the rewritten USER-5 (2026-11-28 12:04). The desktop list in `docs/keymap.md:287` does not include it. The vr-window maps NamedKey::F11 + ctrl (`vr-window/src/input/key.rs`), and crossterm decodes `ESC[23;5~` for `--tui`. Unique-binding test present. See L3 for the Board-view gap. |
| Forced import cannot clobber runtime fields / no viewer | OK. When a JSON exists, `import_markdown` → `sync_locked(true)` → `diverged_locked` → `reimport`, which keeps runtime fields and pids by row ID. With no JSON there is nothing to clobber. Viewer: refused in `import_board` (`Role::Viewer`) and again in `import_boards` (`self.lock.clone()?`), and `BoardStore::import_markdown` itself requires an owner. Tested. |
| Remote refusal and place audit | OK. `place_table.rs` has rows `team.import_board` / `team.answer` → `TEAM_BOARD` LocalOnly, plus a defensive `is_remote()` early return and `// place: local-only` comments. The remote_guard sweep walks the registry. `place_remote_window_refuses_team_import_board_and_team_answer` covers the command, the key and the answer. `orch/runtime.rs` is on LOCAL_STATE, so MARKED is unchanged. |
| UI tick does not block | OK for the tick. Each tick drains with `try_recv`, takes the AskBook mutex briefly in `refresh_ask` (`collect` waits on a Condvar that releases it) and drains Vecs. No lock is held across I/O. The import itself blocks on the workspace flock on the UI thread (L2). |
| vr-config test fixes | Legitimate. `keymap.toml` on master already binds `"ctrl+f1" = "remote.connect"` (R28d), and `app_tests.rs:737/749` already reflect that. The fix removes `ctrl+f1` from REMOVED_V2 and adds `remote.connect` to KEYSET_V2 / KNOWN. That aligns the test with the shipped keymap and weakens no assertion. |
| Tests | Good coverage: registration and key, import in the orchestrator, viewer refusal, no team folder, event → one notice → escaped ask line, answer routing (worker cannot collect, leader collects once, ask_leader untouched), closed-meanwhile, runtime drain, `02_tasks-main.md` skipped, idempotent import, remote refusal, light/dark ask line. Gaps: L4. |

## Findings

### M1 (Medium): a board created by the import is never reconciled
`crates/vr-ide/src/orch/runtime.rs:489-497` (`import_boards`, the `None =>` branch).
`open_boards` (`runtime.rs:521`) reconciles every board it opens once per lock. It only scans
`board-*.json`, so a markdown-only board with rows "in progress" can only be opened through
`import_boards`, which pushes it into `self.boards` without `reconcile()`. From then on
`open_boards` skips it, so it is never reconciled in this lock's lifetime. `in_progress()`
(`store.rs:319`) counts `running` / `review` / `qc` / `fix` / `merging` too, so a forced import can
bring in `running` rows with no pid (the import starts with `pids: BTreeMap::new()`). Those are
exactly the stale rows `reconcile` exists to pause (AC-O12). They then stay `running` with no
process, which can hold file overlap and `max_agents` in `next_ready` and shows a phantom running
agent.

Fix: after a successful import of a new board, call `b.reconcile()` and push its notices as
`open_boards` does. `reconcile` leaves an `in progress` row with no pid alone (AC-O10), so the
existing test (T1 stays `in progress`) still holds. Add a test with a `running` row in the
markdown.

### L1 (Low): the new-board open drops every open notice, not only the refusal
`crates/vr-ide/src/orch/runtime.rs:491` `b.take_notices();`. This discards the expected
`ImportRefused` notice. It also discards any other notice from `BoardStore::open`, notably "JSON
not readable, moved aside" from `read_json_checked` when the import is the first opener of a
corrupt `board-<f>.json` (narrow window, before the 2 s `open_boards` pass). The unparseable
markdown notice is re-queued by `import_markdown`, so only the set-aside notice is lost. Keep the
notices that are not the `ImportRefused` one, for example by filtering on the message text or by
having the store skip that notice under `explicit_import`.

### L2 (Low): the import blocks the UI thread on the workspace flock
`crates/vr-ide/src/orch/runtime.rs:482/489-492`. `import_markdown` and `BoardStore::open` take the
blocking `self.lock()`, while the periodic pass deliberately uses `try_reload` so the UI never
waits behind a long tool write. The command is user-initiated and rare, the same trade-off
`open_boards` accepts, so this is acceptable. A busy notice instead of a freeze would be nicer.
Note only.

### L3 (Low, UX): ctrl+f11 does nothing while the Board view has the keys
`crates/vr-ide/src/ai/board_tab.rs:282` (`_ => {}` then `true`) together with `ai/mod.rs:2066-2083`.
Only `[ai]` bindings run before the Board view, and global bindings never do. So the import key is
swallowed in the very view whose notice says "run Team: Import Board". This is the same for the
other global keys, so it is pre-existing behaviour. Consider letting `team.import_board` (or
global bindings in general) through in the Board view, or say in `docs/keymap.md:87` that it works
from outside the AI panel / via f1.

### L4 (Low): test gaps
- No test that the drained `take_stalled()` produces the `team.stalled` notice
  (`orch_notices`, `runtime.rs:967`).
- No test that the import of an existing open board keeps runtime fields / pids (relies on
  store tests from an earlier task; acceptable).
- M1 needs its own test (see above).

### I1 (Info): import reports twice
When the markdown diverged from an open board, `import_boards` queues the store's "edited outside
vr-ide; re-imported as revision N" notice, which `orch_notices` shows on the next tick, and the
command also shows "main imported (revision N)". This is harmless but redundant.

### I2 (Info): disclosed scope
The changes to `commands/dialog.rs`, `place_table.rs`, `place_tests.rs`, `orch_board_tests.rs`,
`docs/keymap.md` and `vr-config/tests/config.rs` fall outside the row's Files. They are disclosed
and justified in the notes. Follow-ups the developer noted remain: `docs/team.md` should document
the import key and `a` / Team: Answer Question.

## Required before merge
- M1 (reconcile the newly imported board, plus a test).

L1-L4 are recommended and can go in the same pass.

## P2-17 re-check

Commit f928376 ("Reconcile an imported board, keep open notices, ctrl+f11 from the Board view,
stalled notice test"), read against the dev notes' "Quick pass". Read-only: no cargo, no git
writes. The developer reports 2104 lib tests, remote_guard 11, vr-config, fmt and clippy, all clean.

### Verdict: APPROVED (one cosmetic nit)

| Item | Result |
|---|---|
| M1 | Fixed. `orch/runtime.rs:507-531`: after a successful `import_markdown` of a newly opened board, `b.reconcile()` runs. It uses the same notice text and error path as `open_boards` and returns the post-reconcile revision. Because `reconcile` records the feature in `lock.reconciled`, it runs only once per lock. Test `import_boards_takes_rows_in_progress_and_needs_the_lock`: p2 with a `running` T1 → `paused`, notice "board p2: paused after a restart: T1", revision 2. main's `in progress` T1 stays (AC-O10). |
| L1 | Fixed. `runtime.rs:495-505`: only notices ending with the `ImportRefused` hint are dropped. The hint is derived from the error's own Display (`store.rs:134` "…; run Team: Import Board"), so it cannot drift from the text. Other open notices are kept. The same test covers a corrupt `board-p3.json` written after the start pass: the "not JSON" notice is kept and no refusal notice appears. |
| L3 | Fixed. `ai/board_tab.rs:253-266`: a global binding whose command starts with `team.` runs from the Board view. Other global keys are still swallowed, and the Agent sub-pane still gets keys first. The place table still refuses it in a remote window because `run_command` goes through the same path. Test `team_import_board_key_works_from_the_board_view` (ctrl+f11 imports, ctrl+p swallowed). `docs/keymap.md:87` updated. |
| L4 | Fixed. `stalled_workers_reach_the_notice_row`: one notice for a stalled pid, drained once. |
| L2 comment | Honest. The workspace flock is taken only inside single store operations (`store.rs` `lock()` callers: open, reload, import, create, reconcile, modify). It is released on return. The `update` / `update_with` closures in `merge.rs:168/273/406`, `lifecycle.rs:295/546` and `tools.rs:2397/2421/2443` are plain field edits. Git and heavy work happen outside the store calls, and `with_store` / `with_board` hold only the in-process handle, not the flock. No other code flocks the workspace dir: `heavy.rs` uses its own slot files, and the shell / py assets only mention `flock` in guard lists. |

### N1 (Nit): stale doc comment
`crates/vr-ide/src/orch/runtime.rs:450-454`: the `import_boards` doc still says a new board is
"opened and kept open, not reconciled (its rows keep the states the markdown gives them)". The
code now reconciles it. Reword it the next time this file is touched. This does not block the merge.

I1 (the import is reported twice) is left as it was, which is acceptable.
