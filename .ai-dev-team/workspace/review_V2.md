# Review V2 (commit 025b264)

## Files read
crates/vr-window/src/input/ime.rs read; crates/vr-window/src/input/ime/tests.rs read; notes 04_dev_V2.md read; decisions.md D83 read.

## Findings
[major] crates/vr-window/src/input/ime.rs:122-127 - guard drops ANY non-empty preedit within 20 ms of a commit, not only the stale re-send
Scenario: winit (Wayland) emits Preedit(empty), Commit, then the new Preedit of the same `done`. An IME that commits part of the text and keeps composing the rest in one done (Pinyin/Japanese partial commit, any IME that commits a word and starts the next one in the same batch) delivers a legitimate preedit 0 ms after the commit. It is dropped: the composition is invisible, is_composing() is false, so the keys that reach the app while the IME still composes (Enter, arrows, etc.) are now sent to the app instead of being held back.
Fix: drop it only when it is the stale one: remember the committed text and ignore the preedit only if `text == committed` (the trace re-sends "thiếu" after committing "thiếu"), still within the window. A genuine remainder differs from the commit.

[minor] ime/tests.rs:212-231 - stale test uses the real clock (ime()/Instant::now()) with a 20 ms window
Scenario: a loaded CI runner pauses >20 ms between the Commit and the preedit call -> the test fails spuriously. Fix: use ime_at with explicit instants, as the other two tests do.

[minor] ime.rs:56-61 - window is measured at handling time, not arrival
Scenario: a frame stall >20 ms between the commit and the stale preedit (both queued in one done) lets the stale preedit through and the swallow returns. Fixing the discriminator (text equality) allows a safe longer window, or drop the time limit and end the guard on key()/Disabled/empty Preedit only.

## Answers to the verify list
- Time source: std Instant, monotonic; saturating_duration_since is safe.
- What ends the guard: key() (any KeyboardInput), Ime::Disabled; an empty Preedit does not clear it, and a later Commit re-arms it. After 20 ms it is inert.
- Original symptom: fixed. Swallow path is key(): `if self.preedit.is_some() { ... return Vec::new() }`. With the stale preedit dropped, preedit is None, so key_events(input, mods) runs and the press is delivered (test asserts the space is delivered). Order assumed: stale preedit before the key; if the key came first it was never swallowed anyway.
- Genuine new composition <20 ms after a commit: a human cannot type that fast, and a first letter arriving only as a preedit needs a person's key, so Telex typing is not hit; the real exposure is same-done commit+preedit (finding 1), not keystroke speed.
- X11/ibus: no same-done resend there; the guard is inert except for the same partial-commit case. Wayland: the target path.
- Esc: unchanged (key() Esc branch intact; test esc_still_drops... passes, but it uses 100 ms so it does not exercise the in-window case; Esc with a kept preedit is unaffected by the guard).
- D83 split: consistent (V1 rendering, V2 IME hardening, same crate). The "stop swallowing presses" alternative was rejected with a reason (duplicates on X11/ibus): acceptable.
- Test quality: stale test is red with window 0 per notes; no trace file exists, the event order is taken from the row text (stated).

## Rule check V2
| Rule | Result | Note |
|---|---|---|
| BASE-1 | pass | only ime.rs and its tests changed |
| BASE-2 | pass | ime(&Ime) signature unchanged, ime_at additive |
| BASE-3 | pass | red evidence in notes (window=0 mutation) |
| BASE-4 | pass | notes show crate tests 81 passed and guard clean |
| BASE-16 | pass | no duplicate helper |
| BASE-32 | pass | D83 respected |
| BASE-50 | pass | reviewer read-only |
| COST-* | pass | per notes |

CHANGES_REQUESTED

## Fix round 1 re-check
Diff of the uncommitted round read (ime.rs, ime/tests.rs).
- Finding 1 fixed: the guard drops a preedit only when its text equals the last commit and it is within 20 ms; a different preedit in the same batch is kept and is_composing() stays true (new test covers it, ends with a key held back). key() and Disabled still clear the guard; Esc branch untouched.
- Finding 2 fixed: the stale test uses ime_at with explicit instants.
- Finding 3 left as a residual: acceptable now that the text-equality check narrows what a stall can let through.
- Residual (not blocking): a genuine preedit identical to the text just committed, within 20 ms, is still dropped; not reachable by a person typing.
- No new issues from the fix.

APPROVED
