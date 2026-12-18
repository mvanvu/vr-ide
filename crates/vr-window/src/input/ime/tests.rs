use super::*;
use crossterm::event::{KeyCode, KeyModifiers};
use winit::keyboard::{KeyCode as Code, KeyLocation, PhysicalKey, SmolStr};

const NONE: ModifiersState = ModifiersState::empty();

fn key(logical: Key, code: Code, state: ElementState) -> KeyInput {
    let text = match (&logical, state) {
        (Key::Character(s), ElementState::Pressed) => Some(s.clone()),
        _ => None,
    };
    KeyInput {
        logical,
        physical: PhysicalKey::Code(code),
        text,
        location: KeyLocation::Standard,
        state,
        repeat: false,
    }
}

fn ch(s: &str, code: Code) -> KeyInput {
    key(Key::Character(SmolStr::new(s)), code, ElementState::Pressed)
}

fn esc(state: ElementState) -> KeyInput {
    key(Key::Named(NamedKey::Escape), Code::Escape, state)
}

fn preedit(text: &str) -> Ime {
    Ime::Preedit(text.to_owned(), Some((text.len(), text.len())))
}

fn codes(events: &[KeyEvent]) -> Vec<(KeyCode, KeyModifiers, KeyEventKind)> {
    events
        .iter()
        .map(|e| (e.code, e.modifiers, e.kind))
        .collect()
}

fn presses(text: &str) -> Vec<(KeyCode, KeyModifiers, KeyEventKind)> {
    text.chars()
        .map(|c| {
            let m = if c.is_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            (KeyCode::Char(c), m, KeyEventKind::Press)
        })
        .collect()
}

#[test]
fn telex_viet_composes_then_commits_once() {
    let mut ime = ImeInput::new();
    assert!(ime.ime(&Ime::Enabled).is_empty());
    assert!(ime.is_enabled());

    // The first key reaches the IME; winit sends no key event for it, only the preedit.
    let steps = ["v", "vi", "vie", "viê", "việ", "việt"];
    for s in steps {
        assert!(ime.ime(&preedit(s)).is_empty(), "preedit {s} is not sent");
        assert_eq!(ime.preedit().map(|p| p.text.as_str()), Some(s));
        // Any key event that still arrives while composing is held back.
        assert!(ime.key(&ch("t", Code::KeyT), NONE).is_empty());
    }
    assert!(ime.is_composing());

    // winit clears the preedit right before the commit.
    assert!(ime.ime(&Ime::Preedit(String::new(), None)).is_empty());
    let sent = ime.ime(&Ime::Commit("việt".into()));
    assert_eq!(codes(&sent), presses("việt"));
    assert!(ime.preedit().is_none());
    assert!(!ime.take_cancel_request());

    // Composition over: keys flow again.
    assert_eq!(codes(&ime.key(&ch("a", Code::KeyA), NONE)), presses("a"));
}

#[test]
fn esc_cancels_the_preedit_without_sending_anything() {
    let mut ime = ImeInput::new();
    ime.ime(&Ime::Enabled);
    ime.ime(&preedit("việ"));
    assert!(ime.key(&esc(ElementState::Pressed), NONE).is_empty());
    assert!(ime.preedit().is_none(), "Esc drops the preedit");
    assert!(ime.take_cancel_request(), "the window resets the IME");
    assert!(!ime.take_cancel_request(), "once");
    // The IME's own clearing and the Esc release send nothing the app acts on.
    assert!(ime.ime(&Ime::Preedit(String::new(), None)).is_empty());
    let release = ime.key(&esc(ElementState::Released), NONE);
    assert!(release.iter().all(|e| e.kind == KeyEventKind::Release));
    // The next Esc is a plain Esc again.
    assert_eq!(
        codes(&ime.key(&esc(ElementState::Pressed), NONE)),
        [(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Press)]
    );
}

