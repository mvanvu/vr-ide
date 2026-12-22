//! Reusable modal widgets: a confirm dialog (message + buttons), a prompt dialog (one text or
//! secret input) and a form dialog (labelled fields). They know nothing about the app; the
//! owner turns an [`Outcome`] or a [`FormEvent`] into an action.
//!
//! Built-in keys (like the palette's, not in the keymap): Left/Right/Tab/Shift+Tab move between
//! buttons, Enter chooses or submits, Esc cancels, the usual line-editing keys edit the input;
//! Up/Down, PageUp/PageDown and the wheel scroll a confirm message taller than the screen.
//! A secret input ([`SecretInput`]) only appends or clears, and refuses copy and cut.

use std::fmt;
use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use zeroize::{Zeroize, Zeroizing};

use crate::i18n::{Lang, t};
use crate::ssh_conn::model::Secret;
use crate::ssh_conn::secret_store::MAX_SECRET_LEN;
use crate::theme::Theme;

/// Rows PageUp / PageDown move a confirm message that is taller than the screen.
const SCROLL_PAGE: usize = 5;

/// Widest inner text of a dialog, in cells.
const MAX_INNER: u16 = 60;

/// What a non-empty secret field shows: the same 8 cells whatever the length (SEC-S2-8).
pub const SECRET_MASK: &str = "••••••••";

/// Cells of [`SECRET_MASK`]: where the still cursor of a non-empty secret field sits.
const MASK_CELLS: u16 = 8;

/// Cells of a form's label column (the focus mark `›` sits in the padding cell before it).
const LABEL_CELLS: u16 = 14;

/// Rows a form's result line may take.
const RESULT_ROWS: usize = 2;

/// What a key, click or paste did to a dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Still open (moved, typed, ignored).
    Pending,
    /// A confirm dialog's button, by index.
    Chosen(usize),
    /// A prompt dialog's text.
    Submitted(String),
    /// A secret prompt's Enter: the owner takes the value with [`PromptDialog::take_secret`]
    /// (it never travels in an `Outcome`).
    SubmittedSecret,
    /// Esc (or the Cancel role).
    Cancelled,
}

/// One-line text input with a char cursor. Shared by the prompt dialog and the palette.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineInput {
    text: String,
    /// Cursor as a char index into `text`.
    cursor: usize,
}

impl LineInput {
    /// Input holding `text` with the cursor at its end.
    pub fn new(text: &str) -> LineInput {
        LineInput {
            text: text.to_string(),
            cursor: text.chars().count(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Replaces the text and puts the cursor at its end.
    pub fn set(&mut self, text: &str) {
        *self = LineInput::new(text);
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map_or(self.text.len(), |(b, _)| b)
    }

    /// Cursor steps by grapheme cluster, so a decomposed "ệ" is one step and one delete.
    fn step(&self, forward: bool) -> usize {
        let rope = ropey::Rope::from_str(&self.text);
        if forward {
            vr_core::text::next_grapheme_boundary(rope.slice(..), self.cursor)
        } else {
            vr_core::text::prev_grapheme_boundary(rope.slice(..), self.cursor)
        }
    }

    fn remove_chars(&mut self, from: usize, to: usize) {
        let (a, b) = (self.byte_at(from), self.byte_at(to));
        self.text.replace_range(a..b, "");
        self.cursor = from;
    }

    /// Editing keys (typing, Backspace, Delete, Left, Right, Home, End); true when the key
    /// was one of them. Keys with ctrl or alt are left to the caller.
    pub fn handle_key(&mut self, key: &KeyEvent) -> bool {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return false;
        }
        match key.code {
            KeyCode::Char(c) => self.insert_str(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace if self.cursor > 0 => {
                let from = self.step(false);
                self.remove_chars(from, self.cursor);
            }
            KeyCode::Delete => {
                let to = self.step(true);
                self.remove_chars(self.cursor, to);
            }
            KeyCode::Left => self.cursor = self.step(false),
            KeyCode::Right => self.cursor = self.step(true),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.chars().count(),
            KeyCode::Backspace => {}
            _ => return false,
        }
        true
    }

    /// Inserts pasted text at the cursor; line breaks and other control characters become
    /// spaces (a one-line input).
    pub fn insert_str(&mut self, s: &str) {
        let clean: String = s
            .replace("\r\n", "\n")
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let at = self.byte_at(self.cursor);
        self.text.insert_str(at, &clean);
        self.cursor += clean.chars().count();
    }

    /// The part of the text that fits in `width` cells with the cursor visible, and the
    /// cursor's cell offset in it.
    pub fn view(&self, width: u16) -> (String, u16) {
        let width = usize::from(width.max(1));
        let chars: Vec<char> = self.text.chars().collect();
        let cell = |c: &char| Span::raw(c.to_string()).width();
        // Drop chars from the left until the cursor (plus one cell for it) fits.
        let mut start = 0;
        while start < self.cursor
            && chars[start..self.cursor].iter().map(cell).sum::<usize>() + 1 > width
        {
            start += 1;
        }
        let mut out = String::new();
        let mut used = 0;
        for c in &chars[start..] {
            let w = cell(c);
            if used + w > width {
                break;
            }
            used += w;
            out.push(*c);
        }
        let x: usize = chars[start..self.cursor].iter().map(cell).sum();
        (out, x as u16)
    }
}

/// What a key did to a [`SecretInput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKey {
    /// The value changed (a character added, or everything cleared).
    Edited,
    /// A key of the field that changes nothing (cursor keys, Backspace on an empty field, a
    /// character that does not fit).
    Kept,
    /// Copy or cut: refused; the owner shows why. The clipboard is never touched.
    CopyRefused,
    /// Not a key of the field.
    NotMine,
}

/// A password or passphrase input (SEC-S2-8). Typing and paste append; Backspace and Delete
/// clear the whole value; the cursor never moves inside it; there is no undo; copy and cut
/// are refused. It is drawn as [`SECRET_MASK`] whatever its length. The bytes live in one
/// buffer reserved for [`MAX_SECRET_LEN`] bytes up front (never reallocated, so no copy is
/// left behind) and wiped on clear and drop. `Debug` prints no value; a clone holds no value.
pub struct SecretInput {
    value: Zeroizing<Vec<u8>>,
    /// A stored value exists and nothing was typed over it ("saved (type to replace)").
    saved: bool,
}

impl SecretInput {
    /// An empty field.
    pub fn new() -> SecretInput {
        SecretInput {
            value: Zeroizing::new(Vec::with_capacity(MAX_SECRET_LEN)),
            saved: false,
        }
    }

    /// An empty field showing that a stored value exists (Edit form).
    pub fn saved() -> SecretInput {
        let mut s = SecretInput::new();
        s.saved = true;
        s
    }

    /// Shows or hides the saved mark while nothing is typed; a typed value stays as it is.
    pub fn set_saved(&mut self, saved: bool) {
        if self.value.is_empty() {
            self.saved = saved;
        }
    }

    /// True when the field shows the saved mark (nothing typed over it).
    pub fn is_saved(&self) -> bool {
        self.saved
    }

    /// True when nothing is typed (the saved mark may show).
    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    /// Wipes the typed value and the saved mark.
    pub fn clear(&mut self) {
        self.value.zeroize();
        self.saved = false;
    }

    /// Moves the typed value out (no copy); the field is empty afterwards.
    pub fn take(&mut self) -> Option<Secret> {
        if self.value.is_empty() {
            return None;
        }
        let bytes = std::mem::replace(&mut *self.value, Vec::with_capacity(MAX_SECRET_LEN));
        self.saved = false;
        Some(Secret::new(bytes))
    }

    /// Typing appends, Backspace / Delete clear all, cursor keys do nothing, ctrl+c / ctrl+x
    /// are refused. Other keys with ctrl or alt (undo among them) are left to the caller.
    pub fn handle_key(&mut self, key: &KeyEvent) -> SecretKey {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char(c) if ctrl && !alt && matches!(c.to_ascii_lowercase(), 'c' | 'x') => {
                SecretKey::CopyRefused
            }
            _ if ctrl || alt => SecretKey::NotMine,
            KeyCode::Char(c) => {
                if self.push(c) {
                    SecretKey::Edited
                } else {
                    SecretKey::Kept
                }
            }
            KeyCode::Backspace | KeyCode::Delete => {
                let had = self.saved || !self.value.is_empty();
                self.clear();
                if had {
                    SecretKey::Edited
                } else {
                    SecretKey::Kept
                }
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End => SecretKey::Kept,
            _ => SecretKey::NotMine,
        }
    }

    /// Appends pasted text without its control characters (line breaks included); text that
    /// would pass [`MAX_SECRET_LEN`] bytes adds nothing. True when something was added.
    pub fn insert_str(&mut self, s: &str) -> bool {
        let bytes: usize = s
            .chars()
            .filter(|c| !c.is_control())
            .map(char::len_utf8)
            .sum();
        if bytes == 0 || self.value.len() + bytes > MAX_SECRET_LEN {
            return false;
        }
        for c in s.chars() {
            self.push(c);
        }
        true
    }

    /// Appends one character within the reserved buffer; false for a control character or
    /// one that does not fit.
    fn push(&mut self, c: char) -> bool {
        if c.is_control() || self.value.len() + c.len_utf8() > MAX_SECRET_LEN {
            return false;
        }
        let mut b = [0u8; 4];
        let n = c.encode_utf8(&mut b).len();
        self.value.extend_from_slice(&b[..n]);
        b.zeroize();
        self.saved = false;
        true
    }

    /// Cell offset of the still cursor: after the mask, or at the start of an empty field.
    fn cursor_cell(&self) -> u16 {
        if self.value.is_empty() && !self.saved {
            0
        } else {
            MASK_CELLS
        }
    }

    /// Draws the field in `area` (one row): the mask, the saved mark with `saved_note`, or the
    /// placeholder; returns the cursor's cell offset.
    fn draw(
        &self,
        buf: &mut ratatui::buffer::Buffer,
        area: Rect,
        placeholder: &str,
        saved_note: &str,
        theme: &Theme,
    ) -> u16 {
        let w = usize::from(area.width);
        buf.set_style(area, theme.input);
        if !self.value.is_empty() {
            buf.set_stringn(area.x, area.y, SECRET_MASK, w, theme.input);
        } else if self.saved {
            buf.set_stringn(area.x, area.y, SECRET_MASK, w, theme.input);
            if area.width > MASK_CELLS + 1 && !saved_note.is_empty() {
                buf.set_stringn(
                    area.x + MASK_CELLS + 1,
                    area.y,
                    saved_note,
                    w - usize::from(MASK_CELLS + 1),
                    theme.input.patch(theme.dim),
                );
            }
        } else {
            buf.set_stringn(area.x, area.y, placeholder, w, theme.input.patch(theme.dim));
        }
        self.cursor_cell().min(area.width.saturating_sub(1))
    }

    /// Start of the reserved buffer (tests: proves it is never reallocated).
    #[cfg(test)]
    pub(crate) fn buffer_ptr(&self) -> *const u8 {
        self.value.as_ptr()
    }
}

impl Default for SecretInput {
    fn default() -> SecretInput {
        SecretInput::new()
    }
}

/// A clone holds no typed value (only the saved mark): a secret is never duplicated.
impl Clone for SecretInput {
    fn clone(&self) -> SecretInput {
        let mut s = SecretInput::new();
        s.saved = self.saved;
        s
    }
}

impl fmt::Debug for SecretInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretInput(***)")
    }
}

