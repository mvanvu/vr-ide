//! Folder picker popup (AC-8): the folder shown, the input (filter or path) with the hidden
//! toggle, the list of sub-folders, the Open / Cancel buttons and the keys. Drawn like the
//! palette: a bordered popup under the tab bar, the status row left visible.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use ratatui::widgets::{Block, Clear, Widget};

use crate::folder_picker::{FolderPicker, Geometry, NoticeKind, Row};
use crate::i18n::{Lang, t};
use crate::theme::{ExplorerKind, Theme};

/// Widest the popup gets.
const MAX_WIDTH: u16 = 72;
/// Most list rows.
const MAX_ROWS: u16 = 12;
/// Fewest list rows worth giving up the key hints for.
const MIN_ROWS: u16 = 3;
/// The keys listed in the footer (USER-5), whole pairs per row: the key name, what it does.
pub fn keys(lang: Lang) -> [(&'static str, &'static str); 5] {
    [
        ("enter", t(lang, "picker.key_in")),
        ("bksp", t(lang, "picker.key_up")),
        ("ctrl+o", t(lang, "picker.key_open")),
        ("ctrl+t", t(lang, "picker.key_hidden")),
        ("esc", t(lang, "picker.key_cancel")),
    ]
}

fn width_of(s: &str) -> usize {
    Span::raw(s).width()
}

fn toggle_label(lang: Lang, on: bool) -> &'static str {
    if on {
        t(lang, "picker.hidden_on")
    } else {
        t(lang, "picker.hidden_off")
    }
}

/// Key pairs packed into rows of `room` cells, two spaces between pairs.
fn key_rows(lang: Lang, room: usize) -> Vec<Vec<(&'static str, &'static str)>> {
    let mut rows: Vec<Vec<(&str, &str)>> = Vec::new();
    let mut used = 0;
    for (k, w) in keys(lang) {
        let pw = width_of(k) + 1 + width_of(w);
        match rows.last_mut() {
            Some(row) if used + 2 + pw <= room => {
                row.push((k, w));
                used += 2 + pw;
            }
            _ if pw <= room => {
                rows.push(vec![(k, w)]);
                used = pw;
            }
            _ => {}
        }
    }
    rows
}