#[test]
fn an_ime_that_clears_the_preedit_itself_cancels_too() {
    let mut ime = ImeInput::new();
    ime.ime(&Ime::Enabled);
    ime.ime(&preedit("nihao"));
    assert!(ime.ime(&Ime::Preedit(String::new(), None)).is_empty());
    assert!(ime.preedit().is_none());
    assert!(!ime.take_cancel_request(), "nothing to reset");
}

#[test]
fn commit_without_preedit_and_of_several_characters() {
    let mut ime = ImeInput::new();
    ime.ime(&Ime::Enabled);
    assert_eq!(codes(&ime.ime(&Ime::Commit("é".into()))), presses("é"));
    let sent = ime.ime(&Ime::Commit("你好 Việt Nam".into()));
    assert_eq!(codes(&sent), presses("你好 Việt Nam"));
    assert!(sent.iter().all(|e| e.state == KeyEventState::NONE));
    assert!(ime.ime(&Ime::Commit(String::new())).is_empty());
    // Line breaks and tabs become their keys; other control characters are dropped.
    let sent = ime.ime(&Ime::Commit("a\n\u{7}\tb".into()));
    assert_eq!(
        codes(&sent),
        [
            (KeyCode::Char('a'), KeyModifiers::NONE, KeyEventKind::Press),
            (KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Press),
            (KeyCode::Tab, KeyModifiers::NONE, KeyEventKind::Press),
            (KeyCode::Char('b'), KeyModifiers::NONE, KeyEventKind::Press),
        ]
    );
}

#[test]
fn keys_flow_when_the_ime_is_disabled_or_idle() {
    let mut ime = ImeInput::new();
    assert_eq!(
        codes(&ime.key(&ch("x", Code::KeyX), ModifiersState::CONTROL)),
        [(
            KeyCode::Char('x'),
            KeyModifiers::CONTROL,
            KeyEventKind::Press
        )]
    );
    ime.ime(&Ime::Enabled);
    assert_eq!(codes(&ime.key(&ch("b", Code::KeyB), NONE)), presses("b"));
    ime.ime(&preedit("b"));
    assert!(ime.key(&ch("a", Code::KeyA), NONE).is_empty());
    // Disabling drops a composition in progress; keys flow again.
    ime.ime(&Ime::Disabled);
    assert!(!ime.is_enabled() && ime.preedit().is_none());
    assert_eq!(codes(&ime.key(&ch("a", Code::KeyA), NONE)), presses("a"));
    assert_eq!(
        codes(&ime.key(&esc(ElementState::Pressed), NONE)),
        [(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Press)]
    );
    assert!(!ime.take_cancel_request());
}

#[test]
fn preedit_cursor_is_in_display_columns() {
    let p = |text: &str, cursor| PreeditText {
        text: text.to_owned(),
        cursor,
    };
    assert_eq!(
        p("việt", Some((4, 4))).cursor_columns(),
        Some((2, 2)),
        "byte 4 is inside ệ: back to 2"
    );
    assert_eq!(p("việt", Some((5, 5))).cursor_columns(), Some((3, 3)));
    assert_eq!(p("你好", Some((3, 6))).cursor_columns(), Some((2, 4)));
    assert_eq!(p("ab", Some((0, 99))).cursor_columns(), Some((0, 2)));
    assert_eq!(p("ab", None).cursor_columns(), None);
    assert_eq!(
        p("việt", None).at(3, 7),
        Preedit {
            text: "việt".to_owned(),
            col: 3,
            row: 7,
            caret: None
        }
    );
}

/// FR-1 C3: losing focus drops a composition (no stale underline after alt+tab) and asks for
/// an IME reset once.
#[test]
fn focus_loss_drops_the_preedit_and_asks_for_a_reset() {
    let mut ime = ImeInput::new();
    ime.ime(&Ime::Enabled);
    assert!(!ime.focus_lost(), "nothing composed: no reset");
    ime.ime(&Ime::Preedit("vie".into(), Some((3, 3))));
    assert!(ime.focus_lost());
    assert!(ime.preedit().is_none());
    assert!(!ime.focus_lost());
}

