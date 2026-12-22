//! What a picture tab says: one waiting refusal however often it is asked, and plain words
//! when its file is deleted. LOCAL and an SSH place.

use std::fs;
use std::path::PathBuf;

use crossterm::event::KeyCode;
use vr_core::FsEvent;
use vr_media::MediaError;

use crate::app::{App, Focus};
use crate::app_tests::{press, run};
use crate::commands::file;
use crate::explorer_tests::{TwoPlaces, two_places};
use crate::i18n::Lang;
use crate::media;
use crate::media::testing::{cover_with, decode_with};
use crate::media_tests::{by_len, quiet, show};
use crate::place_jobs;
use crate::places::PlaceId;
use crate::slash_tests::{key, notices, typ};

struct Fx {
    t: TwoPlaces,
    place: PlaceId,
    disk: PathBuf,
}

fn window(ssh: bool) -> Fx {
    let mut t = two_places("bob@devbox", "devbox");
    let (place, disk) = if ssh {
        (t.ssh, t.server.clone())
    } else {
        (PlaceId::LOCAL, t.local.clone())
    };
    for name in ["a.png", "b.png", "a.mp4", "a.svg", "n.txt"] {
        fs::write(disk.join(name), "<svg/>").unwrap();
    }
    t.app.recovery_dir = Some(t.local.with_file_name("recovery"));
    t.app.explorer.visible = false;
    t.app.focus = Focus::Editor;
    decode_with(&mut t.app, |ask| Ok(by_len(ask.bytes)));
    cover_with(&mut t.app, |_, _| Err(MediaError::ToolMissing("ffmpeg")));
    Fx { t, place, disk }
}

impl Fx {
    fn open(&mut self, name: &str) {
        let path = self.t.local.join(name);
        let r = place_jobs::open_at(&mut self.t.app, self.place, path, false);
        assert!(!matches!(r, Some(Err(_))), "{r:?}");
        quiet(&mut self.t.app);
        show(&mut self.t.app);
        quiet(&mut self.t.app);
        self.t.app.notices.clear();
    }

    fn delete(&mut self, name: &str) {
        fs::remove_file(self.disk.join(name)).unwrap();
        let ev = FsEvent::Removed(self.t.local.join(name));
        if self.place.is_local() {
            self.t.app.handle_fs_event(ev);
        } else {
            self.t.app.apply_place_event(self.place, ev);
        }
        quiet(&mut self.t.app);
    }

    fn refusal(&self) -> String {
        media::refusal(&self.t.app, self.t.app.active).expect("a picture tab")
    }
}

fn waiting(app: &App, text: &str) -> usize {
    app.notices.iter().filter(|n| n.text == text).count()
}

/// Every way of asking a picture tab to change.
fn ask_all(app: &mut App) {
    typ(app, "abcdef");
    key(app, KeyCode::Enter);
    key(app, KeyCode::Backspace);
    app.handle_paste("pasted");
    app.clipboard.set("copied").unwrap();
    press(app, "ctrl+s");
    for cmd in [
        "file.save",
        "file.save_as",
        "edit.paste",
        "edit.cut",
        "edit.undo",
        "edit.redo",
        "edit.delete_line",
        "edit.toggle_comment",
    ] {
        run(app, cmd);
        crate::commands::palette::close(app);
        crate::commands::find::close_box(app);
        app.focus = Focus::Editor;
    }
    let i = app.active;
    file::save_doc(app, i);
}

#[test]
fn many_refusals_leave_one_notice_that_one_esc_removes() {
    for ssh in [false, true] {
        let mut fx = window(ssh);
        fx.open("a.png");
        let text = fx.refusal();
        let app = &mut fx.t.app;
        ask_all(app);
        assert_eq!(waiting(app, &text), 1, "{ssh}: {}", notices(app));
        assert_eq!(app.notices.len(), 1, "{ssh}: {}", notices(app));
        key(app, KeyCode::Esc);
        assert_eq!(app.notices.len(), 0, "{ssh}: {}", notices(app));
        typ(app, "x");
        assert_eq!(waiting(app, &text), 1, "{ssh}: {}", notices(app));
    }
}

#[test]
fn a_refusal_never_swallows_another_notice() {
    for ssh in [false, true] {
        let mut fx = window(ssh);
        fx.open("a.png");
        let a = fx.refusal();
        typ(&mut fx.t.app, "x");
        fx.t.app.error("something else");
        typ(&mut fx.t.app, "xy");
        let front = |app: &App| app.notices.front().map(|n| n.text.clone());
        assert_eq!(front(&fx.t.app), Some(a.clone()), "{ssh}");
        let said = fx.t.app.notices.len();
        assert_eq!(said, 2, "{}", notices(&fx.t.app));

        let first = fx.t.app.active;
        let notes = fx.t.app.notices.clone();
        fx.open("b.png");
        fx.t.app.notices = notes;
        let b = fx.refusal();
        typ(&mut fx.t.app, "xy");
        assert_eq!(waiting(&fx.t.app, &b), 1, "{}", notices(&fx.t.app));
        assert_eq!(waiting(&fx.t.app, &a), 1, "{}", notices(&fx.t.app));
        assert_eq!(waiting(&fx.t.app, "something else"), 1);

        // An answer for the first tab names that file, whichever tab is shown.
        fx.t.app.notices.clear();
        file::save_doc(&mut fx.t.app, first);
        assert_eq!(waiting(&fx.t.app, &a), 1, "{}", notices(&fx.t.app));
    }
}

#[test]
fn a_deleted_picture_is_told_in_plain_words() {
    let cases = [
        (
            Lang::En,
            false,
            "a.png",
            "a.png was deleted on disk; the last picture stays shown",
        ),
        (
            Lang::En,
            true,
            "a.png",
            "a.png was deleted on bob@devbox; the last picture stays shown",
        ),
        (
            Lang::Vi,
            false,
            "a.svg",
            "a.svg đã bị xóa trên đĩa; hình cuối cùng vẫn được hiện",
        ),
        (
            Lang::Vi,
            true,
            "a.svg",
            "a.svg đã bị xóa trên bob@devbox; hình cuối cùng vẫn được hiện",
        ),
        (Lang::En, false, "a.mp4", "a.mp4 was deleted on disk"),
        (Lang::Vi, true, "a.mp4", "a.mp4 đã bị xóa trên bob@devbox"),
    ];
    for (lang, ssh, name, want) in cases {
        let mut fx = window(ssh);
        fx.t.app.settings.language = lang;
        fx.open(name);
        fx.delete(name);
        assert_eq!(notices(&fx.t.app), want, "{lang:?} {ssh} {name}");
    }
}

#[test]
fn a_deleted_text_file_keeps_the_text_wording() {
    for ssh in [false, true] {
        for name in ["n.txt", "a.svg"] {
            let mut fx = window(ssh);
            let path = fx.t.local.join(name);
            file::open_as_text(&mut fx.t.app, fx.place, path, false);
            quiet(&mut fx.t.app);
            fx.t.app.notices.clear();
            fx.delete(name);
            let want = crate::remote::lifecycle::kept_notice(&fx.t.app, fx.place, name, true);
            assert_eq!(notices(&fx.t.app), want, "{ssh} {name}");
        }
    }
}
