//! The add / edit form of a saved SSH connection: drawing.

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::App;
use crate::theme::Theme;

/// Draws the form over the window when one is open; while its Discard question is open only the
/// question is drawn, alone (S3-f), so no fragment of the form is left at its sides.
pub fn render(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) {
    let lang = app.lang();
    let now = app.now();
    let Some(form) = app.ssh.form.open.as_mut() else {
        return;
    };
    if let Some(d) = &mut form.discard {
        d.render_at(frame, area, theme, lang, now);
    } else {
        form.dialog.render(frame, area, theme);
    }
}