/// FR-1 U5: the renderer's preedit carries the IME's caret in columns (its end), `None` when
/// the IME hides it.
#[test]
fn the_placed_preedit_carries_the_caret_column() {
    let p = |cursor| PreeditText {
        text: "việt".to_owned(),
        cursor,
    };
    assert_eq!(p(Some((5, 5))).at(3, 7).caret, Some(3));
    assert_eq!(p(Some((0, 6))).at(3, 7).caret, Some(4));
    assert_eq!(p(None).at(3, 7).caret, None);
}

#[test]
fn a_stale_preedit_after_a_commit_does_not_swallow_the_next_key() {
    // mutter's order for fast Telex ("thieeus "): the done that commits "thiếu" re-sends the
    // old preedit, then the space arrives a few ms later.
    let mut ime = ImeInput::new();
    let t0 = Instant::now();
    ime.ime_at(&Ime::Enabled, t0);
    ime.ime_at(&preedit("thiếu"), t0);
    ime.ime_at(&Ime::Preedit(String::new(), None), t0);
    assert_eq!(
        codes(&ime.ime_at(&Ime::Commit("thiếu".into()), t0)),
        presses("thiếu")
    );
    let gap = t0 + Duration::from_millis(5);
    assert!(ime.ime_at(&preedit("thiếu"), gap).is_empty());
    assert!(ime.preedit().is_none(), "no stale preedit after a commit");
    assert!(!ime.is_composing());
    assert_eq!(
        codes(&ime.key(&ch(" ", Code::Space), NONE)),
        [(KeyCode::Char(' '), KeyModifiers::NONE, KeyEventKind::Press)],
        "the key in the gap is not lost"
    );
}

#[test]
fn a_new_composition_after_the_window_or_a_key_is_kept() {
    let mut ime = ImeInput::new();
    let t0 = Instant::now();
    ime.ime_at(&Ime::Commit("lỗi".into()), t0);
    ime.ime_at(&preedit("t"), t0 + Duration::from_millis(200));
    assert_eq!(ime.preedit().map(|p| p.text.as_str()), Some("t"));

    let mut ime = ImeInput::new();
    ime.ime_at(&Ime::Commit("lỗi".into()), t0);
    ime.key(&ch("a", Code::KeyA), NONE);
    ime.ime_at(&preedit("a"), t0 + Duration::from_millis(1));
    assert!(ime.is_composing(), "a key since the commit ends the guard");
}

#[test]
fn esc_still_drops_a_composition_after_a_commit() {
    let mut ime = ImeInput::new();
    let t0 = Instant::now();
    ime.ime_at(&Ime::Commit("lỗi".into()), t0);
    ime.ime_at(&preedit("x"), t0 + Duration::from_millis(100));
    assert!(ime.key(&esc(ElementState::Pressed), NONE).is_empty());
    assert!(ime.take_cancel_request());
}

#[test]
fn a_different_preedit_in_the_commit_batch_is_kept() {
    // A partial commit: the IME commits "nǐ" and keeps composing "hao" in the same done.
    let mut ime = ImeInput::new();
    let t0 = Instant::now();
    ime.ime_at(&preedit("nǐhao"), t0);
    ime.ime_at(&Ime::Preedit(String::new(), None), t0);
    assert_eq!(
        codes(&ime.ime_at(&Ime::Commit("nǐ".into()), t0)),
        presses("nǐ")
    );
    assert!(ime.ime_at(&preedit("hao"), t0).is_empty());
    assert_eq!(ime.preedit().map(|p| p.text.as_str()), Some("hao"));
    assert!(ime.is_composing(), "keys stay with the IME");
    assert!(ime.key(&ch("a", Code::KeyA), NONE).is_empty());
}

// ---- a key that ends a project-a word (AC-P1, AC-P2) ----------------------------------------
//
// project-a (GNOME Shell's IBus client, preedit editing) answers the key that ends a word with
// `CommitText`, then a hidden preedit, then "not handled", so the key itself follows. mutter
// forwards the commit at once but keeps its own copy of the preedit until the hide is handled,
// and sends that copy again with every text-input `done`.

