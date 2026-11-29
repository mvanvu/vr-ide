//! I1 (AC-19, D55): `/lang en|vi` and the `language` setting switch the migrated text (the
//! welcome screen, the status bar, the F1 window's chrome, the `/lang` notices) at once, and the
//! choice is kept in settings.toml for the next start.

use std::path::Path;

use crossterm::event::KeyCode;
use vr_config::{Settings, UiLanguage};

use super::*;
use crate::slash_tests::{error, key, notices, slash, titles};

const ROOT: &str = "/home/user/DEV/shop";

/// The app on `ROOT` with its configuration folder in `cfg`.
fn app_with_config(cfg: &Path) -> App {
    let mut app = super::welcome_tests::welcome_app();
    app.config_dir = Some(cfg.to_path_buf());
    app
}

fn screen(app: &mut App, w: u16, h: u16) -> String {
    format!("{}", draw(app, w, h).backend())
}

/// F1, `text`, Enter; the window closed (no error).
fn run(app: &mut App, text: &str) {
    slash(app, text);
    key(app, KeyCode::Enter);
    assert!(app.palette.is_none(), "{text}: {:?}", error(app));
}

#[test]
fn lang_vi_switches_the_screen_at_once_and_keeps_the_choice_for_the_next_start() {
    let cfg = tempfile::tempdir().unwrap();
    let mut app = app_with_config(cfg.path());
    let before = screen(&mut app, 80, 24);
    for en in ["START", "Go to file", "Command palette", "Quit"] {
        assert!(before.contains(en), "{en}:\n{before}");
    }

    run(&mut app, "/lang vi");
    assert_eq!(app.lang(), UiLanguage::Vi);
    assert!(
        notices(&app).contains("Ngôn ngữ giao diện: Tiếng Việt (đã lưu vào settings.toml)"),
        "{}",
        notices(&app)
    );
    let after = screen(&mut app, 80, 24);
    for vi in [
        "BẮT ĐẦU",
        "Đi tới tệp",
        "Bảng lệnh",
        "Thoát",
        "Ngôn ngữ giao diện",
    ] {
        assert!(after.contains(vi), "{vi}:\n{after}");
    }
    for en in ["START", "Go to file", "Quit"] {
        assert!(!after.contains(en), "{en} still shown:\n{after}");
    }
    // Key names and paths stay as they are.
    assert!(after.contains("ctrl+p") && after.contains(ROOT), "{after}");

    // The F1 window's chrome.
    key(&mut app, KeyCode::F(1));
    assert!(screen(&mut app, 80, 24).contains(" Bảng lệnh "));
    key(&mut app, KeyCode::Esc);

    // The next start reads the saved line.
    let file = cfg.path().join("settings.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("language = \"vi\""), "{text}");
    let (restarted, warnings) = Settings::load(Some(&file));
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(restarted.language, UiLanguage::Vi);
    // The watcher's event for the write applies nothing new and says nothing.
    let shown = app.notices.len();
    app.config_file_changed(&file, false);
    assert_eq!(app.notices.len(), shown, "{}", notices(&app));

    run(&mut app, "/lang en");
    assert_eq!(app.lang(), UiLanguage::En);
    assert!(screen(&mut app, 80, 24).contains("START"));
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("language = \"en\"")
    );
    assert!(
        notices(&app).contains("Interface language: English (saved in settings.toml)"),
        "{}",
        notices(&app)
    );
}

#[test]
fn lang_to_the_language_in_use_says_so() {
    let cfg = tempfile::tempdir().unwrap();
    let mut app = app_with_config(cfg.path());
    run(&mut app, "/lang en");
    assert!(
        notices(&app).contains("Interface language is already English"),
        "{}",
        notices(&app)
    );
    assert!(
        !cfg.path().join("settings.toml").exists(),
        "nothing to write"
    );
}

#[test]
fn lang_lists_the_interface_languages_before_the_grammars_and_needs_no_file() {
    let cfg = tempfile::tempdir().unwrap();
    let mut app = app_with_config(cfg.path());
    slash(&mut app, "/lang ");
    let rows = titles(&app);
    assert_eq!(rows[0], "en  English · interface language", "{rows:?}");
    assert_eq!(rows[1], "vi  Tiếng Việt · interface language", "{rows:?}");
    assert!(rows.contains(&"rust".to_string()), "{rows:?}");
    key(&mut app, KeyCode::Esc);
    slash(&mut app, "/lang v");
    assert_eq!(titles(&app)[0], "vi  Tiếng Việt · interface language");
    key(&mut app, KeyCode::Esc);
    // A grammar id still needs a file.
    slash(&mut app, "/lang rust");
    key(&mut app, KeyCode::Enter);
    assert_eq!(error(&app).as_deref(), Some("no file is open"));
}

#[test]
fn lang_without_a_writable_settings_file_switches_for_the_session_and_warns() {
    let cfg = tempfile::tempdir().unwrap();
    let file = cfg.path().join("settings.toml");
    std::fs::write(&file, "tab_width = = 2\n").unwrap();
    let mut app = app_with_config(cfg.path());
    run(&mut app, "/lang vi");
    assert_eq!(app.lang(), UiLanguage::Vi);
    let n = app.notices.back().unwrap();
    assert_eq!(n.level, crate::app::NoticeLevel::Warning);
    assert!(
        n.text.starts_with(
            "Ngôn ngữ giao diện: Tiếng Việt cho phiên này; chưa ghi được settings.toml:"
        ),
        "{}",
        n.text
    );
    assert!(
        n.text.contains("có lỗi") && !n.text.contains("fix it first"),
        "{}",
        n.text
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "tab_width = = 2\n");

    let (mut bare, _) = test_app(Path::new(ROOT));
    bare.config_dir = None;
    run(&mut bare, "/lang vi");
    assert_eq!(bare.lang(), UiLanguage::Vi);
    assert!(
        notices(&bare).contains("không xác định được thư mục cấu hình"),
        "{}",
        notices(&bare)
    );
}