/// The input guard of a [`ConfirmDialog`] (SEC-S2-17): every key and click is ignored until
/// `until`, which is `span` after the dialog opens and after each focus move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Guard {
    /// The button the guard protects (Accept): drawn dim while the guard runs.
    pub accept: usize,
    pub span: Duration,
    /// The button focused at open: Enter on it never chooses `accept`.
    start: usize,
    until: Instant,
}

impl Guard {
    /// The button focused at open.
    pub fn start(&self) -> usize {
        self.start
    }
}

/// A [`ConfirmDialog`] that answers by itself at `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timeout {
    pub at: Instant,
    pub result: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmDialog {
    pub title: String,
    pub message: String,
    pub buttons: Vec<String>,
    pub selected: usize,
    /// A last line of the message in the secondary colour (what else the answer implies).
    pub note: Option<String>,
    /// Draws the note in the dim colour instead of the note colour.
    pub note_dim: bool,
    /// A row under the buttons in the dim colour (the key hint).
    pub footer: Option<String>,
    /// First message row shown when the message is taller than the screen allows (Up/Down,
    /// PageUp/PageDown, the wheel); kept in range by the renderer.
    pub scroll: usize,
    /// Screen areas of the buttons in the last frame (mouse hit test).
    pub button_areas: Vec<Rect>,
    /// Input guard ([`ConfirmDialog::guarded`]).
    pub guard: Option<Guard>,
    /// Answer given when nobody answers in time ([`ConfirmDialog::timing_out`]).
    pub timeout: Option<Timeout>,
    /// Button answered by 'y'; 'n' cancels ([`ConfirmDialog::with_yes_no`]).
    pub yes: Option<usize>,
}

impl ConfirmDialog {
    pub fn new(title: impl Into<String>, message: impl Into<String>, buttons: &[&str]) -> Self {
        ConfirmDialog {
            title: title.into(),
            message: message.into(),
            buttons: buttons.iter().map(|b| (*b).to_string()).collect(),
            selected: 0,
            note: None,
            note_dim: false,
            footer: None,
            button_areas: Vec::new(),
            scroll: 0,
            guard: None,
            timeout: None,
            yes: None,
        }
    }

    /// 'y' chooses button `yes`, 'n' cancels; `yes` is also the default button (Enter).
    pub fn with_yes_no(mut self, yes: usize) -> Self {
        self.yes = Some(yes.min(self.buttons.len().saturating_sub(1)));
        self.starting_on(yes)
    }

    /// Starts with button `i` focused (the default Enter answers). With a guard, `i` is also
    /// the guard's start button, whether [`ConfirmDialog::guarded`] came before or after.
    pub fn starting_on(mut self, i: usize) -> Self {
        self.selected = i.min(self.buttons.len().saturating_sub(1));
        if let Some(g) = self.guard.as_mut() {
            g.start = self.selected;
        }
        self
    }

    /// Ignores every key and click for `span` from `now` (the open) and again after each focus
    /// move; button `accept` is drawn dim meanwhile. Enter on the button focused at open never
    /// chooses `accept`; arrows stop at the ends (Tab / Shift+Tab wrap), so from a last
    /// [Cancel] only Left or Tab reaches [Accept].
    pub fn guarded(mut self, accept: usize, span: Duration, now: Instant) -> Self {
        self.guard = Some(Guard {
            accept,
            span,
            start: self.selected,
            until: now + span,
        });
        self
    }

    /// Answers `result` when nobody answered `after` from `now` ([`ConfirmDialog::tick`]). A
    /// guarded dialog never times out as its guarded button: that result becomes Cancelled.
    pub fn timing_out(mut self, after: Duration, result: Outcome, now: Instant) -> Self {
        self.timeout = Some(Timeout {
            at: now + after,
            result,
        });
        self
    }

    /// True while the input guard ignores input.
    pub fn guard_running(&self, now: Instant) -> bool {
        self.guard.is_some_and(|g| now < g.until)
    }

    /// The timeout's answer once it is due (given once), else Pending.
    pub fn tick(&mut self, now: Instant) -> Outcome {
        if !self.timeout.as_ref().is_some_and(|t| now >= t.at) {
            return Outcome::Pending;
        }
        let Some(t) = self.timeout.take() else {
            return Outcome::Pending;
        };
        match (t.result, self.guard) {
            (Outcome::Chosen(b), Some(g)) if b == g.accept => Outcome::Cancelled,
            (r, _) => r,
        }
    }

