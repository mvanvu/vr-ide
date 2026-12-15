//! Screen-level theme checks on representative scenes (editor, explorer, popups).

use ratatui::buffer::Buffer;
use ratatui::style::Color;

use super::*;
use crate::app::Focus;
use crate::theme::ColorDepth;

type Scene = (&'static str, Box<dyn Fn() -> (Vec<tempfile::TempDir>, App)>);

const RUST_SAMPLE: &str = "\
//! Order totals.
use std::collections::HashMap;

/// A line of an order.
#[derive(Debug, Clone)]
pub struct Line {
    pub name: String,
    pub cents: u64,
}

pub fn total(lines: &[Line]) -> u64 {
    let mut sum = 0;
    for line in lines {
        sum += line.cents; // already in cents
    }
    println!(\"total of {} lines: {sum}\\n\", lines.len());
    sum
}

const LIMIT: u32 = 0x10_000;
";

const VUE_SAMPLE: &str = "\
<template>
  <article class=\"card\" :data-id=\"item.id\">
    <h2>{{ item.title }}</h2>
    <button @click=\"select(item)\">Pick</button>
  </article>
</template>

<script setup lang=\"ts\">
import { ref } from 'vue'
const props = defineProps<{ item: { id: number; title: string } }>()
const picked = ref(false) // set on click
function select(item: { id: number }) {
  picked.value = item.id > 0
}
</script>

<style scoped>
.card { padding: 8px; color: #ff2e97; }
</style>
";

/// A file opened in edit mode with its parse landed; `find` opens the find bar on a word, and
/// line 5 (as numbered in the gutter) is selected.
fn highlighted(name: &str, body: &str, find: Option<&str>) -> (Vec<tempfile::TempDir>, App) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(name);
    std::fs::write(&p, body).unwrap();
    let (mut app, _) = test_app(d.path());
    app.open_path(&p).unwrap();
    app.focus = Focus::Editor;
    app.enter_edit_mode();
    if let Some(word) = find {
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
        for c in word.chars() {
            key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
        }
        app.focus = Focus::Editor;
        let rope = app.active_doc().unwrap().buffer.text().clone();
        let (from, to) = (rope.line_to_char(4), rope.line_to_char(5) - 1);
        app.active_doc_mut()
            .unwrap()
            .buffer
            .set_selection(Selection::single(from, to));
    }
    assert!(
        app.syntax.wait(0, Duration::from_secs(30)),
        "parse of {name}"
    );
    app.notices.clear();
    (vec![d], app)
}

fn scenes() -> Vec<Scene> {
    vec![
        (
            "Editor focused, explorer open, warning notice",
            Box::new(|| {
                let (d, mut app) = explorer_app();
                app.focus = Focus::Editor;
                app.warn("settings: example warning notice");
                (vec![d], app)
            }),
        ),
        (
            "Edit mode (EDIT badge; the syntax highlighting scenes show EDIT too, the rest READ)",
            Box::new(|| {
                let (d, _p, mut app, _) = app_with_file("fn main() {\n    let x = 1;\n}\n");
                app.focus = Focus::Editor;
                app.enter_edit_mode();
                (vec![d], app)
            }),
        ),
        (
            "Explorer focused (focus separator)",
            Box::new(|| {
                let (d, app) = explorer_app();
                (vec![d], app)
            }),
        ),
        (
            "Command palette",
            Box::new(|| {
                let (d, _p, mut app, _) = app_with_file("fn main() {}\n");
                app.run_command("app.palette", crate::commands::CmdArgs::None);
                for c in "sa".chars() {
                    key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
                }
                key(&mut app, KeyCode::Down, KeyModifiers::NONE);
                (vec![d], app)
            }),
        ),
        (
            "Find bar with matches",
            Box::new(|| {
                let (d, _p, mut app, _) = app_with_file(
                    "fn alpha() {}\nfn beta() {}\n// alpha again: alpha\nfn gamma() {}\n",
                );
                crate::app_tests::run(&mut app, "find.replace_open");
                for c in "alpha".chars() {
                    key(&mut app, KeyCode::Char(c), KeyModifiers::NONE);
                }
                key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
                (vec![d], app)
            }),
        ),
        (
            "Search panel with results",
            Box::new(|| {
                let (d, mut app) = searched_app(false);
                key(&mut app, KeyCode::Down, KeyModifiers::NONE);
                key(&mut app, KeyCode::Down, KeyModifiers::NONE);
                (vec![d], app)
            }),
        ),
        (
            "Syntax highlighting: Rust (selection on line 5, find match \"name\")",
            Box::new(|| highlighted("main.rs", RUST_SAMPLE, Some("name"))),
        ),
        (
            "Combined (READ): explorer, find bar, warning notice, highlighted Rust file",
            Box::new(|| {
                let (keep, mut app) = highlighted("main.rs", RUST_SAMPLE, Some("name"));
                app.explorer.visible = true;
                app.enter_read_mode();
                app.warn("settings: example warning notice");
                (keep, app)
            }),
        ),
        (
            "Syntax highlighting: Vue single-file component (template, script, style)",
            Box::new(|| highlighted("Card.vue", VUE_SAMPLE, None)),
        ),
        (
            "Confirm dialog",
            Box::new(|| {
                let (d, _p, mut app, _) = app_with_file("one\n");
                crate::app_tests::ctrl_i(&mut app);
                key(&mut app, KeyCode::Char('x'), KeyModifiers::NONE);
                std::fs::write(d.path().join("second.rs"), "fn a() {}\n").unwrap();
                app.open_path(std::path::Path::new("second.rs")).unwrap();
                app.run_command("app.quit", crate::commands::CmdArgs::None);
                (vec![d], app)
            }),
        ),
    ]
}

/// Every cell of every screen carries the theme background (no terminal-default holes).
#[test]
fn every_cell_carries_the_theme_background() {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    for (name, build) in scenes() {
        for (w, h) in [(120u16, 40u16), (80, 24), (40, 12)] {
            let (_keep, mut app) = build();
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| render_with(f, &mut app, &theme)).unwrap();
            let buf = t.backend().buffer();
            for y in 0..h {
                for x in 0..w {
                    let bg = buf[(x, y)].bg;
                    assert!(
                        matches!(bg, Color::Rgb(..)),
                        "{name} {w}x{h} at ({x},{y}): {bg:?}"
                    );
                }
            }
        }
    }
}

/// The focused side panel is marked by its separator, in a style the unfocused one lacks.
#[test]
fn focused_panel_separator_differs() {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    let (_d, mut app) = explorer_app();
    let fg_at = |focus: Focus, app: &mut App| {
        app.focus = focus;
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        t.draw(|f| render_with(f, app, &theme)).unwrap();
        let x = app.layout.explorer.width - 1;
        t.backend().buffer()[(x, 3)].fg
    };
    let focused = fg_at(Focus::Explorer, &mut app);
    let other = fg_at(Focus::Editor, &mut app);
    assert_eq!(focused, theme.focus.fg.unwrap());
    assert_eq!(other, theme.dim.fg.unwrap());
}

fn scene(name: &str) -> (Vec<tempfile::TempDir>, App) {
    let (_, build) = scenes().into_iter().find(|(n, _)| *n == name).unwrap();
    build()
}

fn draw_with(app: &mut App, theme: &Theme, w: u16, h: u16) -> Terminal<TestBackend> {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| render_with(f, app, theme)).unwrap();
    t
}

