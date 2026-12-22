//! The draggable dividers (the terminal panel's edge) as the pointer meets them: where each can
//! be grabbed, which one is hovered or dragged (drawn in the sash colour), and the pointer shape
//! that goes with it. The values follow VS Code's sash (`sash.ts`, `sash.css`).

use std::time::{Duration, Instant};

use crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind as MK};
use ratatui::layout::Rect;

use crate::app::App;
use crate::commands;
use crate::frontend::Pointer;
use crate::ui::layout::AppLayout;

/// The cell of the `Moved` event a frontend sends when the pointer leaves the window
/// (`vr_window::input::OFF_WINDOW`): the app clears what the pointer hovered and routes nothing.
pub(crate) const OFF_WINDOW: u16 = u16::MAX;

#[cfg(feature = "window")]
const _: () = assert!(OFF_WINDOW == vr_window::input::OFF_WINDOW);

/// The glyphs of a divider hovered or dragged in a window, drawn there as a line of the sash's
/// thickness instead of from the font (`vr_window::DIVIDER_V_HOT`, `DIVIDER_H_HOT`).
pub(crate) const HOT_V: char = '\u{2590}';
pub(crate) const HOT_H: char = '\u{2584}';

#[cfg(feature = "window")]
const _: () = assert!(HOT_V == vr_window::DIVIDER_V_HOT && HOT_H == vr_window::DIVIDER_H_HOT);

/// How long the pointer rests on a divider before it is drawn in the sash colour: VS Code's
/// `globalHoverDelay` (`sash.ts`). A drag lights it at once and the pointer shape needs no delay.
pub const HOVER_DELAY: Duration = Duration::from_millis(300);

/// A draggable divider, named by the direction of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Divider {
    /// A column between two areas side by side (the panel on the right): dragged left-right.
    Vertical,
    /// A row between two areas one above the other (the panel at the bottom): dragged up-down.
    Horizontal,
}

/// Whether a divider is at an end of its travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The divider can move both ways.
    None,
    /// It cannot move toward the start (left, up): only right or down.
    AtStart,
    /// It cannot move toward the end (right, down): only left or up.
    AtEnd,
}

/// The mouse pointer as the last event left it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PointerAt {
    column: u16,
    row: u16,
    mods: KeyModifiers,
    dragging: bool,
}

impl From<&MouseEvent> for PointerAt {
    fn from(ev: &MouseEvent) -> Self {
        Self {
            column: ev.column,
            row: ev.row,
            mods: ev.modifiers,
            dragging: matches!(ev.kind, MK::Drag(_)),
        }
    }
}

impl Divider {
    /// The pointer shape over it: VS Code's sash cursors (`sash.css`).
    pub fn pointer(self, limit: Limit, mac: bool) -> Pointer {
        match (self, limit) {
            (Self::Vertical, Limit::None) if mac => Pointer::ColResize,
            (Self::Vertical, Limit::None) => Pointer::EwResize,
            (Self::Vertical, Limit::AtStart) => Pointer::EResize,
            (Self::Vertical, Limit::AtEnd) => Pointer::WResize,
            (Self::Horizontal, Limit::None) if mac => Pointer::RowResize,
            (Self::Horizontal, Limit::None) => Pointer::NsResize,
            (Self::Horizontal, Limit::AtStart) => Pointer::SResize,
            (Self::Horizontal, Limit::AtEnd) => Pointer::NResize,
        }
    }
}

fn inside(r: Rect, column: u16, row: u16) -> bool {
    column >= r.x && column < r.x + r.width && row >= r.y && row < r.y + r.height
}

/// The divider that can be grabbed at a cell: its line, and where the line has a neighbour
/// that is no text, that neighbour too. The panel at the bottom has its tab bar under the line,
/// whose empty part (`bar_empty` takes the column's offset from the bar's left edge) grabs it;
/// the editor above the line and the terminal grids on both sides of a right panel's line are
/// text, so there the line alone grabs.
pub fn hit(
    layout: &AppLayout,
    column: u16,
    row: u16,
    bar_empty: impl Fn(u16) -> bool,
) -> Option<Divider> {
    if inside(layout.terminal_sep, column, row) {
        return Some(Divider::Vertical);
    }
    if inside(layout.terminal_top, column, row) {
        return Some(Divider::Horizontal);
    }
    let bar = layout.terminal;
    let bottom = layout.terminal_sep.width == 0 && bar.height > 0;
    (bottom
        && row == bar.y
        && column >= bar.x
        && column < bar.x + bar.width
        && bar_empty(column - bar.x))
    .then_some(Divider::Horizontal)
}

impl App {
    /// The divider grabbed at a cell right now (none while the panel is hidden or full screen).
    pub(crate) fn divider_at(&self, column: u16, row: u16) -> Option<Divider> {
        if !self.terminal.visible || commands::terminal::full_screen(self) {
            return None;
        }
        hit(&self.layout, column, row, |offset| {
            commands::terminal::bar_empty_at(self, offset)
        })
    }