    /// When the dialog next changes by itself (the guard ends, the timeout is due).
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let guard = self.guard.map(|g| g.until).filter(|u| *u > now);
        let timeout = self.timeout.as_ref().map(|t| t.at);
        guard.into_iter().chain(timeout).min()
    }

    /// [`ConfirmDialog::handle_key_at`] now.
    pub fn handle_key(&mut self, key: &KeyEvent) -> Outcome {
        self.handle_key_at(key, Instant::now())
    }

    /// Left/Right/Tab/Shift+Tab move (wrapping), Enter chooses, Esc cancels. Auto-repeat of a
    /// held Enter never chooses: the key that opened the dialog may still be held down. With a
    /// guard, a key at `now` (the time it was typed) inside the guard is dropped.
    pub fn handle_key_at(&mut self, key: &KeyEvent, now: Instant) -> Outcome {
        if self.guard_running(now) {
            return Outcome::Pending;
        }
        let n = self.buttons.len().max(1);
        let wrap = self.guard.is_none();
        let before = self.selected;
        match key.code {
            KeyCode::Esc => return Outcome::Cancelled,
            KeyCode::Char('n' | 'N') if self.yes.is_some() => return Outcome::Cancelled,
            KeyCode::Char('y' | 'Y') if self.yes.is_some() && key.kind != KeyEventKind::Repeat => {
                return Outcome::Chosen(self.yes.unwrap_or(0));
            }
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => {}
            KeyCode::Enter if !self.buttons.is_empty() => {
                return match self.guard {
                    Some(g) if self.selected == g.accept && g.accept == g.start => Outcome::Pending,
                    _ => Outcome::Chosen(self.selected),
                };
            }
            KeyCode::Right if !wrap => self.selected = (self.selected + 1).min(n - 1),
            KeyCode::Left if !wrap => self.selected = self.selected.saturating_sub(1),
            KeyCode::Right | KeyCode::Tab if !key.modifiers.contains(KeyModifiers::SHIFT) => {
                self.selected = (self.selected + 1) % n;
            }
            KeyCode::Left | KeyCode::BackTab | KeyCode::Tab => {
                self.selected = (self.selected + n - 1) % n;
            }
            // A message taller than the screen scrolls; the buttons stay where they are.
            KeyCode::Up => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down => self.scroll = self.scroll.saturating_add(1),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(SCROLL_PAGE),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_add(SCROLL_PAGE),
            _ => {}
        }
        if let Some(g) = &mut self.guard
            && self.selected != before
        {
            g.until = now + g.span;
        }
        Outcome::Pending
    }

    /// [`ConfirmDialog::handle_mouse_at`] now.
    pub fn handle_mouse(&mut self, ev: &MouseEvent) -> Outcome {
        self.handle_mouse_at(ev, Instant::now())
    }

    /// A left click on a button (as drawn in the last frame) chooses it; inside a guard every
    /// mouse event is dropped.
    pub fn handle_mouse_at(&mut self, ev: &MouseEvent, now: Instant) -> Outcome {
        if self.guard_running(now) {
            return Outcome::Pending;
        }
        match ev.kind {
            MouseEventKind::ScrollUp => {
                self.scroll = self.scroll.saturating_sub(1);
                return Outcome::Pending;
            }
            MouseEventKind::ScrollDown => {
                self.scroll = self.scroll.saturating_add(1);
                return Outcome::Pending;
            }
            _ => {}
        }
        if ev.kind != MouseEventKind::Down(MouseButton::Left) {
            return Outcome::Pending;
        }
        match self.button_at(ev.column, ev.row) {
            Some(i) => {
                self.selected = i;
                Outcome::Chosen(i)
            }
            None => Outcome::Pending,
        }
    }

    fn button_at(&self, x: u16, y: u16) -> Option<usize> {
        self.button_areas.iter().position(|r| contains(*r, x, y))
    }
}

fn contains(r: Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
}

/// Word wrap by display width; a word longer than `width` is cut by chars. A paragraph's
/// leading spaces stay as an indent on its first line.
pub fn wrap(text: &str, width: u16) -> Vec<String> {
    wrap_with(text, width, false)
}

/// [`wrap`] where a word that does not fit and is wider than half the line (a run such as
/// `@@@@…`) starts on the current line and fills it, instead of moving to a line of its own.
fn wrap_fill(text: &str, width: u16) -> Vec<String> {
    wrap_with(text, width, true)
}

fn wrap_with(text: &str, width: u16, fill: bool) -> Vec<String> {
    let width = usize::from(width.max(1));
    let w = |s: &str| Span::raw(s.to_string()).width();
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let rest = para.trim_start_matches(' ');
        let indent = (para.len() - rest.len()).min(width / 2);
        let mut line = " ".repeat(indent);
        let mut empty = true;
        for word in rest.split(' ') {
            let sep = usize::from(!empty);
            if w(&line) + sep + w(word) <= width {
                if sep == 1 {
                    line.push(' ');
                }
                line.push_str(word);
                empty = false;
                continue;
            }
            if fill && w(word) > width / 2 && !empty && w(&line) + 1 < width {
                line.push(' ');
            } else if !empty {
                lines.push(std::mem::take(&mut line));
            }
            empty = false;
            for c in word.chars() {
                if w(&line) + w(c.encode_utf8(&mut [0; 4])) > width {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(c);
            }
        }
        lines.push(line);
    }
    lines
}

/// [`wrap`] for a dialog's sentences: a last line of a single word takes the word before it
/// along, so no word is left alone under the text.
fn wrap_text(text: &str, width: u16) -> Vec<String> {
    let mut lines = wrap(text, width);
    let n = lines.len();
    if n < 2 || lines[n - 1].is_empty() || lines[n - 1].contains(' ') {
        return lines;
    }
    let w = |s: &str| Span::raw(s.to_string()).width();
    if let Some((head, word)) = lines[n - 2].rsplit_once(' ')
        && head.contains(' ')
        && w(word) + 1 + w(&lines[n - 1]) <= usize::from(width)
    {
        let (head, moved) = (head.to_string(), format!("{word} {}", lines[n - 1]));
        lines[n - 2] = head;
        lines[n - 1] = moved;
    }
    lines
}

/// Button labels as drawn ("[Save all]").
fn button_label(b: &str) -> String {
    format!("[{b}]")
}

/// Rows of buttons (indices) packed into `width` cells, one space apart.
fn button_rows(buttons: &[String], width: u16) -> Vec<Vec<usize>> {
    let width = usize::from(width);
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut used = 0;
    for (i, b) in buttons.iter().enumerate() {
        let bw = Span::raw(button_label(b)).width();
        match rows.last_mut() {
            Some(row) if used + 1 + bw <= width => {
                row.push(i);
                used += 1 + bw;
            }
            _ => {
                rows.push(vec![i]);
                used = bw;
            }
        }
    }
    rows
}

#[derive(Debug, Clone)]
pub struct PromptDialog {
    pub title: String,
    pub label: String,
    pub input: LineInput,
    /// Shown under the input until the next edit (e.g. "no such line").
    pub error: Option<String>,
    /// A secret prompt types into this field instead of `input` ([`PromptDialog::secret`]).
    pub secret: Option<SecretInput>,
    /// Set by a refused copy or cut; the owner takes it to show why.
    copy_refused: bool,
}

impl PromptDialog {
    pub fn new(title: impl Into<String>, label: impl Into<String>, initial: &str) -> Self {
        PromptDialog {
            title: title.into(),
            label: label.into(),
            input: LineInput::new(initial),
            error: None,
            secret: None,
            copy_refused: false,
        }
    }

    /// A prompt for a password or passphrase: a [`SecretInput`], Enter gives
    /// [`Outcome::SubmittedSecret`].
    pub fn secret(title: impl Into<String>, label: impl Into<String>) -> Self {
        let mut d = PromptDialog::new(title, label, "");
        d.secret = Some(SecretInput::new());
        d
    }

    /// Moves the typed secret out (after [`Outcome::SubmittedSecret`]).
    pub fn take_secret(&mut self) -> Option<Secret> {
        self.secret.as_mut().and_then(SecretInput::take)
    }

