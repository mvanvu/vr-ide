//! IME composition: the preedit is held for drawing and never sent; key events are held back
//! while composing; committed text goes out once, one key press per character.

use std::time::{Duration, Instant};

use crossterm::event::{KeyEvent, KeyEventKind, KeyEventState};
use unicode_width::UnicodeWidthStr;
use winit::event::{ElementState, Ime};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::key::{KeyInput, key_events, text_events};
use crate::Preedit;

/// The composing text and the IME's cursor in it (byte offsets, as winit gives them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreeditText {
    pub text: String,
    /// Start and end of the IME's cursor or selection; `None` hides the cursor.
    pub cursor: Option<(usize, usize)>,
}

impl PreeditText {
    /// The cursor as display columns from the preedit's first cell. Offsets outside the text or
    /// inside a character are moved back to the previous character boundary.
    #[must_use]
    pub fn cursor_columns(&self) -> Option<(usize, usize)> {
        let col = |byte: usize| {
            let mut b = byte.min(self.text.len());
            while !self.text.is_char_boundary(b) {
                b -= 1;
            }
            self.text[..b].width()
        };
        self.cursor.map(|(start, end)| (col(start), col(end)))
    }

    /// The renderer's preedit placed at a cell (the app's cursor), with the IME's caret at the
    /// end of its cursor range.
    #[must_use]
    pub fn at(&self, col: u16, row: u16) -> Preedit {
        let caret = self
            .cursor_columns()
            .map(|(_, end)| u16::try_from(end).unwrap_or(u16::MAX));
        Preedit {
            text: self.text.clone(),
            col,
            row,
            caret,
        }
    }
}

/// IME and key events → the key events the app gets, plus the preedit to draw.
#[derive(Debug, Default, Clone)]
pub struct ImeInput {
    enabled: bool,
    preedit: Option<PreeditText>,
    cancel_requested: bool,
    /// The last commit; a preedit right after it that repeats it is a stale re-send.
    committed: Option<Committed>,
    /// The preedit an empty preedit just hid. winit clears the preedit right before the commit
    /// of the same `done`, so at a commit this is the text the commit replaces.
    cleared: Option<String>,
    /// Set by an event that is typing through the input method: whether a composition is open
    /// after it. See [`Self::take_activity`].
    activity: Option<bool>,
}

/// A commit, kept while the compositor can still send the old preedit again.
#[derive(Debug, Clone)]
struct Committed {
    at: Instant,
    text: String,
    /// The preedit shown until the commit. It differs from `text` when the input method
    /// commits something else than it showed (project-a commits the keys typed for a word that
    /// is no Vietnamese syllable: "úe" shown, "use" committed).
    replaced: Option<String>,
}

impl Committed {
    /// Whether `preedit`, arriving at `now`, is the compositor sending the old preedit again.
    /// mutter keeps its own copy of the preedit until the input method's next preedit update
    /// is handled and sends that copy with every `done`, the one of the commit included, so
    /// the copy is the text shown before the commit, not always the text committed.
    fn resent(&self, preedit: &str, now: Instant) -> bool {
        now.saturating_duration_since(self.at) <= STALE_PREEDIT_WINDOW
            && (self.text == preedit || self.replaced.as_deref() == Some(preedit))
    }
}

/// How long after a commit a preedit that repeats it counts as the compositor re-sending the
/// old one (mutter does it in the same `done` as the commit, 0.03 to 10 ms later). A real next
/// composition needs a key press from a person, far longer than this.
const STALE_PREEDIT_WINDOW: Duration = Duration::from_millis(20);

impl ImeInput {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The text being composed, for drawing at the cursor.
    #[must_use]
    pub fn preedit(&self) -> Option<&PreeditText> {
        self.preedit.as_ref()
    }

    /// Whether a composition is in progress (key events are held back).
    #[must_use]
    pub fn is_composing(&self) -> bool {
        self.preedit.is_some()
    }

    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// True once after Esc dropped a composition the IME still holds: the window should reset
    /// the IME (disallow and allow it again) so it does not commit the dropped text later.
    pub fn take_cancel_request(&mut self) -> bool {
        std::mem::take(&mut self.cancel_requested)
    }

    /// Once after an event that is typing through the input method, which the app gets as no
    /// key, or only later as committed text: a preedit (an empty one too), a commit, the input
    /// method turned off, a key a composition holds (Esc there included) and a composition
    /// dropped by focus loss. `Some` holds whether a composition is open now; the window hands
    /// it on to the app. Turning the input method on and keys sent as keys are not reported.
    pub fn take_activity(&mut self) -> Option<bool> {
        self.activity.take()
    }

    /// The window lost focus: a composition in progress is dropped (its underline would stay
    /// while the IME no longer composes). `true` when there was one: the window resets the IME
    /// as for Esc, so it does not commit the dropped text later.
    pub fn focus_lost(&mut self) -> bool {
        self.cleared = None;
        let dropped = self.preedit.take().is_some();
        if dropped {
            self.activity = Some(false);
        }
        dropped
    }

    /// A `WindowEvent::Ime`. Returns the key events to send: one press per committed
    /// character, nothing for the other events.
    pub fn ime(&mut self, event: &Ime) -> Vec<KeyEvent> {
        self.ime_at(event, Instant::now())
    }

    /// [`Self::ime`] with the arrival time given, so tests control the clock.
    pub fn ime_at(&mut self, event: &Ime, now: Instant) -> Vec<KeyEvent> {
        let keys = self.apply(event, now);
        if !matches!(event, Ime::Enabled) {
            self.activity = Some(self.is_composing());
        }
        keys
    }

    fn apply(&mut self, event: &Ime, now: Instant) -> Vec<KeyEvent> {
        match event {
            Ime::Enabled => {
                self.enabled = true;
                Vec::new()
            }
            Ime::Preedit(text, _) if text.is_empty() => {
                self.cleared = self.preedit.take().map(|p| p.text);
                Vec::new()
            }
            Ime::Preedit(text, cursor) => {
                let stale = self
                    .committed
                    .as_ref()
                    .is_some_and(|done| done.resent(text, now));
                if stale {
                    return Vec::new();
                }
                self.cleared = None;
                self.preedit = Some(PreeditText {
                    text: text.clone(),
                    cursor: *cursor,
                });
                Vec::new()
            }
            Ime::Commit(text) => {
                // A platform that commits without clearing first still shows the preedit here.
                let shown = self.preedit.take().map(|p| p.text);
                self.committed = Some(Committed {
                    at: now,
                    text: text.clone(),
                    replaced: self.cleared.take().or(shown),
                });
                // Presses only: the app ignores releases, and an embedded terminal writes the
                // bytes of each press.
                text_events(text, KeyEventKind::Press, KeyEventState::NONE)
            }
            Ime::Disabled => {
                self.enabled = false;
                self.preedit = None;
                self.committed = None;
                self.cleared = None;
                Vec::new()
            }
        }
    }

    /// A `WindowEvent::KeyboardInput`. While composing, keys belong to the IME and nothing is
    /// sent; Esc there also drops the composition (and asks for an IME reset). Otherwise the
    /// translated key events.
    pub fn key(&mut self, input: &KeyInput, mods: ModifiersState) -> Vec<KeyEvent> {
        self.committed = None;
        self.cleared = None;
        if self.preedit.is_some() {
            if input.state == ElementState::Pressed && input.logical == Key::Named(NamedKey::Escape)
            {
                self.preedit = None;
                self.cancel_requested = true;
            }
            self.activity = Some(self.is_composing());
            return Vec::new();
        }
        key_events(input, mods)
    }
}

#[cfg(test)]
mod tests;
