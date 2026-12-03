# P1 Paste into terminal / AI session fails while vr-telex is on

Status: **BLOCKED P1** — the key-path defect is fixed and compiles; the paste failure seen on the
live machine has a second cause in the mouse handlers that task L1 owns, and nothing was verified
live (keys cannot be driven on the user's desktop without typing into their own session).

## Progress
- start: notes created, worktree .claude/worktrees/ws2-p1 (team/ws2-p1)
- 10:30 read: vr-telex key pipeline + IBus frontend, GNOME Shell 50.1 inputMethod.js, mutter 50.1 text-input/keyboard/events, winit 0.30.13 text-input, vr-window input, paste paths
- 10:30 live (read-only): running vr-ide is a Wayland client; X11 CLIPBOARD owner = vr-ide pid, content 1 byte
- 10:33 root cause analysis done; writing red tests + fix in crates/vr-window/src/input/ime.rs
- 10:36 tests written (vr-window ime tests, vr-ide ime_paste_tests), fix in ime.rs, rustfmt on the 3 files
- 10:37 the one `cargo check --workspace --all-targets`: exit 0, no warning; `cargo fmt --all --check`: rc 0; target dir removed

## Files changed
- `crates/vr-window/src/input/ime.rs` — a preedit sent again after a commit is recognised by the text the commit replaced, not only by the text committed
- `crates/vr-window/src/input/ime/tests.rs` — 4 tests (below)
- `crates/vr-ide/src/ime_paste_tests.rs` (new) — 2 tests: terminal tab, AI session
- `crates/vr-ide/src/lib.rs` — `mod ime_paste_tests;`
Not touched: `commands/terminal.rs`, `ai/mod.rs` (paste functions need no change; mouse handlers are L1's), vr-telex, system settings.

## How vr-telex delivers input (from its source, read-only)
- One daemon that speaks the IBus protocol itself (`crates/fe-ibus`); on this desktop GNOME Shell is its only client for native Wayland windows (text-input-v3 → Shell → IBus `ProcessKeyEvent`). No key grab, no uinput, no XIM (`crates/fe-xim` is a placeholder).
- Shell context = preedit editing (`ime-core/src/ime.rs` `Edit::Preedit`): each letter → `UpdatePreeditText`; every release, modifier and any key with ctrl/alt/super is answered "not handled" (`process_key`: `ev.state.intersects(Mods::COMMAND)` → `flush` + `pass`).
- A key that ends a word (space, punctuation, a chord such as ctrl+shift+v) → `CommitText(word)`, then a hidden preedit, then "not handled" (`fe-ibus/src/session.rs` `emit`: commit first, hide second). The committed word is the text shown, except for a word that is no Vietnamese syllable: then the keys typed are committed (`telex-core/src/lib.rs` `Composer::finish`: "úe" shown, "use" committed).
- ctrl+shift tapped alone toggles VI/EN; the V press spoils the tap, so ctrl+shift+v does not toggle.

## vr-ide side
- Window mode: winit on Wayland (running pid 95035: fd 3 → `/run/user/1000/wayland-0`), `set_ime_allowed(true)`; `ImeInput` (vr-window) turns `Ime::Commit` into one key press per character and drops every key that arrives while a preedit is shown. Clipboard: arboard over X11 through Xwayland (pid 95035 fd 11 → `@/tmp/.X11-unix/X0`).
- Paste: `ctrl+shift+v` → `commands/terminal.rs::handle_key` / `ai/mod.rs::handle_key` → `app.clipboard.get()` → `paste()` → `encode_paste`. No middle-click paste and no menu paste exist.
- `--tui`: the host terminal owns ctrl+shift+v and the input method; vr-ide gets `Event::Paste` (bracketed paste is enabled, `frontend.rs:154`) → `App::handle_paste`. Nothing of vr-telex reaches vr-ide's code on that path.

## Root cause 1 (fixed here): a preedit mutter sends again after a commit is taken for a new composition
- mutter 50.1 `src/wayland/meta-wayland-text-input.c` (tag 50.1): `commit_text` (l. 277) sends `preedit_string(NULL)` + `commit_string` at once but leaves its own `preedit.string`; `clutter_input_focus_send_done` (l. 168) sends `preedit.string` again with every `done` while it is not NULL; it becomes NULL only when the input method's hide is handled (`set_preedit_text`, l. 295). winit 0.30.13 (`wayland/seat/text_input/mod.rs`, `Done`) reports that `done` as `Ime::Preedit("")`, `Ime::Commit(word)`, `Ime::Preedit(old preedit)`.
- `ImeInput` ignored that re-sent preedit only when it equalled the text committed. For a word vr-telex commits as typed keys ("úe" → "use", "tét" → "test": English words typed in Vietnamese mode, the usual case in a terminal and in a prompt) the two differ, so vr-ide showed a composition that no longer existed and dropped the keys that followed until the clearing `done` — the paste chord or the space that ended the word.
- Fix: the commit remembers the preedit it replaced; a preedit that repeats the committed text **or** the replaced preedit within the existing 20 ms window, with no key since, is the stale copy.
- Limits of this finding: by the same mutter source a key the input method passed on flushes the pending `done` first (`meta_wayland_text_input_update`, l. 897–915), so the key should follow the clearing `done`; the order "key before the clear" is the one the existing test `a_stale_preedit_after_a_commit_does_not_swallow_the_next_key` records from this desktop. It needs the paste chord to end a word still being composed, so it cannot explain a paste that fails every time.

## Root cause 2 (NOT fixed: mouse handlers, task L1): a click copies the clicked character
- `commands/terminal.rs::handle_mouse` (`MK::Down(MB::Left)` sets a one-cell selection; `MK::Up` → `copy_selection`) and the same code in `ai/mod.rs`: a plain click on a non-blank cell of a program without mouse reporting puts that one character on the system clipboard. Clicking a terminal tab or an AI session to focus it — the step before pasting — replaces what the user copied; ctrl+shift+v then pastes one character.
- Live evidence, read-only, 10:28: the X11 CLIPBOARD is owned by the running vr-ide and holds one byte:
  ```
  $ python3 -I qa-artifacts/P1/clip_owner.py
  CLIPBOARD: owner window 0x1000000 pid 95035      # /usr/bin/vr-ide --session
  PRIMARY: owner window 0x400004 pid 9326          # gnome-shell (a Wayland owner)
  $ xclip -o -selection clipboard -t TARGETS      # arboard's target list
  UTF8_STRING  text/plain;charset=utf-8  text/plain;charset=UTF-8  TARGETS  SAVE_TARGETS
  $ xclip -o -selection clipboard | wc -c  → 1 ; od -c → "?"
  ```
  "?" is the first character of Claude Code's footer "? for shortcuts", under its input box.
- This does not depend on vr-telex. Proposed change, for whoever owns the handlers (3 lines in each `copy_selection`, outside `handle_mouse`):
  ```rust
  // A press and release on one cell is a click (it focuses the panel), not a selection:
  // copying its one character would replace what the user copied to paste here.
  if sel.anchor == sel.head {
      app.terminal.selection = None; // app.ai.selection in ai/mod.rs
      return;
  }
  ```
  Red test for it (terminal_tests.rs; the same with an AI session): set the clipboard to "copied elsewhere", `click(&mut app, area.x + 2, area.y + 1)` on the fake grid's `ls --color` line, assert the clipboard is still "copied elsewhere" and `app.terminal.selection.is_none()`. Suggested criterion for the spec: "AC-P3: a click (press and release on one cell) in a terminal tab or AI session leaves the clipboard unchanged; a drag still copies."

## Ruled out (by source)
- ctrl+shift+v with nothing composed: vr-telex answers "not handled" with no action; GNOME Shell re-emits the key (`inputMethod.js` `notify_key_event`), mutter sends the event's own modifier state before it (`meta-wayland-keyboard.c` `maybe_update_modifiers_from_event`). The key reaches vr-ide as without an input method.
- Clipboard read through Xwayland: `src/x11/meta-x11-selection.c` has no focus rule; `xclip` read the clipboard while a Wayland window had the focus.
- Paste encoding: `vr_term::encode_paste` passes every character through (UTF-8), only line breaks and ESC are changed.
- No error of the input method in the user journal (`journalctl --user -b`: no "Error processing key on IM").

## Repro
- **not verified live.** The machine has no tool to type keys (no xdotool / ydotool / wtype), and this agent runs inside the user's own vr-ide: an injected ctrl+shift+v would paste into their session.
- Instead: `a_paste_chord_that_ends_a_telex_word_goes_out_once_after_the_word` feeds the sequence above into `ImeInput`. Red on the old code for the case ("úe" → "use", hide after the key): the old guard compared the re-sent preedit "úe" with the committed "use" (`ime.rs` old l. 122–124), kept it as a composition and `key()` returned nothing for the chord. Not run (USER-20): the red and green proofs are the gate's.
- Manual check for the user (key path): 1. vr-telex in Vietnamese mode; copy `xin chào` with the keyboard (editor: select, ctrl+c), open a terminal tab with ctrl+` and run `cat`. 2. Type `use` (shown as `úe`, underlined) and, without a space, press ctrl+shift+v, then Enter. 3. The line reads `usexin chào`, once.
- Manual check for the user (click, shows root cause 2 today): 1. Copy any text in another app. 2. Click on a letter inside a terminal tab or on the `?` of Claude Code's footer in an AI session. 3. ctrl+shift+v pastes that one character instead of the copied text.

## Tests for the gate
| Test | Proves |
|---|---|
| vr-window `input::ime::tests::a_paste_chord_that_ends_a_telex_word_goes_out_once_after_the_word` | AC-P1 key path: for "việt" and "úe"→"use", in the three orders of mutter's hide (with the commit, before the key, after the key) the app gets the word's presses, then ctrl+shift+V once (red before the fix: "úe"→"use", hide after the key) |
| vr-window `…::a_space_that_ends_a_telex_word_is_typed_once_after_the_word` | AC-P2: same matrix with space; the next word composes again |
| vr-window `…::the_replaced_preedit_shown_again_later_is_a_new_composition` | AC-P2: the guard ends after 20 ms or at a key |
| vr-window `…::a_preedit_the_ime_dropped_earlier_is_not_what_a_later_commit_replaced` | only the preedit cleared with the commit counts as replaced |
| vr-ide `ime_paste_tests::a_paste_after_a_composed_word_reaches_the_terminal_once` | AC-P1 terminal tab: word + ctrl+shift+V → `use` + "dán tiếng Việt" once, unchanged (real `/bin/sh`, `cat`) |
| vr-ide `ime_paste_tests::a_paste_after_a_composed_word_reaches_the_ai_session_once` | AC-P1 AI session: the same through an echo agent |
Related set for the gate: `cargo test -p vr-window input::ime::` and `cargo test -p vr-ide ime_paste_tests::` (existing: `terminal_tests::paste_goes_to_the_terminal_bracketed_when_the_program_asks` covers `Event::Paste`, the `--tui` path). `rule-checks.sh related-tests P1` lists every file that names `lib.rs` / `tests.rs` (no task base yet); the files above are the ones that import the changed code.

## Commands run
```
$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/P1/target CARGO_PROFILE_DEV_DEBUG=0 $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets   (background task, log qa-artifacts/P1/check.log)
    Checking vr-ide v0.1.0 (…/worktrees/ws2-p1/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 43.56s
exit=0            # grep -c -E "^(warning|error)" check.log → 0
$ rustfmt --edition 2024 crates/vr-window/src/input/ime.rs crates/vr-window/src/input/ime/tests.rs crates/vr-ide/src/ime_paste_tests.rs   → rc 0
$ cargo fmt --all --check   → rc 0
```
Scratch folder: `$TEAM_WS/qa-artifacts/P1/` (kept: `check.log`, `clip_owner.py`; removed, all created by this task: `target/`, `mutter-src/` and `gs-inputMethod.js` — public source read for the analysis, cited above by tag and line).
BLOCKED-STEP: listing other tasks' notes with `grep -rl … .ai-dev-team` — denied by the permission system; not retried, the history was read with `git show` in the worktree instead.
Edit methods: Edit tool (ime.rs, tests, lib.rs), Write (new test file, probe script), rustfmt.

## Deviations / decisions
- The mouse-handler cause is reported, not fixed (brief: mouse handlers are L1's).
- No change to the paste functions: nothing in them depends on the input method.

## Out-of-scope issues noticed
- Esc and focus loss "drop" a composition by toggling `set_ime_allowed`; mutter's reset commits a preedit sent in the "commit" mode (vr-telex uses it for the Shell: `UpdatePreeditTextWithMode`), so the dropped word may still be typed (`clutter-input-focus.c` `clutter_input_focus_reset`). Not checked live.
- The 20 ms guard cannot cover a compositor stall longer than that between the commit and the hide.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| stale-preedit guard | `capabilities.md` (no IME entry), `crates/vr-window/src/input/ime.rs` | extended `ImeInput` (`committed` now carries the replaced preedit) |
| terminal / AI test apps, screen waits | `crates/vr-ide/src/terminal_tests.rs`, `ai_tests.rs` | reused `term_app`, `draw`, `ctrl_backtick`, `typ`, `wait_screen`, `wait_text`, `ai_app`, `wait_for` |
| IME event builders in tests | `crates/vr-window/src/input/ime/tests.rs` | reused `preedit`, `ch`, `codes`, `presses`; new `commit_done`, `word_ended_by` (same file) |

## Self-review
- Correctness: ok — traced each new and existing test through the new state (`cleared`, `Committed::resent`).
- Edge cases: ok — partial commit ("nǐhao" → "nǐ" + "hao") still kept; a commit without a clearing preedit takes the shown preedit as replaced; Esc, focus loss, `Disabled` and any key reset the new field.
- Contract: ok — `ImeInput`'s public methods are unchanged.
- Error handling: ok — no fallible call added.
- Tests: ok — 6 tests, the red case named; none run (USER-20).
- Maintainability: ok — one private struct, comments say why.
- Performance: ok — one extra `String` per commit.
- Security: ok — no new input boundary; typed text is not logged.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: `ime.rs`, `ime/tests.rs`, `lib.rs` (one `mod` line), new `ime_paste_tests.rs`; mouse handlers untouched |
| BASE-2 | pass | `ImeInput` public API unchanged (`git diff crates/vr-window/src/input/ime.rs`: private fields and one private struct) |
| BASE-3 | pass | tests written before the code; red case named under "Repro"; red/green run waits for the gate (COST-38) |
| BASE-4 | pass | "Commands run": check exit 0, fmt rc 0 |
| BASE-5 | pass | the check ran through `run-heavy.sh` as background task `bxmkza7uf`; nothing left running |
| BASE-6 | pass | code, comments and notes in English; comments state why (`ime.rs` `Committed`) |
| BASE-10 | pass | no test run (USER-20); related set listed under "Tests for the gate" |
| BASE-11 | pass | work only in `.claude/worktrees/ws2-p1`; no stash / checkout / restore |
| BASE-12 | pass | vr-telex read only; writes only in the worktree and `$TEAM_WS` |
| BASE-13 | pass | removed only `qa-artifacts/P1/{target,mutter-src,gs-inputMethod.js}`, created by this task |
| BASE-14 | pass | check started in the background, turn ended, resumed by its notification |
| BASE-15 | pass | no process stopped |
| BASE-16 | pass | `## Reuse` |
| BASE-17 | pass | nothing installed; nothing written to `$TEAM_TOOLS` |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | `## Progress`, times from `date` |
| BASE-21 | pass | environment read filtered to input-method variables; clipboard evidence is its length and one byte |
| BASE-22 | pass | `ime_paste_tests.rs` follows `*_tests.rs` beside `i18n_tests.rs`; `Committed`, `cleared` beside `committed` |
| BASE-23 | pass | paths: window IME layer (vr-window tests), terminal tab and AI session (`ime_paste_tests`), `--tui` `Event::Paste` (existing `paste_goes_to_the_terminal_bracketed_when_the_program_asks`); no middle-click or menu paste exists |
| BASE-24 | pass | no git command that changes the index |
| BASE-25 | n-a | batch mode: the guard runs at the gate (COST-38, USER-20 forbids clippy here); its format part ran: `cargo fmt --all --check` rc 0 |
| BASE-33 | pass | assumed: GNOME Shell 50.1, mutter 50.1 (`dpkg -l`), vr-telex as running (`ps`), window on Wayland (`ss -xp`); behaviour `unverified on the user's desktop` |
| BASE-34 | pass | `BLOCKED-STEP` line under "Commands run"; not retried |
| BASE-35 | pass | USER rows below |
| BASE-37 | fail | not replayed live: no way to type keys without typing into the user's session; test with the exact sequence + manual steps instead ("Repro") |
| BASE-38 | pass | rustfmt on the three changed files only |
| BASE-45 | pass | AC-P1, AC-P2 read in `01_spec-ws2.md`; AC-P3 is a proposal to the leader, not used as a criterion |
| BASE-46 | pass | check ran at 10:37 after the last edit and rustfmt (10:36); `qa-artifacts/P1` holds a log and a probe script, no source copies |
| BASE-48 | pass | live state quoted with its commands ("Root cause 2", "vr-ide side") |
| BASE-49 | pass | no program run with `--help` or without arguments to learn its usage |
| BASE-54 | pass | scratch only in `$TEAM_WS/qa-artifacts/P1/`; `CARGO_TARGET_DIR` pointed there and removed |
| COST-1 | pass | `run-heavy.sh cargo check …` |
| COST-2 | pass | no test or UI check run |
| COST-3 | pass | no sleep / poll; one background task |
| COST-7 | pass | `curl` for public source, no browser |
| COST-8 | pass | edit methods listed under "Commands run" |
| COST-9 | pass | nothing left running |
| COST-10 | pass | `rule-checks.sh related-tests P1` run; real set under "Tests for the gate" |
| COST-13 | pass | `clip_owner.py` in `qa-artifacts/P1/` |
| COST-16 | pass | full output in `check.log`, tail and warning count read |
| COST-26 | pass | no suite run; related set named by module |
| COST-31 | pass | `## Self-review` |
| COST-37 | pass | the one compiler command went through the wrapper with the brief's target dir |
| COST-38 | pass | only the check ran; `## Tests for the gate` |
| COST-39 | pass | `check.log` names no leftover process |
| USER-20 "write code and tests without running cargo build/test/clippy; one compile check" | pass | one `cargo check --workspace --all-targets`, exit 0; target dir deleted |
| USER-13 "every decision code can make deterministically is made by code" | pass | the stale-preedit decision is made in `Committed::resent`, no setting and no prompt |
| USER-5 "one key per command; never add a fallback key" | pass | ctrl+shift+v stays the only paste key; no key added |
| USER-4 "never change other applications or system settings" | pass | vr-telex and the desktop were only read (`ps`, `ss`, `xclip -o`, `journalctl`, source) |
| AC-P1 | fail | key path fixed and tested (not run); the click that replaces the clipboard is in L1's handlers; nothing verified live |
| AC-P2 | pass | `a_space_that_ends_a_telex_word_is_typed_once_after_the_word`, `the_replaced_preedit_shown_again_later_is_a_new_composition`, existing `telex_viet_composes_then_commits_once` unchanged; run at the gate |
n-a: BASE-7 (no commit by the developer) · BASE-8 (no dependency change) · BASE-9 (no input boundary, query or entry point added) · BASE-20 (nothing removed) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data, demo or container) · BASE-28 (no third-party code changed) · BASE-29, BASE-41 (no browser session, no credentials) · BASE-32 (no decision beyond the spec applies to the key path) · BASE-36 (single app) · BASE-39 (no schema) · BASE-40 (no outward write) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no fake adapter flow) · BASE-47 (no computed value fixed) · BASE-50 (verifier rule) · BASE-51 (no experiment on a project file) · BASE-52 (leader decision rule) · BASE-53 (no stored value with a reset) · BASE-55 (terminal UI: tests live in the crates)
n-a: COST-4, COST-18 (no suite run) · COST-5 (nothing started that needs stopping) · COST-6 (no screen changed) · COST-11 (no e2e command in the profile) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no snapshot changed) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23, COST-25 (no long run, no load) · COST-28 (no flake) · COST-30 (reviewer rule)

BLOCKED P1: the key-path fix is done; AC-P1 also needs the click-copy fix in the mouse handlers (L1) and a live check by the user.