    /// True once after a copy or cut was refused.
    pub fn take_copy_refused(&mut self) -> bool {
        std::mem::take(&mut self.copy_refused)
    }

    /// Enter submits (not on auto-repeat), Esc cancels, editing keys edit and clear the error.
    pub fn handle_key(&mut self, key: &KeyEvent) -> Outcome {
        match key.code {
            KeyCode::Esc => Outcome::Cancelled,
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => Outcome::Pending,
            KeyCode::Enter if self.secret.is_some() => Outcome::SubmittedSecret,
            KeyCode::Enter => Outcome::Submitted(self.input.text().to_string()),
            _ => {
                let edited = match &mut self.secret {
                    Some(s) => match s.handle_key(key) {
                        SecretKey::Edited => true,
                        SecretKey::CopyRefused => {
                            self.copy_refused = true;
                            false
                        }
                        SecretKey::Kept | SecretKey::NotMine => false,
                    },
                    None => self.input.handle_key(key),
                };
                if edited {
                    self.error = None;
                }
                Outcome::Pending
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum DialogWidget {
    Confirm(ConfirmDialog),
    Prompt(PromptDialog),
}

impl DialogWidget {
    pub fn handle_key(&mut self, key: &KeyEvent) -> Outcome {
        self.handle_key_at(key, Instant::now())
    }

    /// A key typed at `now` (a guarded confirm judges it by that time).
    pub fn handle_key_at(&mut self, key: &KeyEvent, now: Instant) -> Outcome {
        match self {
            DialogWidget::Confirm(d) => d.handle_key_at(key, now),
            DialogWidget::Prompt(d) => d.handle_key(key),
        }
    }

    pub fn handle_mouse(&mut self, ev: &MouseEvent) -> Outcome {
        self.handle_mouse_at(ev, Instant::now())
    }

    /// A mouse event at `now` (a guarded confirm judges it by that time).
    pub fn handle_mouse_at(&mut self, ev: &MouseEvent, now: Instant) -> Outcome {
        match self {
            DialogWidget::Confirm(d) => d.handle_mouse_at(ev, now),
            DialogWidget::Prompt(_) => Outcome::Pending,
        }
    }

    /// A left click at the cell at `now` would choose a button.
    pub(crate) fn click_target(&self, x: u16, y: u16, now: Instant) -> bool {
        match self {
            DialogWidget::Confirm(d) => !d.guard_running(now) && d.button_at(x, y).is_some(),
            DialogWidget::Prompt(_) => false,
        }
    }

    pub fn handle_paste(&mut self, text: &str) {
        if let DialogWidget::Prompt(d) = self {
            let edited = match &mut d.secret {
                Some(s) => s.insert_str(text),
                None => {
                    d.input.insert_str(text);
                    true
                }
            };
            if edited {
                d.error = None;
            }
        }
    }

    /// A timed-out confirm's answer, else Pending (call once per loop pass).
    pub fn tick(&mut self, now: Instant) -> Outcome {
        match self {
            DialogWidget::Confirm(d) => d.tick(now),
            DialogWidget::Prompt(_) => Outcome::Pending,
        }
    }

    /// When the dialog must be drawn again or answers by itself (guard end, timeout).
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        match self {
            DialogWidget::Confirm(d) => d.next_wake(now),
            DialogWidget::Prompt(_) => None,
        }
    }

    /// True once after a secret prompt refused a copy or cut.
    pub fn take_copy_refused(&mut self) -> bool {
        match self {
            DialogWidget::Prompt(d) => d.take_copy_refused(),
            DialogWidget::Confirm(_) => false,
        }
    }

    /// Draws the dialog centred in `area`.
    #[cfg(test)]
    pub fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Theme, lang: Lang) {
        self.render_at(frame, area, theme, lang, Instant::now());
    }

    /// [`DialogWidget::render`] at `now`: a guarded button is dim while its guard runs.
    #[cfg(test)]
    pub fn render_at(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        lang: Lang,
        now: Instant,
    ) {
        self.draw_at(frame, area, theme, lang, now);
    }

    /// [`DialogWidget::render_at`] that returns the cells the dialog covers.
    pub fn draw_at(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
        lang: Lang,
        now: Instant,
    ) -> Option<Rect> {
        if area.width < 8 || area.height < 3 {
            return None;
        }
        // Inner text width: as wide as the content needs, at most 60 cells, never wider
        // than the screen minus the borders and one cell of padding each side.
        let max_inner = area.width.saturating_sub(4).clamp(1, 60);
        let (title, wanted) = match &*self {
            DialogWidget::Confirm(d) => {
                let buttons: usize = d
                    .buttons
                    .iter()
                    .map(|b| Span::raw(button_label(b)).width() + 1)
                    .sum();
                let msg = d
                    .message
                    .split('\n')
                    .map(|l| Span::raw(l.to_string()).width())
                    .max()
                    .into_iter()
                    .chain(d.note.iter().map(|n| Span::raw(n.as_str()).width()))
                    .chain(d.footer.iter().map(|n| Span::raw(n.as_str()).width()))
                    .max()
                    .unwrap_or(0);
                (d.title.clone(), msg.max(buttons))
            }
            DialogWidget::Prompt(d) => (d.title.clone(), 48),
        };
        let title_w = Span::raw(title.clone()).width() + 2;
        let inner_w = (wanted.max(title_w).min(usize::from(u16::MAX)) as u16).clamp(1, max_inner);

        enum Row {
            Text(String, ratatui::style::Style),
            Input,
            Buttons(Vec<usize>),
        }
        let mut rows: Vec<Row> = Vec::new();
        let max_rows = usize::from(area.height.saturating_sub(2)).max(1);
        let mut confirm_scroll = 0usize;
        match &*self {
            DialogWidget::Confirm(d) => {
                let mut text: Vec<Row> = Vec::new();
                for l in wrap_text(&d.message, inner_w) {
                    text.push(Row::Text(l, ratatui::style::Style::default()));
                }
                let note_style = if d.note_dim {
                    Some(theme.dim)
                } else {
                    theme
                        .note
                        .fg
                        .map(|fg| ratatui::style::Style::default().fg(fg))
                };
                if let (Some(note), Some(style)) = (&d.note, note_style) {
                    for l in wrap_fill(note, inner_w) {
                        text.push(Row::Text(l, style));
                    }
                }
                let buttons = button_rows(&d.buttons, inner_w);
                let footer = d
                    .footer
                    .as_deref()
                    .map_or_else(Vec::new, |f| wrap_text(f, inner_w));
                // A message taller than the screen scrolls (never cut unseen): a window of it
                // and one cue row with the lines shown; the blank row, the buttons and the
                // footer stay.
                let room = max_rows.saturating_sub(1 + buttons.len() + footer.len());
                let total = text.len();
                if total > room && room >= 2 {
                    let shown = room - 1;
                    let top = d.scroll.min(total - shown);
                    confirm_scroll = top;
                    rows.extend(text.into_iter().skip(top).take(shown));
                    rows.push(Row::Text(
                        format!("↑↓ {}–{}/{total}", top + 1, top + shown),
                        theme.dim,
                    ));
                } else {
                    rows.extend(text);
                }
                rows.push(Row::Text(String::new(), ratatui::style::Style::default()));
                for r in buttons {
                    rows.push(Row::Buttons(r));
                }
                for l in footer {
                    rows.push(Row::Text(l, theme.dim));
                }
            }
            DialogWidget::Prompt(d) => {
                for l in wrap(&d.label, inner_w) {
                    rows.push(Row::Text(l, ratatui::style::Style::default()));
                }
                rows.push(Row::Input);
                if let Some(e) = &d.error {
                    for l in wrap(e, inner_w) {
                        rows.push(Row::Text(l, theme.error));
                    }
                }
                for l in wrap(t(lang, "dialog.prompt_keys"), inner_w) {
                    rows.push(Row::Text(l, theme.dim));
                }
            }
        }
        // On a short screen the input and the buttons stay: message rows go first.
        while rows.len() > max_rows {
            match rows.iter().position(|r| matches!(r, Row::Text(..))) {
                Some(i) => {
                    rows.remove(i);
                }
                None => rows.truncate(max_rows),
            }
        }

        let w = inner_w + 4;
        let h = rows.len() as u16 + 2;
        let rect = Rect::new(
            area.x + (area.width - w) / 2,
            area.y + (area.height - h) / 2,
            w,
            h,
        );
        let buf = frame.buffer_mut();
        ratatui::widgets::Widget::render(ratatui::widgets::Clear, rect, buf);
        let block = ratatui::widgets::Block::bordered()
            .title(format!(" {title} "))
            .style(theme.popup)
            .border_style(theme.popup_border);
        ratatui::widgets::Widget::render(block, rect, buf);

        let x0 = rect.x + 2;
        let mut cursor = None;
        let mut button_areas = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let y = rect.y + 1 + i as u16;
            match row {
                Row::Text(t, style) => {
                    buf.set_stringn(x0, y, t, usize::from(inner_w), theme.popup.patch(*style));
                }
                Row::Input => {
                    if let DialogWidget::Prompt(d) = &*self
                        && let Some(s) = &d.secret
                    {
                        let cx = s.draw(buf, Rect::new(x0, y, inner_w, 1), "", "", theme);
                        cursor = Some((x0 + cx, y));
                    } else if let DialogWidget::Prompt(d) = &*self {
                        let (shown, cx) = d.input.view(inner_w);
                        buf.set_style(Rect::new(x0, y, inner_w, 1), theme.input);
                        buf.set_stringn(x0, y, shown, usize::from(inner_w), theme.input);
                        cursor = Some((x0 + cx.min(inner_w - 1), y));
                    }
                }
                Row::Buttons(idxs) => {
                    let DialogWidget::Confirm(d) = &*self else {
                        continue;
                    };
                    let mut x = x0;
                    let guarded = d.guard.filter(|_| d.guard_running(now)).map(|g| g.accept);
                    for &b in idxs {
                        let label = button_label(&d.buttons[b]);
                        let mut style = if b == d.selected {
                            theme.button_selected
                        } else {
                            theme.button
                        };
                        if guarded == Some(b) {
                            style = style.patch(theme.dim);
                        }
                        let bw = (Span::raw(label.clone()).width() as u16).min(x0 + inner_w - x);
                        buf.set_stringn(x, y, &label, usize::from(bw), style);
                        button_areas.push((b, Rect::new(x, y, bw, 1)));
                        x += bw + 1;
                    }
                }
            }
        }
        if let DialogWidget::Confirm(d) = self {
            d.scroll = confirm_scroll;
            button_areas.sort_by_key(|(b, _)| *b);
            d.button_areas = button_areas.into_iter().map(|(_, r)| r).collect();
        }
        if let Some(pos) = cursor {
            frame.set_cursor_position(pos);
        }
        Some(rect)
    }
}

/// Colour role of a form line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Dim,
    Ok,
    Warning,
    /// A validation message: cleared when its field is edited.
    Error,
}