/// One `done` of mutter that commits `text`, as winit reports it: the preedit cleared, the
/// commit, then mutter's copy of the preedit. `after` is that copy: the word shown before
/// while the input method's hide is still on its way, empty once it was handled.
fn commit_done(ime: &mut ImeInput, text: &str, after: &str, at: Instant) -> Vec<KeyEvent> {
    let mut sent = ime.ime_at(&Ime::Preedit(String::new(), None), at);
    sent.extend(ime.ime_at(&Ime::Commit(text.to_owned()), at));
    let trailing = if after.is_empty() {
        Ime::Preedit(String::new(), None)
    } else {
        preedit(after)
    };
    sent.extend(ime.ime_at(&trailing, at));
    sent
}

/// When the input method's hide of the old preedit is handled by mutter.
#[derive(Debug, Clone, Copy)]
enum Hide {
    /// Before the `done` of the commit: that `done` carries an empty preedit.
    WithCommit,
    /// After that `done` and before the key: a second `done` clears the preedit sent again.
    BeforeKey,
    /// After the key.
    AfterKey,
}

const HIDES: [Hide; 3] = [Hide::WithCommit, Hide::BeforeKey, Hide::AfterKey];

/// (shown while composing, committed): a Vietnamese word is committed as shown; a word that is
/// no Vietnamese syllable is committed as the keys typed (project-a `Composer::finish`).
const WORDS: [(&str, &str); 2] = [("việt", "việt"), ("úe", "use")];

/// A word project-a was composing, ended by `key`: the input state and everything the app gets.
fn word_ended_by(
    shown: &str,
    committed: &str,
    hide: Hide,
    key: &KeyInput,
    mods: ModifiersState,
) -> (ImeInput, Vec<KeyEvent>) {
    let mut ime = ImeInput::new();
    let t0 = Instant::now();
    ime.ime_at(&Ime::Enabled, t0);
    assert!(ime.ime_at(&preedit(shown), t0).is_empty());
    let at = t0 + Duration::from_millis(300);
    let clear = Ime::Preedit(String::new(), None);
    let mut sent = match hide {
        Hide::WithCommit => commit_done(&mut ime, committed, "", at),
        Hide::BeforeKey | Hide::AfterKey => commit_done(&mut ime, committed, shown, at),
    };
    if matches!(hide, Hide::BeforeKey) {
        sent.extend(ime.ime_at(&clear, at + Duration::from_millis(1)));
    }
    sent.extend(ime.key(key, mods));
    if matches!(hide, Hide::AfterKey) {
        sent.extend(ime.ime_at(&clear, at + Duration::from_millis(2)));
    }
    (ime, sent)
}