    /// A popup or modal has the mouse: nothing under it is hovered.
    fn pointer_is_modal(&self) -> bool {
        self.dialog.is_some()
            || self.folder_picker.is_some()
            || self.palette.is_some()
            || self.explorer.menu.is_some()
            || commands::ssh_form::is_open(self)
    }

    /// The divider the panel's edge is: a column for a panel on the right, else a row.
    fn panel_divider(&self) -> Divider {
        if self.layout.terminal_sep.width > 0 {
            Divider::Vertical
        } else {
            Divider::Horizontal
        }
    }

    /// The divider drawn in the sash colour: the one being dragged, else the one the pointer has
    /// rested on for [`HOVER_DELAY`].
    pub fn divider_active(&self) -> Option<Divider> {
        if self.pointer_is_modal() {
            return None;
        }
        if self.terminal.resizing {
            return Some(self.panel_divider());
        }
        self.divider_hover.filter(|_| self.divider_lit)
    }

    /// Where the panel's edge is in its travel, from the sizes a drag keeps it within
    /// (`resize_to`).
    fn divider_limit(&self, which: Divider) -> Limit {
        use crate::ui::layout::{EDITOR_MIN_ROWS, TERMINAL_MIN_ROWS, right_cols};
        let l = &self.layout;
        let (size, min, max) = match which {
            Divider::Vertical => {
                let column = l.tabs.width;
                (
                    l.terminal.width,
                    right_cols(column, commands::terminal::HEIGHT_MIN),
                    right_cols(column, commands::terminal::HEIGHT_MAX),
                )
            }
            Divider::Horizontal => {
                let rows = l.terminal.height + l.terminal_top.height;
                let total = rows + l.editor.height;
                let max = if total >= TERMINAL_MIN_ROWS + EDITOR_MIN_ROWS {
                    total - EDITOR_MIN_ROWS
                } else {
                    total
                };
                (rows, TERMINAL_MIN_ROWS.min(total), max)
            }
        };
        if min >= max {
            Limit::None
        } else if size >= max {
            // The panel is as large as it gets: its edge is at the start of its travel.
            Limit::AtStart
        } else if size <= min {
            Limit::AtEnd
        } else {
            Limit::None
        }
    }

    /// The mouse pointer's shape, from the last frame, so it follows a redraw under a still
    /// pointer: a divider's resize shape, else the hand over a click target, else the I-beam.
    pub fn pointer(&self) -> Pointer {
        let shape = |d: Divider| d.pointer(self.divider_limit(d), cfg!(target_os = "macos"));
        let modal = self.pointer_is_modal();
        if self.terminal.resizing && !modal {
            return shape(self.panel_divider());
        }
        // A drag selects or moves something: it stays what it started as.
        let Some(at) = self.pointer_at.filter(|at| !at.dragging) else {
            return Pointer::Text;
        };
        if !modal && let Some(d) = self.divider_at(at.column, at.row) {
            return shape(d);
        }
        if self.click_target(at.column, at.row, at.mods) {
            Pointer::Hand
        } else {
            Pointer::Text
        }
    }

    /// The window shows pixels (a cell has a size in pixels), so a divider is drawn as a line of
    /// pixels; a terminal gets a line character.
    pub fn pixel_window(&self) -> bool {
        self.cell_px.0 > 0
    }

    /// After an event was routed: a motion or a release with no button held sets the hover from
    /// the cell it is at, a press or a drag (a button is held) clears it, the wheel leaves it.
    pub(crate) fn update_divider_hover(&mut self, ev: &MouseEvent) {
        let hover = match ev.kind {
            MK::Moved | MK::Up(_) => self.divider_at(ev.column, ev.row),
            MK::Down(_) | MK::Drag(_) => None,
            _ => return,
        };
        self.set_divider_hover(hover);
    }

    /// The pointer left the window or the window lost focus: nothing is hovered.
    pub(crate) fn clear_divider_hover(&mut self) {
        self.set_divider_hover(None);
    }

    fn set_divider_hover(&mut self, hover: Option<Divider>) {
        if self.divider_hover != hover {
            self.divider_hover = hover;
            self.divider_since = hover.map(|_| self.now());
            self.divider_lit = false;
            self.dirty = true;
        }
    }

    /// The background pass: a divider the pointer rested on for [`HOVER_DELAY`] lights up.
    pub(crate) fn tick_divider_hover(&mut self, now: Instant) {
        if let Some(since) = self.divider_since
            && !self.divider_lit
            && now.saturating_duration_since(since) >= HOVER_DELAY
        {
            self.divider_lit = true;
            self.dirty = true;
        }
    }
}