impl Tone {
    fn style(self, theme: &Theme) -> Style {
        match self {
            Tone::Plain => Style::default(),
            Tone::Dim => theme.dim,
            Tone::Ok => theme.ok,
            Tone::Warning => theme.warning,
            Tone::Error => theme.error,
        }
    }
}

/// One line of form text (wrapped when drawn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormLine {
    pub text: String,
    pub tone: Tone,
}

impl FormLine {
    pub fn new(text: impl Into<String>, tone: Tone) -> FormLine {
        FormLine {
            text: text.into(),
            tone,
        }
    }
}

/// The input of a form field.
#[derive(Debug)]
pub enum FieldInput {
    Text(LineInput),
    /// Digits only, drawn `width` cells wide.
    Number {
        input: LineInput,
        width: u16,
    },
    Secret(SecretInput),
    /// One choice of `options`; Left / Right change it while the field has the focus.
    Radio {
        options: Vec<String>,
        chosen: usize,
    },
}

/// One labelled row of a [`FormDialog`].
#[derive(Debug)]
pub struct FormField {
    pub label: String,
    pub input: FieldInput,
    /// Dim text in an empty input, gone on the first typed character.
    pub placeholder: String,
    /// Dim text after a secret field's saved mark (e.g. "saved (type to replace)").
    pub saved_note: String,
    /// Not drawn and skipped by Tab (e.g. the rows of another sign-in method).
    pub hidden: bool,
    /// Draws `!` after the label: the field failed validation. Cleared by an edit.
    pub invalid: bool,
    /// Lines under the input: a validation message (`Tone::Error`, cleared by an edit), a
    /// warning or a note.
    pub messages: Vec<FormLine>,
}

impl FormField {
    fn with(label: impl Into<String>, input: FieldInput) -> FormField {
        FormField {
            label: label.into(),
            input,
            placeholder: String::new(),
            saved_note: String::new(),
            hidden: false,
            invalid: false,
            messages: Vec::new(),
        }
    }

    pub fn text(label: impl Into<String>, value: &str, placeholder: impl Into<String>) -> Self {
        let mut f = FormField::with(label, FieldInput::Text(LineInput::new(value)));
        f.placeholder = placeholder.into();
        f
    }

    pub fn number(label: impl Into<String>, value: &str, width: u16) -> FormField {
        let input = LineInput::new(value);
        FormField::with(label, FieldInput::Number { input, width })
    }

    /// A secret field; `saved` shows the saved mark with `saved_note`.
    pub fn secret(
        label: impl Into<String>,
        saved: bool,
        placeholder: impl Into<String>,
        saved_note: impl Into<String>,
    ) -> FormField {
        let input = if saved {
            SecretInput::saved()
        } else {
            SecretInput::new()
        };
        let mut f = FormField::with(label, FieldInput::Secret(input));
        f.placeholder = placeholder.into();
        f.saved_note = saved_note.into();
        f
    }

    pub fn radio(label: impl Into<String>, options: &[&str], chosen: usize) -> FormField {
        let options: Vec<String> = options.iter().map(|o| (*o).to_string()).collect();
        let chosen = chosen.min(options.len().saturating_sub(1));
        FormField::with(label, FieldInput::Radio { options, chosen })
    }

    /// An edit clears the validation mark and messages.
    fn edited(&mut self) {
        self.invalid = false;
        self.messages.retain(|m| m.tone != Tone::Error);
    }
}

/// Where a form's focus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFocus {
    Field(usize),
    Button(usize),
}

/// What a key, click or paste did to a form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormEvent {
    /// Nothing for the owner (focus moved, ignored key).
    None,
    /// Field `i`'s value (or choice) changed.
    Changed(usize),
    /// Button `b` was run (Enter on it or a click; Enter on a field runs `enter_button`).
    Pressed(usize),
    /// Esc.
    Cancelled,
    /// Copy or cut in a secret field: refused, the clipboard untouched; the owner says why.
    CopyRefused,
}

/// A mouse target of the last frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormHit {
    Field(usize),
    Option(usize, usize),
    Button(usize),
}

/// A modal form of labelled fields (UI spec S3): the confirm dialog's frame, a 14-cell label
/// column, `›` before the focused row, then lines under the fields, a result line (up to 2
/// rows) above the buttons and a key hint. Keys: Tab / Shift+Tab move over the shown fields
/// and the buttons (wrapping); Left / Right change a radio choice, move a text cursor, or move
/// between buttons; Enter runs the focused button, elsewhere `enter_button`; Esc cancels. A
/// screen too short for the form shows the part around the focus.
#[derive(Debug)]
pub struct FormDialog {
    pub title: String,
    /// Lines above the fields (e.g. "Connected now: …").
    pub top: Vec<FormLine>,
    pub fields: Vec<FormField>,
    /// Lines under the fields (e.g. where secrets are kept).
    pub footer: Vec<FormLine>,
    /// Up to 2 rows above the buttons (a test result); empty = a blank row.
    pub result: Vec<FormLine>,
    pub buttons: Vec<String>,
    /// The first `left_buttons` buttons sit at the left, the others at the right.
    pub left_buttons: usize,
    /// Buttons drawn dim that Enter and clicks do not run (e.g. a test already running).
    pub disabled: Vec<usize>,
    /// The button Enter runs when a field has the focus.
    pub enter_button: usize,
    /// Dim hint under the buttons.
    pub keys_hint: String,
    focus: FormFocus,
    scroll: usize,
    hits: Vec<(Rect, FormHit)>,
}