/// Draws the picker over `area` and records its geometry for the mouse. Picks up a listing
/// that came in since the last frame.
pub fn render(frame: &mut Frame, area: Rect, p: &mut FolderPicker, theme: &Theme, lang: Lang) {
    let open_label = if p.adds() {
        t(lang, "picker.add")
    } else {
        t(lang, "picker.open")
    };
    let cancel_label = t(lang, "picker.cancel");
    p.lang = lang;
    p.poll();
    p.geometry = Geometry::default();
    // Borders, the path, the input, one list row and the buttons, above the status row.
    if area.width < 16 || area.height < 7 {
        return;
    }
    let w = area
        .width
        .saturating_sub(4)
        .clamp(area.width.min(24), MAX_WIDTH);
    let room = area.height - 2;
    let inner_w = w - 2;
    // One cell of padding each side.
    let text_w = usize::from(inner_w - 2);
    let buttons_w = width_of(open_label) + 1 + width_of(cancel_label);
    let button_rows: u16 = if buttons_w <= text_w { 1 } else { 2 };
    let mut keys = key_rows(lang, text_w);
    // Fixed rows: borders, path, input, buttons, keys; the list takes the rest. Key rows give
    // way (the last first) while the list would get fewer than [`MIN_ROWS`].
    let fixed = |keys: usize| 2 + 1 + 1 + button_rows + keys as u16;
    while !keys.is_empty() && room.saturating_sub(fixed(keys.len())) < MIN_ROWS {
        keys.pop();
    }
    let list_rows = room.saturating_sub(fixed(keys.len())).clamp(1, MAX_ROWS);
    let h = (fixed(keys.len()) + list_rows).min(room);
    let rect = Rect::new(area.x + (area.width - w) / 2, area.y + 1, w, h);
    let buf = frame.buffer_mut();
    Clear.render(rect, buf);
    Block::bordered()
        .title(format!(" {} ", crate::ui::safe_text::sanitize(p.title())))
        .style(theme.popup)
        .border_style(theme.popup_border)
        .render(rect, buf);
    let x0 = rect.x + 2;
    let put =
        |buf: &mut ratatui::buffer::Buffer, x: u16, y: u16, s: &str, room: usize, st: Style| {
            buf.set_stringn(x, y, s, room, theme.popup.patch(st));
        };

    let rows = p.rows();
    let n = rows.len();
    let shown = usize::from(list_rows);
    if p.selected < p.top {
        p.top = p.selected;
    } else if p.selected >= p.top + shown {
        p.top = p.selected + 1 - shown;
    }
    p.top = p.top.min(n.saturating_sub(shown));

    // The folder shown, left-shortened so its name stays; `i/n` on the right when the list
    // does not fit.
    let y = rect.y + 1;
    let count = if n > shown {
        format!("{}/{}", p.selected + 1, n)
    } else {
        String::new()
    };
    let count_w = if count.is_empty() {
        0
    } else {
        width_of(&count) + 1
    };
    let path =
        crate::ui::status_bar::shorten_left(&p.tilde(p.dir()), text_w.saturating_sub(count_w));
    put(
        buf,
        x0,
        y,
        &path,
        text_w,
        theme.info.add_modifier(ratatui::style::Modifier::BOLD),
    );
    if count_w > 0 && count_w < text_w {
        let cx = x0 + (text_w - count_w + 1) as u16;
        put(buf, cx, y, &count, count_w, theme.dim);
    }

    // The input: `> text▌`, the hidden toggle on the right.
    let y = y + 1;
    let ix = rect.x + 1;
    buf.set_style(Rect::new(ix, y, inner_w, 1), theme.input);
    let toggle = toggle_label(lang, p.show_hidden());
    let tw = width_of(toggle) as u16;
    let prompt = "> ";
    let pw = prompt.len() as u16;
    let toggle_fits = tw + pw + 4 <= inner_w;
    let field_w = if toggle_fits {
        inner_w - pw - tw - 2
    } else {
        inner_w - pw
    };
    buf.set_string(ix, y, prompt, theme.input.patch(theme.dim));
    let (typed, cx) = p.input.view(field_w);
    buf.set_stringn(
        ix + pw,
        y,
        crate::ui::safe_text::sanitize(&typed),
        usize::from(field_w),
        theme.input,
    );
    if p.input.text().is_empty() {
        // What typing does, until something is typed.
        buf.set_stringn(
            ix + pw,
            y,
            t(lang, "picker.placeholder"),
            usize::from(field_w),
            theme.input.patch(theme.dim),
        );
    }
    let cursor = (ix + pw + cx.min(field_w.saturating_sub(1)), y);
    let mut hidden_toggle = Rect::default();
    if toggle_fits {
        let tx = ix + inner_w - tw - 1;
        let st = if p.show_hidden() {
            theme.input.patch(theme.ok)
        } else {
            theme.input.patch(theme.dim)
        };
        buf.set_string(tx, y, toggle, st);
        hidden_toggle = Rect::new(tx, y, tw, 1);
    }

    // The list.
    let ly = y + 1;
    let folder = theme.explorer(ExplorerKind::Folder);
    for (i, row) in rows.iter().enumerate().skip(p.top).take(shown) {
        let ry = ly + (i - p.top) as u16;
        let sel = i == p.selected && matches!(row, Row::Up | Row::Folder(_));
        if sel {
            buf.set_style(Rect::new(ix, ry, inner_w, 1), theme.list_selected);
        }
        let base = if sel {
            theme.list_selected
        } else {
            theme.popup
        };
        match row {
            Row::Up => {
                let st = if sel { base } else { base.patch(theme.dim) };
                buf.set_stringn(x0, ry, "  ..", text_w, st);
            }
            Row::Folder(e) => {
                let label = p.entry(*e).map_or("", |e| e.label.as_str());
                let name = crate::ui::explorer::fit(&format!("{label}/"), text_w.saturating_sub(2));
                buf.set_stringn(
                    x0,
                    ry,
                    "▸ ",
                    text_w,
                    if sel { base } else { base.patch(theme.dim) },
                );
                let st = if sel { base } else { base.patch(folder) };
                buf.set_stringn(x0 + 2, ry, name, text_w.saturating_sub(2), st);
            }
            Row::Notice(t, kind) => {
                let st = match kind {
                    NoticeKind::Dim => theme.dim,
                    NoticeKind::Error => theme.error,
                };
                let t = crate::ui::explorer::fit(t, text_w.saturating_sub(2));
                put(buf, x0 + 2, ry, &t, text_w.saturating_sub(2), st);
            }
            Row::GoTo(path) => {
                // The path keeps its end (the folder Enter goes to): shortened from the left.
                let lead = t(lang, "picker.go_to");
                let room = text_w.saturating_sub(2 + width_of(lead));
                let shown = crate::ui::status_bar::shorten_left(&p.tilde(path), room);
                put(buf, x0 + 2, ry, lead, text_w.saturating_sub(2), theme.note);
                let px = x0 + 2 + width_of(lead) as u16;
                put(
                    buf,
                    px,
                    ry,
                    &shown,
                    room,
                    theme.note.add_modifier(ratatui::style::Modifier::BOLD),
                );
            }
        }
    }

    // Buttons: Open is the primary one.
    let by = ly + list_rows;
    let open_w = width_of(open_label) as u16;
    let cancel_w = width_of(cancel_label) as u16;
    let open_button = Rect::new(x0, by, open_w.min(inner_w - 2), 1);
    buf.set_stringn(x0, by, open_label, text_w, theme.button_selected);
    let cancel_button = if button_rows == 1 {
        Rect::new(x0 + open_w + 1, by, cancel_w, 1)
    } else {
        Rect::new(x0, by + 1, cancel_w.min(inner_w - 2), 1)
    };
    buf.set_stringn(
        cancel_button.x,
        cancel_button.y,
        cancel_label,
        text_w,
        theme.button,
    );

    // Keys in the warning colour, words dim (as in the AI picker's footer).
    for (r, pairs) in keys.iter().enumerate() {
        let ky = by + button_rows + r as u16;
        let mut x = x0;
        for (k, word) in pairs {
            put(buf, x, ky, k, text_w, theme.warning);
            x += width_of(k) as u16 + 1;
            put(buf, x, ky, word, text_w, theme.dim);
            x += width_of(word) as u16 + 2;
        }
    }

    p.geometry = Geometry {
        popup: rect,
        list: Rect::new(ix, ly, inner_w, list_rows),
        open_button,
        cancel_button,
        hidden_toggle,
    };
    frame.set_cursor_position(cursor);
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use crossterm::event::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::folder_picker::{Entry, LOAD_WAIT, PickOutcome, ReadResult, Reader};

    const SIZES: [(u16, u16); 3] = [(80, 24), (120, 40), (40, 12)];

    /// Fixed folders: no disk, the same frame everywhere.
    fn fake(listing: fn(&Path) -> ReadResult) -> Reader {
        Arc::new(move |dir: &Path| listing(dir))
    }

    fn dev(dir: &Path) -> ReadResult {
        match dir.to_str() {
            Some("/home/user/DEV") => Ok((
                // Sorted, as the real reader gives them.
                [
                    ".cache",
                    "blog",
                    "dotfiles",
                    "experiments-with-a-rather-long-name",
                    "shop",
                    "vr-ide",
                ]
                .into_iter()
                .map(Entry::new)
                .collect::<Vec<_>>(),
                false,
            )),
            Some("/locked") => Err("cannot read: permission denied".into()),
            _ => Ok((
                (0..40)
                    .map(|i| Entry::new(format!("folder-{i:02}")))
                    .collect(),
                false,
            )),
        }
    }

    fn picker(start: &str) -> FolderPicker {
        FolderPicker::with_reader(
            Path::new(start),
            Path::new("/home/user"),
            fake(dev),
            LOAD_WAIT,
        )
        .titled("Add Workspace")
    }

    fn draw(p: &mut FolderPicker, w: u16, h: u16, theme: &Theme) -> Terminal<TestBackend> {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| render(f, f.area(), p, theme, Lang::En)).unwrap();
        t
    }

    fn screen(t: &Terminal<TestBackend>) -> String {
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| {
                (0..b.area.width)
                    .map(|x| b[(x, y)].symbol())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    fn snap(name: &str, p: &mut FolderPicker) {
        let theme = Theme::from_name(crate::theme::DEFAULT_THEME);
        for (w, h) in SIZES {
            let t = draw(p, w, h, &theme);
            insta::assert_snapshot!(format!("{name}_{w}x{h}"), t.backend());
        }
    }

    #[test]
    fn folder_picker_render_listing() {
        let mut p = picker("/home/user/DEV");
        snap("folder_picker_listing", &mut p);
    }

    #[test]
    fn folder_picker_render_filter_and_error_rows() {
        let mut p = picker("/home/user/DEV");
        for c in "sh".chars() {
            p.handle_key(&KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        snap("folder_picker_filtered", &mut p);
        let mut p = picker("/locked");
        snap("folder_picker_unreadable", &mut p);
    }

    #[test]
    fn folder_picker_render_long_list_scrolls_and_counts() {
        let mut p = picker("/home/user/many");
        for _ in 0..30 {
            p.handle_key(&KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        snap("folder_picker_scrolled", &mut p);
        // The highlighted row is always drawn.
        for (w, h) in SIZES {
            let t = draw(&mut p, w, h, &Theme::dark());
            assert!(screen(&t).contains("folder-29/"), "{w}x{h}\n{}", screen(&t));
        }
    }

    /// A long path keeps the folder's own name: it is shortened from the left.
    #[test]
    fn folder_picker_long_path_is_shortened_from_the_left() {
        let deep = "/srv/projects/customers/2026/very/deep/nesting/of/folders/the-current-one";
        let mut p = picker(deep);
        for (w, h) in SIZES {
            let t = draw(&mut p, w, h, &Theme::dark());
            let s = screen(&t);
            let line = s.lines().nth(2).unwrap();
            assert!(
                line.contains("…") && line.contains("the-current-one"),
                "{w}x{h}: {line}"
            );
        }
    }

    /// Every built-in theme: the popup uses the popup colours, the highlight the list colours.
    #[test]
    fn folder_picker_render_is_themed() {
        for name in ["dark", "light", "dracula", "synthwave"] {
            let theme = Theme::from_name(name);
            let mut p = picker("/home/user/DEV");
            let t = draw(&mut p, 80, 24, &theme);
            let b = t.backend().buffer();
            let g = p.geometry;
            // Inside the border, an empty cell carries the popup background.
            let last = g.popup.x + g.popup.width - 2;
            assert_eq!(
                b[(last, g.popup.y + 1)].bg,
                theme.popup.bg.unwrap(),
                "{name}"
            );
            let sel = g.list.y + u16::try_from(p.selected).unwrap();
            assert_eq!(
                b[(g.list.x + 3, sel)].bg,
                theme.list_selected.bg.unwrap(),
                "{name}"
            );
            assert_eq!(
                b[(g.open_button.x, g.open_button.y)].bg,
                theme.button_selected.bg.unwrap(),
                "{name}"
            );
        }
    }

    /// Clicks land on what the frame drew, at every size.
    #[test]
    fn folder_picker_mouse_hits_what_was_drawn() {
        let click = |x, y| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        };
        for (w, h) in SIZES {
            let mut p = picker("/home/user/DEV");
            let t = draw(&mut p, w, h, &Theme::dark());
            let s = screen(&t);
            let g = p.geometry;
            let row: String = s.lines().nth(usize::from(g.open_button.y)).unwrap().into();
            assert!(row.contains("Open this folder"), "{w}x{h}\n{s}");
            assert_eq!(
                p.handle_mouse(&click(g.cancel_button.x + 1, g.cancel_button.y)),
                PickOutcome::Cancelled
            );
            if g.hidden_toggle.width > 0 {
                p.handle_mouse(&click(g.hidden_toggle.x, g.hidden_toggle.y));
                assert!(p.show_hidden(), "{w}x{h}");
            }
            // Row 2 of the list (after `..`) is the second folder.
            p.handle_mouse(&click(g.list.x + 2, g.list.y + 2));
            assert_eq!(p.selected, 2, "{w}x{h}");
            assert_eq!(
                p.handle_mouse(&click(g.open_button.x, g.open_button.y)),
                PickOutcome::Picked(PathBuf::from("/home/user/DEV"))
            );
        }
    }

    /// QC R28e: a picker that adds its pick (Add Folder) says "Add this folder", in en and vi;
    /// the click on it still picks.
    #[test]
    fn folder_picker_add_button_uses_the_add_wording() {
        for (lang, want, not) in [
            (Lang::En, "[Add this folder]", "Open this folder"),
            (Lang::Vi, "[Thêm thư mục này]", "Mở thư mục này"),
        ] {
            let mut p = picker("/home/user/DEV").adding(true);
            let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
            t.draw(|f| render(f, f.area(), &mut p, &Theme::dark(), lang))
                .unwrap();
            let s = screen(&t);
            let g = p.geometry;
            let row: String = s.lines().nth(usize::from(g.open_button.y)).unwrap().into();
            assert!(row.contains(want) && !row.contains(not), "{lang:?}\n{s}");
            assert_eq!(usize::from(g.open_button.width), want.chars().count());
        }
    }

    /// Too small to draw: nothing drawn, no panic, no stale hit areas.
    #[test]
    fn folder_picker_tiny_screen_draws_nothing() {
        let mut p = picker("/home/user/DEV");
        for (w, h) in [(10, 5), (15, 24), (80, 6), (1, 1)] {
            draw(&mut p, w, h, &Theme::dark());
            assert_eq!(p.geometry, Geometry::default(), "{w}x{h}");
        }
    }

    /// A typed path: what Enter does, the end of the path kept at every size.
    #[test]
    fn folder_picker_render_typed_path() {
        let mut p = picker("/home/user/DEV");
        p.handle_paste("~/projects/customers/2026/very/deep/nesting/the-current-one");
        snap("folder_picker_typed_path", &mut p);
        for (w, h) in SIZES {
            let s = screen(&draw(&mut p, w, h, &Theme::dark()));
            let line = s.lines().nth(4).unwrap();
            assert!(
                line.contains("enter: go to") && line.contains("the-current-one"),
                "{w}x{h}: {line}"
            );
        }
    }

    #[test]
    fn folder_picker_footer_lists_the_keys() {
        let mut p = picker("/home/user/DEV");
        let t = draw(&mut p, 120, 40, &Theme::dark());
        let s = screen(&t);
        for (k, w) in keys(Lang::En) {
            assert!(s.contains(&format!("{k} {w}")), "{k} {w}\n{s}");
        }
    }
}