#[test]
fn a_settings_reload_switches_the_language_live() {
    let cfg = tempfile::tempdir().unwrap();
    let mut app = app_with_config(cfg.path());
    let file = cfg.path().join("settings.toml");
    std::fs::write(&file, "language = \"vi\"\n").unwrap();
    app.config_file_changed(&file, false);
    assert_eq!(app.lang(), UiLanguage::Vi);
    assert!(screen(&mut app, 80, 24).contains("BẮT ĐẦU"));
    std::fs::write(&file, "language = \"en\"\n").unwrap();
    app.config_file_changed(&file, false);
    assert!(screen(&mut app, 80, 24).contains("START"));
}

#[test]
fn set_language_offers_both_ids() {
    let (mut app, _) = test_app(Path::new(ROOT));
    slash(&mut app, "/set language ");
    assert_eq!(titles(&app), ["en", "vi"]);
}

/// The status bar of an open file and the notice counter, in Vietnamese.
#[test]
fn the_status_bar_speaks_vietnamese() {
    let (_d, _p, mut app, _) = app_with_file("fn main() {}\n");
    app.settings.language = UiLanguage::Vi;
    app.enter_read_mode();
    let s = screen(&mut app, 80, 24);
    assert!(s.contains(" ĐỌC "), "{s}");
    assert!(s.contains("Dòng 1, Cột 1"), "{s}");
    app.info("one");
    app.info("two");
    let s = screen(&mut app, 80, 24);
    assert!(s.contains("(+1 nữa · Esc)"), "{s}");
}

#[test]
fn vietnamese_snapshots() {
    let cfg = tempfile::tempdir().unwrap();
    let mut app = app_with_config(cfg.path());
    app.settings.language = UiLanguage::Vi;
    for (w, h) in [(120, 40), (80, 24), (40, 12)] {
        let t = draw(&mut app, w, h);
        insta::assert_snapshot!(format!("welcome_vi_{w}x{h}"), t.backend());
    }
    key(&mut app, KeyCode::F(1));
    snap("palette_vi", &mut app);
    key(&mut app, KeyCode::Esc);
    let mut empty = super::welcome_tests::empty_welcome_app();
    empty.settings.language = UiLanguage::Vi;
    for (w, h) in [(80, 24), (40, 12)] {
        let t = draw(&mut empty, w, h);
        insta::assert_snapshot!(format!("welcome_no_folder_vi_{w}x{h}"), t.backend());
    }
}

/// The F1 window's titles and empty-list text, in both modes.
#[test]
fn the_palette_chrome_speaks_vietnamese() {
    let mut app = super::welcome_tests::welcome_app();
    app.settings.language = UiLanguage::Vi;
    key(&mut app, KeyCode::F(1));
    crate::slash_tests::typ(&mut app, "zzqqxx");
    let s = screen(&mut app, 80, 24);
    assert!(s.contains(" Bảng lệnh "), "{s}");
    assert!(s.contains("Không có lệnh nào khớp"), "{s}");
    key(&mut app, KeyCode::Esc);
    app.run_command("file.goto", crate::commands::CmdArgs::None);
    crate::slash_tests::typ(&mut app, "zzqqxx");
    let s = screen(&mut app, 80, 24);
    assert!(s.contains(" Đi tới tệp "), "{s}");
    assert!(
        s.contains("Không có tệp nào khớp") || s.contains("Đang lập chỉ mục tệp…"),
        "{s}"
    );
}

/// The empty-query list in Vietnamese is in the order of that alphabet: Đ among the D's, not
/// after Z.
#[test]
fn the_vietnamese_palette_lists_accented_titles_among_their_letters() {
    let mut app = super::welcome_tests::welcome_app();
    app.settings.language = UiLanguage::Vi;
    key(&mut app, KeyCode::F(1));
    let t = titles(&app);
    let keys: Vec<String> = t.iter().map(|s| crate::i18n::sort_key(s)).collect();
    assert!(keys.windows(2).all(|w| w[0] <= w[1]), "{t:?}");
    let close = t.iter().position(|s| s.starts_with("Đóng")).expect("Đóng…");
    let last = t.iter().rposition(|s| s.starts_with("Đ")).unwrap();
    let z = t.iter().rposition(|s| s.starts_with('T')).unwrap();
    assert!(close < z && last < t.len() - 1, "{t:?}");
}

#[test]
fn the_sort_key_table_is_aligned() {
    assert_eq!(crate::i18n::sort_key("Đóng Tệp ƯỞ"), "dong tep uo");
}

/// A `/keys` tab keeps up with the interface language.
#[test]
fn an_open_keys_tab_is_written_again_when_the_language_changes() {
    let cfg = tempfile::tempdir().unwrap();
    let mut app = app_with_config(cfg.path());
    app.settings.language = UiLanguage::Vi;
    run(&mut app, "/keys");
    let heading = crate::i18n::t(crate::i18n::Lang::Vi, "slash.keys_heading");
    assert!(
        app.docs
            .last()
            .unwrap()
            .buffer
            .text()
            .to_string()
            .contains(heading)
    );
    run(&mut app, "/lang en");
    let en = crate::i18n::t(crate::i18n::Lang::En, "slash.keys_heading");
    let table = app.docs.last().unwrap().buffer.text().to_string();
    assert!(table.contains(en) && !table.contains(heading), "{table}");
}