impl FormDialog {
    pub fn new(
        title: impl Into<String>,
        fields: Vec<FormField>,
        buttons: &[&str],
        enter_button: usize,
    ) -> FormDialog {
        let mut f = FormDialog {
            title: title.into(),
            top: Vec::new(),
            fields,
            footer: Vec::new(),
            result: Vec::new(),
            buttons: buttons.iter().map(|b| (*b).to_string()).collect(),
            left_buttons: 0,
            disabled: Vec::new(),
            enter_button,
            keys_hint: String::new(),
            focus: FormFocus::Field(0),
            scroll: 0,
            hits: Vec::new(),
        };
        f.fix_focus();
        f
    }

    pub fn focus(&self) -> FormFocus {
        self.focus
    }

    /// Moves the focus (e.g. to the first invalid field); a hidden or unknown target is ignored.
    pub fn set_focus(&mut self, to: FormFocus) {
        if self.order().contains(&to) {
            self.focus = to;
        }
    }

    /// Text of a text or number field.
    pub fn text(&self, i: usize) -> Option<&str> {
        match &self.fields.get(i)?.input {
            FieldInput::Text(input) | FieldInput::Number { input, .. } => Some(input.text()),
            _ => None,
        }
    }

    /// Choice of a radio field.
    pub fn chosen(&self, i: usize) -> Option<usize> {
        match &self.fields.get(i)?.input {
            FieldInput::Radio { chosen, .. } => Some(*chosen),
            _ => None,
        }
    }

    pub fn secret(&self, i: usize) -> Option<&SecretInput> {
        match &self.fields.get(i)?.input {
            FieldInput::Secret(s) => Some(s),
            _ => None,
        }
    }

    pub fn secret_mut(&mut self, i: usize) -> Option<&mut SecretInput> {
        match &mut self.fields.get_mut(i)?.input {
            FieldInput::Secret(s) => Some(s),
            _ => None,
        }
    }

    /// Moves a secret field's typed value out (Save).
    pub fn take_secret(&mut self, i: usize) -> Option<Secret> {
        self.secret_mut(i).and_then(SecretInput::take)
    }

    /// Wipes every secret field (Cancel, close; dropping the form does the same).
    pub fn clear_secrets(&mut self) {
        for f in &mut self.fields {
            if let FieldInput::Secret(s) = &mut f.input {
                s.clear();
            }
        }
    }

    /// Focus stops in Tab order: shown fields, then buttons.
    fn order(&self) -> Vec<FormFocus> {
        let fields = (self.fields.iter().enumerate())
            .filter(|(_, f)| !f.hidden)
            .map(|(i, _)| FormFocus::Field(i));
        fields
            .chain((0..self.buttons.len()).map(FormFocus::Button))
            .collect()
    }

    /// A focus on a hidden or missing target goes to the first stop.
    fn fix_focus(&mut self) {
        let order = self.order();
        if !order.contains(&self.focus)
            && let Some(first) = order.first()
        {
            self.focus = *first;
        }
    }

    fn move_focus(&mut self, forward: bool) {
        self.fix_focus();
        let order = self.order();
        let n = order.len();
        if let Some(at) = order.iter().position(|f| *f == self.focus) {
            self.focus = order[if forward {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            }];
        }
    }

    fn press(&self, b: usize) -> FormEvent {
        if b < self.buttons.len() && !self.disabled.contains(&b) {
            FormEvent::Pressed(b)
        } else {
            FormEvent::None
        }
    }

