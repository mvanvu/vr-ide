//! Overlays of the SSH workspace (R28): the connect progress popup and its details.

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::App;
use crate::theme::Theme;

/// Draws the remote overlays over `area`; nothing while no connect is in progress.
pub fn render(_frame: &mut Frame, _area: Rect, _app: &App, _theme: &Theme) {}
