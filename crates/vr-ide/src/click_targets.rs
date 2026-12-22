//! Whether a left click at a cell acts on something: the mouse pointer is a hand there. Each
//! surface answers with the hit test its click handler uses, in the order `App::route_mouse`
//! hands the mouse out.

use crossterm::event::KeyModifiers;

use crate::app::App;
use crate::ui::tabs::Part;
use crate::{commands, links, media};

impl App {
    pub(crate) fn click_target(&self, column: u16, row: u16, mods: KeyModifiers) -> bool {
        let at = (column, row).into();
        // A modal takes the mouse: only its own targets count.
        if let Some(d) = &self.dialog {
            return d.widget.click_target(column, row, self.now());
        }
        if commands::ssh_form::is_open(self) {
            return commands::ssh_form::click_target(self, column, row, self.now());
        }
        if let Some((p, _)) = &self.folder_picker {
            return p.click_target(column, row);
        }
        if let Some(menu) = &self.explorer.menu {
            return menu.click_target(column, row);
        }
        if self.palette.is_some() {
            return commands::palette::row_at(self, column, row).is_some();
        }
        let l = self.layout;
        if commands::terminal::bar_click_target(self, column, row)
            || links::click_target(self, column, row, mods)
        {
            return true;
        }
        if l.terminal.contains(at) {
            return false;
        }
        if l.notice.contains(at) {
            return true;
        }
        if l.explorer.contains(at) {
            return if self.changes.shown {
                crate::changes::click_target(self, row)
            } else {
                commands::explorer::click_target(self, row)
            };
        }
        if l.find_bar.contains(at) {
            return commands::find::click_target(self, column, row);
        }
        // A terminal shown in the editor area has no targets but its links.
        if l.editor.contains(at) && commands::terminal::shown_editor(self).is_some() {
            return false;
        }
        if media::click_target(self, column, row) {
            return true;
        }
        if l.tabs.contains(at) {
            let strip = l.tabs_strip().width;
            return match crate::ui::tabs::hit_part(self, column - l.tabs.x, strip) {
                // An open rename field is text, not a button.
                Some(Part::Label(i)) => {
                    !commands::terminal::strip_terminal(self, i).is_some_and(|k| {
                        let id = self.terminal.editor[k].id();
                        self.terminal.rename_field(id).is_some()
                    })
                }
                part => part.is_some(),
            };
        }
        crate::ui::welcome::visible(self)
            && l.editor.contains(at)
            && self.welcome_hit(column, row).is_some()
    }
}