    pub fn handle_key(&mut self, key: &KeyEvent) -> FormEvent {
        self.fix_focus();
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Esc => return FormEvent::Cancelled,
            KeyCode::Enter if key.kind == KeyEventKind::Repeat => return FormEvent::None,
            KeyCode::Enter => {
                return match self.focus {
                    FormFocus::Button(b) => self.press(b),
                    FormFocus::Field(_) => self.press(self.enter_button),
                };
            }
            KeyCode::Tab if !shift => {
                self.move_focus(true);
                return FormEvent::None;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.move_focus(false);
                return FormEvent::None;
            }
            _ => {}
        }
        let i = match self.focus {
            FormFocus::Button(b) => {
                let last = self.buttons.len().saturating_sub(1);
                match key.code {
                    KeyCode::Left => self.focus = FormFocus::Button(b.saturating_sub(1)),
                    KeyCode::Right => self.focus = FormFocus::Button((b + 1).min(last)),
                    _ => {}
                }
                return FormEvent::None;
            }
            FormFocus::Field(i) => i,
        };
        let changed = match &mut self.fields[i].input {
            FieldInput::Radio { options, chosen } => {
                let before = *chosen;
                match key.code {
                    KeyCode::Left => *chosen = chosen.saturating_sub(1),
                    KeyCode::Right => *chosen = (*chosen + 1).min(options.len().saturating_sub(1)),
                    _ => {}
                }
                *chosen != before
            }
            FieldInput::Secret(s) => match s.handle_key(key) {
                SecretKey::Edited => true,
                SecretKey::CopyRefused => return FormEvent::CopyRefused,
                SecretKey::Kept | SecretKey::NotMine => false,
            },
            FieldInput::Number { input, .. } => match key.code {
                KeyCode::Char(c) if !c.is_ascii_digit() => false,
                _ => line_edit(input, key),
            },
            FieldInput::Text(input) => line_edit(input, key),
        };
        if changed {
            self.fields[i].edited();
            FormEvent::Changed(i)
        } else {
            FormEvent::None
        }
    }

    /// Pasted text goes into the focused text, number (digits only) or secret field.
    pub fn handle_paste(&mut self, text: &str) -> FormEvent {
        self.fix_focus();
        let FormFocus::Field(i) = self.focus else {
            return FormEvent::None;
        };
        let changed = match &mut self.fields[i].input {
            FieldInput::Text(input) => {
                input.insert_str(text);
                !text.is_empty()
            }
            FieldInput::Number { input, .. } => {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                input.insert_str(&digits);
                !digits.is_empty()
            }
            FieldInput::Secret(s) => s.insert_str(text),
            FieldInput::Radio { .. } => false,
        };
        if changed {
            self.fields[i].edited();
            FormEvent::Changed(i)
        } else {
            FormEvent::None
        }
    }

    /// A left click focuses a field, chooses a radio option or runs a button (as drawn in the
    /// last frame).
    pub fn handle_mouse(&mut self, ev: &MouseEvent) -> FormEvent {
        if ev.kind != MouseEventKind::Down(MouseButton::Left) {
            return FormEvent::None;
        }
        let Some(hit) = self.hit_at(ev.column, ev.row) else {
            return FormEvent::None;
        };
        match hit {
            FormHit::Button(b) => {
                self.focus = FormFocus::Button(b);
                self.press(b)
            }
            FormHit::Field(i) => {
                self.focus = FormFocus::Field(i);
                FormEvent::None
            }
            FormHit::Option(i, k) => {
                self.focus = FormFocus::Field(i);
                match &mut self.fields[i].input {
                    FieldInput::Radio { chosen, .. } if *chosen != k => {
                        *chosen = k;
                        self.fields[i].edited();
                        FormEvent::Changed(i)
                    }
                    _ => FormEvent::None,
                }
            }
        }
    }

    fn hit_at(&self, x: u16, y: u16) -> Option<FormHit> {
        (self.hits.iter())
            .find(|(r, _)| contains(*r, x, y))
            .map(|(_, h)| *h)
    }

    /// A button that runs or a radio option is at the cell; a field takes text.
    pub(crate) fn click_target(&self, x: u16, y: u16) -> bool {
        match self.hit_at(x, y) {
            Some(FormHit::Button(b)) => !self.disabled.contains(&b),
            Some(FormHit::Option(..)) => true,
            Some(FormHit::Field(_)) | None => false,
        }
    }

    /// Draws the form centred in `area` (inner width `min(width − 4, 60)`).
    #[cfg(test)]
    pub fn render(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        self.draw(frame, area, theme);
    }

    /// [`FormDialog::render`] that returns the cells the form covers.
    pub fn draw(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) -> Option<Rect> {
        if area.width < 8 || area.height < 3 {
            return None;
        }
        self.fix_focus();
        enum FRow {
            /// Text at a cell offset from the inner left edge.
            Text(String, Style, u16),
            /// A text, number or secret field's row.
            Field(usize),
            /// A row of radio options (`true` = the first, with the label).
            Radio(usize, Vec<usize>, bool),
            /// Buttons (`true` = one row split into a left and a right group).
            Buttons(Vec<usize>, bool),
        }
        let inner_w = area.width.saturating_sub(4).clamp(1, MAX_INNER);
        let label_w = LABEL_CELLS.min(inner_w / 2);
        let input_w = (inner_w - label_w).max(1);
        // Each row with the focus stop it belongs to (scrolling keeps the focus in view).
        let mut rows: Vec<(FRow, Option<FormFocus>)> = Vec::new();
        let text = |rows: &mut Vec<(FRow, Option<FormFocus>)>,
                    l: &FormLine,
                    w: u16,
                    x: u16,
                    tag: Option<FormFocus>| {
            for s in wrap(&l.text, w) {
                rows.push((FRow::Text(s, l.tone.style(theme), x), tag));
            }
        };
        for l in &self.top {
            text(&mut rows, l, inner_w, 0, None);
        }
        rows.push((FRow::Text(String::new(), Style::default(), 0), None));
        for (i, f) in self.fields.iter().enumerate().filter(|(_, f)| !f.hidden) {
            let tag = Some(FormFocus::Field(i));
            match &f.input {
                FieldInput::Radio { options, .. } => {
                    for (k, r) in option_rows(options, input_w).into_iter().enumerate() {
                        rows.push((FRow::Radio(i, r, k == 0), tag));
                    }
                }
                _ => rows.push((FRow::Field(i), tag)),
            }
            for m in &f.messages {
                text(&mut rows, m, input_w, label_w, tag);
            }
        }
        rows.push((FRow::Text(String::new(), Style::default(), 0), None));
        for l in &self.footer {
            text(&mut rows, l, inner_w, 0, None);
        }
        let result: Vec<(FRow, Option<FormFocus>)> = (self.result.iter())
            .flat_map(|l| {
                wrap(&l.text, inner_w)
                    .into_iter()
                    .map(|s| (FRow::Text(s, l.tone.style(theme), 0), None))
            })
            .take(RESULT_ROWS)
            .collect();
        if !result.is_empty() {
            rows.extend(result);
        } else if !self.footer.is_empty() {
            rows.push((FRow::Text(String::new(), Style::default(), 0), None));
        }
        let first_button_row = rows.len();
        let width_of = |bs: &[String]| -> usize {
            bs.iter()
                .map(|b| Span::raw(button_label(b)).width())
                .sum::<usize>()
                + bs.len().saturating_sub(1)
        };
        let split = self.left_buttons.min(self.buttons.len());
        let (left, right) = self.buttons.split_at(split);
        let gap = usize::from(!left.is_empty() && !right.is_empty());
        if width_of(left) + gap + width_of(right) <= usize::from(inner_w) {
            rows.push((FRow::Buttons((0..self.buttons.len()).collect(), true), None));
        } else {
            for r in button_rows(&self.buttons, inner_w) {
                rows.push((FRow::Buttons(r, false), None));
            }
        }
        let hint = FormLine::new(self.keys_hint.clone(), Tone::Dim);
        if !hint.text.is_empty() {
            text(&mut rows, &hint, inner_w, 0, None);
        }

        // Rows the focus needs in view: its field (with the top for the first stop), or the
        // buttons down to the end.
        let max_rows = usize::from(area.height.saturating_sub(2)).max(1);
        let (a, b) = match self.focus {
            FormFocus::Button(_) => (first_button_row, rows.len() - 1),
            FormFocus::Field(i) => {
                let tagged = |r: &&(FRow, Option<FormFocus>)| r.1 == Some(self.focus);
                let a = rows.iter().position(|r| tagged(&r)).unwrap_or(0);
                let b = rows.iter().rposition(|r| tagged(&r)).unwrap_or(a);
                let first = self.order().first() == Some(&FormFocus::Field(i));
                (if first { 0 } else { a }, b)
            }
        };
        if rows.len() <= max_rows {
            self.scroll = 0;
        } else {
            if b >= self.scroll + max_rows {
                self.scroll = b + 1 - max_rows;
            }
            if a < self.scroll {
                self.scroll = a;
            }
            self.scroll = self.scroll.min(rows.len() - max_rows);
        }
        let shown = rows.len().min(max_rows);

        let w = inner_w + 4;
        let h = shown as u16 + 2;
        let rect = Rect::new(
            area.x + (area.width - w) / 2,
            area.y + (area.height - h) / 2,
            w,
            h,
        );
        let buf = frame.buffer_mut();
        ratatui::widgets::Widget::render(ratatui::widgets::Clear, rect, buf);
        let block = ratatui::widgets::Block::bordered()
            .title(format!(" {} ", self.title))
            .style(theme.popup)
            .border_style(theme.popup_border);
        ratatui::widgets::Widget::render(block, rect, buf);

        let x0 = rect.x + 2;
        let xi = x0 + label_w;
        let mut cursor = None;
        let mut hits = Vec::new();
        for (n, (row, _)) in rows.iter().skip(self.scroll).take(shown).enumerate() {
            let y = rect.y + 1 + n as u16;
            let label = |buf: &mut ratatui::buffer::Buffer, i: usize| {
                let f = &self.fields[i];
                if self.focus == FormFocus::Field(i) {
                    buf.set_string(x0 - 1, y, "›", theme.popup);
                }
                // Every label keeps the last cell of the column as the gap before the input. An
                // invalid one is cut with `…` to leave room for " !" before that gap, so the
                // mark is drawn whatever the label length.
                let lw = usize::from(label_w.saturating_sub(1));
                let l = if f.invalid {
                    let room = lw.saturating_sub(2);
                    let text = if room == 0 {
                        String::new()
                    } else {
                        crate::ui::explorer::fit(&f.label, room)
                    };
                    format!("{text} !")
                } else {
                    f.label.clone()
                };
                buf.set_stringn(x0, y, l, lw, theme.popup);
            };
            match row {
                FRow::Text(s, style, x) => {
                    let room = usize::from(inner_w - x);
                    buf.set_stringn(x0 + x, y, s, room, theme.popup.patch(*style));
                }
                FRow::Field(i) => {
                    let i = *i;
                    label(buf, i);
                    hits.push((Rect::new(x0 - 1, y, inner_w + 1, 1), FormHit::Field(i)));
                    let f = &self.fields[i];
                    let focused = self.focus == FormFocus::Field(i);
                    let cx = match &f.input {
                        FieldInput::Text(input) => {
                            draw_line(buf, Rect::new(xi, y, input_w, 1), input, f, theme)
                        }
                        FieldInput::Number { input, width } => {
                            let iw = (*width).clamp(1, input_w);
                            draw_line(buf, Rect::new(xi, y, iw, 1), input, f, theme)
                        }
                        FieldInput::Secret(s) => s.draw(
                            buf,
                            Rect::new(xi, y, input_w, 1),
                            &f.placeholder,
                            &f.saved_note,
                            theme,
                        ),
                        FieldInput::Radio { .. } => 0,
                    };
                    if focused {
                        cursor = Some((xi + cx, y));
                    }
                }
                FRow::Radio(i, opts, first) => {
                    let i = *i;
                    if *first {
                        label(buf, i);
                    }
                    let FieldInput::Radio { options, chosen } = &self.fields[i].input else {
                        continue;
                    };
                    let focused = self.focus == FormFocus::Field(i);
                    let mut x = xi;
                    for &k in opts {
                        let s = option_label(&options[k], k == *chosen);
                        let ow = (Span::raw(s.clone()).width() as u16).min(xi + input_w - x);
                        let style = if focused && k == *chosen {
                            theme.list_selected
                        } else {
                            theme.popup
                        };
                        buf.set_stringn(x, y, &s, usize::from(ow), style);
                        hits.push((Rect::new(x, y, ow, 1), FormHit::Option(i, k)));
                        x += ow + 2;
                    }
                    hits.push((Rect::new(x0 - 1, y, inner_w + 1, 1), FormHit::Field(i)));
                }
                FRow::Buttons(idxs, split_row) => {
                    let mut x = x0;
                    for (at, &b) in idxs.iter().enumerate() {
                        if *split_row && at == split {
                            x = x0 + inner_w - width_of(right) as u16;
                        }
                        let label = button_label(&self.buttons[b]);
                        let mut style = if self.focus == FormFocus::Button(b) {
                            theme.button_selected
                        } else {
                            theme.button
                        };
                        if self.disabled.contains(&b) {
                            style = style.patch(theme.dim);
                        }
                        let bw = (Span::raw(label.clone()).width() as u16).min(x0 + inner_w - x);
                        buf.set_stringn(x, y, &label, usize::from(bw), style);
                        hits.push((Rect::new(x, y, bw, 1), FormHit::Button(b)));
                        x += bw + 1;
                    }
                }
            }
        }
        self.hits = hits;
        if let Some(pos) = cursor {
            frame.set_cursor_position(pos);
        }
        Some(rect)
    }
}

