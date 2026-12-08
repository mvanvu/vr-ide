//! Paste right after a word typed through an input method (AC-P1): what the window's input
//! layer sends for it reaches a terminal tab and an AI session as the word followed by the
//! clipboard text, once and unchanged.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::ai_tests::{ai_app, wait_for};
use crate::app::App;
use crate::clipboard::Clipboard;
use crate::terminal_tests::{ctrl_backtick, draw, term_app, typ, wait_screen, wait_text};

const CLIP: &str = "dán tiếng Việt";

/// What the window hands the app when ctrl+shift+v ends a word the input method was composing:
/// one press per committed character, then the chord (vr-window pins this for project-a's event
/// order in `input/ime/tests.rs`). Enter ends the line so the program prints it back.
fn word_paste_enter(app: &mut App, word: &str) {
    for c in word.chars() {
        app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    app.handle_key(KeyEvent::new(
        KeyCode::Char('V'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ));
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
}

#[test]
fn a_paste_after_a_composed_word_reaches_the_terminal_once() {
    let (_d, mut app, clip) = term_app();
    app.keyboard_enhanced = true;
    draw(&mut app, 80, 24);
    ctrl_backtick(&mut app);
    typ(&mut app, "echo R$((1+1))DY; cat\n");
    wait_text(&app, "R2DY");
    clip.clone().set(CLIP).unwrap();
    word_paste_enter(&mut app, "use");
    // The tty echoes the line and `cat` prints it back.
    let line = format!("use{CLIP}");
    let screen = wait_screen(&app, &line, |s| s.matches(line.as_str()).count() >= 2);
    assert_eq!(screen.matches(CLIP).count(), 2, "{screen}");
}

#[test]
fn a_paste_after_a_composed_word_reaches_the_ai_session_once() {
    let (_d, mut app) = ai_app();
    crate::ai::open_tool(&mut app, "gemini").unwrap();
    // The agent's last startup line: keys sent earlier would mix with its output.
    wait_for(&app, 0, |s| s.contains("VRIDE:"));
    app.clipboard.set(CLIP).unwrap();
    word_paste_enter(&mut app, "use");
    let line = format!("use{CLIP}");
    let screen = wait_for(&app, 0, |s| s.matches(line.as_str()).count() >= 2);
    assert_eq!(screen.matches(CLIP).count(), 2, "{screen}");
}