#[test]
fn a_paste_chord_that_ends_a_telex_word_goes_out_once_after_the_word() {
    let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
    let paste = (
        KeyCode::Char('V'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyEventKind::Press,
    );
    for (shown, committed) in WORDS {
        for hide in HIDES {
            let (ime, sent) =
                word_ended_by(shown, committed, hide, &ch("V", Code::KeyV), ctrl_shift);
            let mut want = presses(committed);
            want.push(paste);
            assert_eq!(codes(&sent), want, "{shown} -> {committed}, hide {hide:?}");
            assert!(!ime.is_composing(), "{shown} -> {committed}, hide {hide:?}");
        }
    }
}

#[test]
fn a_space_that_ends_a_telex_word_is_typed_once_after_the_word() {
    for (shown, committed) in WORDS {
        for hide in HIDES {
            let (mut ime, sent) =
                word_ended_by(shown, committed, hide, &ch(" ", Code::Space), NONE);
            let mut want = presses(committed);
            want.push((KeyCode::Char(' '), KeyModifiers::NONE, KeyEventKind::Press));
            assert_eq!(codes(&sent), want, "{shown} -> {committed}, hide {hide:?}");
            // The next word composes as before.
            let next = Instant::now() + Duration::from_secs(1);
            assert!(ime.ime_at(&preedit("t"), next).is_empty());
            assert_eq!(ime.preedit().map(|p| p.text.as_str()), Some("t"));
        }
    }
}

#[test]
fn the_replaced_preedit_shown_again_later_is_a_new_composition() {
    let t0 = Instant::now();
    // After the window.
    let mut ime = ImeInput::new();
    ime.ime_at(&preedit("úe"), t0);
    commit_done(&mut ime, "use", "", t0);
    ime.ime_at(&preedit("úe"), t0 + Duration::from_millis(200));
    assert_eq!(ime.preedit().map(|p| p.text.as_str()), Some("úe"));

    // After a key.
    let mut ime = ImeInput::new();
    ime.ime_at(&preedit("úe"), t0);
    commit_done(&mut ime, "use", "úe", t0);
    assert!(
        !ime.is_composing(),
        "the copy sent with the commit is stale"
    );
    ime.key(&ch(" ", Code::Space), NONE);
    ime.ime_at(&preedit("úe"), t0 + Duration::from_millis(1));
    assert!(ime.is_composing(), "a key since the commit ends the guard");
}

#[test]
fn a_preedit_the_ime_dropped_earlier_is_not_what_a_later_commit_replaced() {
    let mut ime = ImeInput::new();
    let t0 = Instant::now();
    ime.ime_at(&preedit("ab"), t0);
    // The IME dropped "ab" itself; the `done` of an unrelated commit then shows "ab" again.
    ime.ime_at(&Ime::Preedit(String::new(), None), t0);
    assert_eq!(codes(&commit_done(&mut ime, "x", "ab", t0)), presses("x"));
    assert_eq!(ime.preedit().map(|p| p.text.as_str()), Some("ab"));
}

/// What the window hands on to the app as typing through the input method: every event of a
/// composition, reported once, with whether one is open after it; never the input method
/// turned on, nor a key that reaches the app as a key.
#[test]
fn typing_through_the_input_method_is_reported_once() {
    let mut ime = ImeInput::new();
    ime.ime(&Ime::Enabled);
    assert_eq!(ime.take_activity(), None, "turned on: no typing");
    assert_eq!(codes(&ime.key(&ch("a", Code::KeyA), NONE)), presses("a"));
    assert_eq!(ime.take_activity(), None, "a key the app gets as a key");

    ime.ime(&preedit("v"));
    assert_eq!(
        ime.take_activity(),
        Some(true),
        "a preedit opens a composition"
    );
    assert_eq!(ime.take_activity(), None, "reported once");
    assert!(ime.key(&ch("i", Code::KeyI), NONE).is_empty());
    assert_eq!(
        ime.take_activity(),
        Some(true),
        "a key the composition holds"
    );
    assert!(
        ime.key(
            &key(
                Key::Character(SmolStr::new("i")),
                Code::KeyI,
                ElementState::Released
            ),
            NONE
        )
        .is_empty()
    );
    assert_eq!(ime.take_activity(), Some(true), "its release too");
    ime.ime(&Ime::Preedit(String::new(), None));
    assert_eq!(ime.take_activity(), Some(false), "the cleared preedit");
    assert_eq!(codes(&ime.ime(&Ime::Commit("vi".into()))), presses("vi"));
    assert_eq!(ime.take_activity(), Some(false), "the commit");

    ime.ime(&preedit("x"));
    assert_eq!(ime.take_activity(), Some(true));
    assert!(ime.key(&esc(ElementState::Pressed), NONE).is_empty());
    assert_eq!(
        ime.take_activity(),
        Some(false),
        "Esc drops the composition"
    );
    assert!(ime.take_cancel_request());

    ime.ime(&preedit("y"));
    assert_eq!(ime.take_activity(), Some(true));
    assert!(ime.focus_lost());
    assert_eq!(ime.take_activity(), Some(false), "focus loss drops it");
    assert!(!ime.focus_lost());
    assert_eq!(
        ime.take_activity(),
        None,
        "focus loss with nothing composed"
    );

    ime.ime(&preedit("z"));
    ime.ime(&Ime::Disabled);
    assert_eq!(ime.take_activity(), Some(false), "turned off mid-word");
}