/// [`LineInput::handle_key`]; true when the text changed (not for cursor moves).
fn line_edit(input: &mut LineInput, key: &KeyEvent) -> bool {
    let before = input.text().to_owned();
    input.handle_key(key);
    input.text() != before
}

/// Draws a text or number input in `area`: the text with its cursor, or the dim placeholder;
/// returns the cursor's cell offset.
fn draw_line(
    buf: &mut ratatui::buffer::Buffer,
    area: Rect,
    input: &LineInput,
    field: &FormField,
    theme: &Theme,
) -> u16 {
    let w = usize::from(area.width);
    buf.set_style(area, theme.input);
    if input.text().is_empty() {
        let dim = theme.input.patch(theme.dim);
        buf.set_stringn(area.x, area.y, &field.placeholder, w, dim);
        return 0;
    }
    let (shown, cx) = input.view(area.width);
    buf.set_stringn(area.x, area.y, shown, w, theme.input);
    cx.min(area.width.saturating_sub(1))
}

/// A radio option as drawn: `(•) Password` or `( ) Default`.
fn option_label(option: &str, chosen: bool) -> String {
    format!("({}) {option}", if chosen { '•' } else { ' ' })
}

/// Radio options (indices) packed into rows of `width` cells, two spaces apart.
fn option_rows(options: &[String], width: u16) -> Vec<Vec<usize>> {
    let width = usize::from(width);
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut used = 0;
    for (i, o) in options.iter().enumerate() {
        let ow = Span::raw(option_label(o, false)).width();
        match rows.last_mut() {
            Some(row) if used + 2 + ow <= width => {
                row.push(i);
                used += 2 + ow;
            }
            _ => {
                rows.push(vec![i]);
                used = ow;
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn line_input_edits_at_the_cursor() {
        let mut i = LineInput::new("ab");
        assert_eq!((i.text(), i.cursor()), ("ab", 2));
        i.handle_key(&k(KeyCode::Left));
        i.handle_key(&k(KeyCode::Char('ệ')));
        assert_eq!(i.text(), "aệb");
        i.handle_key(&k(KeyCode::Home));
        i.handle_key(&k(KeyCode::Delete));
        i.handle_key(&k(KeyCode::End));
        i.handle_key(&k(KeyCode::Backspace));
        assert_eq!((i.text(), i.cursor()), ("ệ", 1));
        i.insert_str("x\ny");
        assert_eq!(i.text(), "ệx y");
        assert!(!i.handle_key(&KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)));
    }

    fn draw(
        w: &mut DialogWidget,
        cols: u16,
        rows: u16,
    ) -> ratatui::Terminal<ratatui::backend::TestBackend> {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(cols, rows)).unwrap();
        t.draw(|f| w.render(f, f.area(), &Theme::default(), Lang::En))
            .unwrap();
        t
    }

    #[test]
    fn confirm_dialog_keys_and_mouse() {
        let d = ConfirmDialog::new(
            "Quit",
            "2 unsaved files",
            &["Save all", "Discard", "Cancel"],
        );
        let mut w = DialogWidget::Confirm(d.clone());
        assert_eq!(w.handle_key(&k(KeyCode::Right)), Outcome::Pending);
        assert_eq!(w.handle_key(&k(KeyCode::Tab)), Outcome::Pending);
        assert_eq!(w.handle_key(&k(KeyCode::Tab)), Outcome::Pending);
        assert_eq!(
            w.handle_key(&k(KeyCode::Enter)),
            Outcome::Chosen(0),
            "wraps around"
        );
        w.handle_key(&k(KeyCode::Left));
        w.handle_key(&KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
        // A held Enter (auto-repeat) never chooses.
        let mut held = k(KeyCode::Enter);
        held.kind = KeyEventKind::Repeat;
        assert_eq!(w.handle_key(&held), Outcome::Pending);
        assert_eq!(w.handle_key(&k(KeyCode::Enter)), Outcome::Chosen(1));
        assert_eq!(w.handle_key(&k(KeyCode::Esc)), Outcome::Cancelled);
        // Mouse: a click on a drawn button chooses it, at both sizes.
        for (cols, rows) in [(80, 24), (40, 12)] {
            let mut w = DialogWidget::Confirm(d.clone());
            let t = draw(&mut w, cols, rows);
            let DialogWidget::Confirm(c) = &w else {
                unreachable!()
            };
            assert_eq!(c.button_areas.len(), 3);
            let b = c.button_areas[2];
            let row: String = (b.x..b.x + b.width)
                .map(|x| t.backend().buffer()[(x, b.y)].symbol().to_string())
                .collect();
            assert!(row.contains("Cancel"), "{row:?}");
            let click = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: b.x + 1,
                row: b.y,
                modifiers: KeyModifiers::NONE,
            };
            assert_eq!(w.handle_mouse(&click), Outcome::Chosen(2));
            let miss = MouseEvent {
                column: 0,
                row: 0,
                ..click
            };
            assert_eq!(w.handle_mouse(&miss), Outcome::Pending);
        }
    }

    #[test]
    fn prompt_dialog_submits_and_cancels() {
        let mut w = DialogWidget::Prompt(PromptDialog::new("Go to Line", "line[:col]", ""));
        for c in "12:4".chars() {
            assert_eq!(w.handle_key(&k(KeyCode::Char(c))), Outcome::Pending);
        }
        w.handle_paste("0");
        assert_eq!(
            w.handle_key(&k(KeyCode::Enter)),
            Outcome::Submitted("12:40".into())
        );
        if let DialogWidget::Prompt(p) = &mut w {
            p.error = Some("no such line".into());
        }
        w.handle_key(&k(KeyCode::Backspace));
        let DialogWidget::Prompt(p) = &w else {
            unreachable!()
        };
        assert_eq!(
            (p.input.text(), p.error.clone()),
            ("12:4", None),
            "an edit clears the error"
        );
        let t = draw(&mut w, 40, 12);
        let screen: String = t
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(
            screen.contains("12:4") && screen.contains("Go to Line"),
            "{screen}"
        );
        assert_eq!(w.handle_key(&k(KeyCode::Esc)), Outcome::Cancelled);
    }
}