/// Cells inside the popup frame (first top-left corner to the first bottom-right corner).
fn popup_cells(buf: &Buffer) -> Vec<(u16, u16)> {
    let find = |sym: &str| {
        (0..buf.area.height)
            .flat_map(|y| (0..buf.area.width).map(move |x| (x, y)))
            .find(|&(x, y)| buf[(x, y)].symbol() == sym)
            .unwrap()
    };
    let (x0, y0) = find("┌");
    let (x1, y1) = find("┘");
    (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| (x, y)))
        .collect()
}

#[test]
fn popups_never_show_the_editor_background_inside_them() {
    for depth in [ColorDepth::TrueColor, ColorDepth::Indexed256] {
        let theme = Theme::with_depth(depth);
        for name in ["Confirm dialog", "Command palette"] {
            for (w, h) in [(120u16, 40u16), (80, 24)] {
                let (_keep, mut app) = scene(name);
                let t = draw_with(&mut app, &theme, w, h);
                let buf = t.backend().buffer();
                let cells = popup_cells(buf);
                assert!(cells.len() > 20, "{name}");
                for (x, y) in cells {
                    assert_ne!(
                        Some(buf[(x, y)].bg),
                        theme.text.bg,
                        "{depth:?} {name} {w}x{h} ({x},{y}) {:?}",
                        buf[(x, y)].symbol()
                    );
                }
            }
        }
    }
}

#[test]
fn prompt_dialog_body_keeps_the_popup_background() {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    let (_d, _p, mut app, _) = app_with_file("one\n");
    app.run_command("file.save_as", crate::commands::CmdArgs::None);
    assert!(app.dialog.is_some());
    let t = draw_with(&mut app, &theme, 80, 24);
    let buf = t.backend().buffer();
    for (x, y) in popup_cells(buf) {
        assert_ne!(Some(buf[(x, y)].bg), theme.text.bg, "({x},{y})");
    }
}

/// The find box's scope label is drawn like a selected button while the box has the keys.
#[test]
fn find_box_scope_label_marks_the_focus() {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    let (_d, mut app) = scene("Search panel with results");
    let mut label_bg = |focus| {
        app.focus = focus;
        let t = draw_with(&mut app, &theme, 80, 24);
        let b = app.layout.find_bar;
        t.backend().buffer()[(b.x + 1, b.y)].bg
    };
    let focused = label_bg(Focus::Search);
    assert_eq!(focused, theme.button_selected.bg.unwrap());
    assert_ne!(focused, label_bg(Focus::Editor));
}

#[test]
fn cursor_line_number_is_active_only_with_editor_focus_and_no_dialog() {
    let theme = Theme::with_depth(ColorDepth::TrueColor);
    let (_d, _p, mut app, _) = app_with_file("one\ntwo\n");
    let digit_fg = |app: &mut App| {
        let t = draw_with(app, &theme, 80, 24);
        let ed = app.layout.editor;
        let g = editor_view::gutter_width(app.active_doc().unwrap().buffer.text());
        t.backend().buffer()[(ed.x + g - 2, ed.y)].fg
    };
    app.focus = Focus::Editor;
    assert_eq!(digit_fg(&mut app), theme.gutter_active.fg.unwrap());
    app.focus = Focus::Explorer;
    assert_eq!(digit_fg(&mut app), theme.gutter_current.fg.unwrap());
    app.focus = Focus::Editor;
    app.run_command("file.save_as", crate::commands::CmdArgs::None);
    assert!(app.dialog.is_some());
    assert_eq!(digit_fg(&mut app), theme.gutter_current.fg.unwrap());
}
