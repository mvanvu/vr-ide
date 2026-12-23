//! The SSH connection dialogs and notices (UI spec S4, S5, S7, S8, S9, S10).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

use crate::app::{App, NoticeLevel};
use crate::app_tests::test_app;
use crate::clipboard::MemoryClipboard;
use crate::commands::dialog::DialogAction;
use crate::commands::ssh_dialogs::{
    self, Answer, HostKeyRefused, Leave, LeaveFacts, Note, RemoveFacts, SshAsk,
};
use crate::i18n::{self, Lang};
use crate::ssh_conn::model::{
    AskWhy, AuthKind, ConnId, Fail, NoticeKind, Rejected, SavedConnection, SecretKind,
};
use crate::theme::Theme;
use crate::ui::dialog::DialogWidget;

const FP: &str = "SHA256:Xk3fV0mQ0c3m5kq1Y7m3Gq6S2V0d8b1Y5H4kR9wQe2A";

/// Catalog text of `key` (the product code that names the key is what the scanner checks).
fn text(lang: Lang, key: &'static str) -> &'static str {
    let lookup = i18n::t;
    lookup(lang, key)
}

fn conn(n: u8) -> SavedConnection {
    SavedConnection {
        id: ConnId([n; 16]),
        name: "web-prod".into(),
        host: "host.example".into(),
        port: 22,
        user: Some("deploy".into()),
        auth: AuthKind::Password,
        start_folder: None,
        has_password: true,
        has_passphrase: false,
    }
}

struct Fx {
    app: App,
    clip: MemoryClipboard,
    _dir: tempfile::TempDir,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let (app, clip) = test_app(dir.path());
        Fx {
            app,
            clip,
            _dir: dir,
        }
    }

    fn vi() -> Fx {
        let mut fx = Fx::new();
        fx.app.settings.language = Lang::Vi;
        fx
    }

    fn key_at(&mut self, code: KeyCode, at: Instant) {
        self.app
            .handle_key_at(KeyEvent::new(code, KeyModifiers::NONE), at);
    }

    fn answers(&mut self) -> Vec<Answer> {
        ssh_dialogs::take_answers(&mut self.app)
    }

    fn ask(&self) -> Option<&SshAsk> {
        match self.app.dialog.as_ref().map(|d| &d.action) {
            Some(DialogAction::Ssh(a)) => Some(a),
            _ => None,
        }
    }

    fn confirm(&self) -> &crate::ui::dialog::ConfirmDialog {
        match &self.app.dialog.as_ref().unwrap().widget {
            DialogWidget::Confirm(c) => c,
            DialogWidget::Prompt(_) => panic!("a prompt is open"),
        }
    }

    fn buttons(&self) -> Vec<String> {
        self.confirm().buttons.clone()
    }

    fn message(&self) -> String {
        self.confirm().message.clone()
    }

    /// The open dialog drawn on a `cols`×`rows` screen at `now`.
    fn draw(&mut self, cols: u16, rows: u16, now: Instant) -> Vec<String> {
        let mut t = Terminal::new(TestBackend::new(cols, rows)).unwrap();
        let lang = self.app.lang();
        let d = self.app.dialog.as_mut().unwrap();
        t.draw(|f| {
            d.widget
                .render_at(f, f.area(), &Theme::default(), lang, now)
        })
        .unwrap();
        let b = t.backend().buffer();
        (0..b.area.height)
            .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect())
            .collect()
    }

    fn last_notice(&self) -> Option<(NoticeLevel, String)> {
        self.app
            .notices
            .iter()
            .last()
            .map(|n| (n.level, n.text.clone()))
    }
}

fn host_key(fx: &mut Fx, c: &SavedConnection, attempt: u64) -> Instant {
    let t0 = Instant::now();
    ssh_dialogs::ask_host_key(&mut fx.app, c, attempt, "ED25519", FP, true).unwrap();
    t0
}

fn one_host_key_answer(fx: &mut Fx) -> (ConnId, u64, bool) {
    let mut a = fx.answers();
    assert_eq!(a.len(), 1, "{a:?}");
    match a.pop().unwrap() {
        Answer::HostKey {
            id,
            attempt,
            accept,
        } => (id, attempt, accept),
        other => panic!("{other:?}"),
    }
}

// ---- S4 ----------------------------------------------------------------------------------

#[test]
fn host_key_dialog_shows_the_saved_entry_and_only_the_parsed_key() {
    let mut fx = Fx::new();
    let mut c = conn(1);
    c.port = 2222;
    let t0 = host_key(&mut fx, &c, 7);
    let msg = fx.message();
    assert!(msg.contains("First connection to web-prod: host.example, port 2222."));
    assert!(msg.contains(&format!("ED25519 {FP}")));
    assert_eq!(fx.buttons(), ["Accept", "Cancel"]);
    assert_eq!(fx.confirm().selected, 1, "starts on [Cancel]");
    let screen = fx.draw(80, 24, t0).join("\n");
    assert!(screen.contains(&format!("ED25519 {FP}")), "{screen}");
    assert!(screen.contains("Left, then Enter: Accept"), "{screen}");
}

#[test]
fn a_prompt_with_escapes_or_a_bad_fingerprint_opens_nothing_and_refuses() {
    let c = conn(1);
    for (ty, fp) in [
        ("ED25519\u{1b}[31m", FP),
        ("ed25519", FP),
        ("ED25519", "SHA256:short"),
        ("ED25519", &format!("{FP}\u{202e}")[..]),
        ("ED25519", &FP.replace('X', "-")[..]),
    ] {
        let mut fx = Fx::new();
        let r = ssh_dialogs::ask_host_key(&mut fx.app, &c, 3, ty, fp, true);
        assert_eq!(r, Err(HostKeyRefused::Unparsed), "{ty:?} {fp:?}");
        assert!(fx.app.dialog.is_none());
        assert_eq!(one_host_key_answer(&mut fx), (c.id, 3, false));
    }
}

#[test]
fn an_automatic_attempt_never_opens_the_host_key_dialog() {
    let mut fx = Fx::new();
    let c = conn(1);
    let r = ssh_dialogs::ask_host_key(&mut fx.app, &c, 1, "ED25519", FP, false);
    assert_eq!(r, Err(HostKeyRefused::Automatic));
    assert!(fx.app.dialog.is_none());
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 1, false));
}

#[test]
fn enter_never_accepts_from_cancel_and_an_early_enter_after_left_does_nothing() {
    let mut fx = Fx::new();
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 2);
    let ms = |n| t0 + Duration::from_millis(n);
    fx.key_at(KeyCode::Enter, ms(100));
    assert!(fx.ask().is_some(), "a key inside the guard is dropped");
    fx.key_at(KeyCode::Left, ms(700));
    assert_eq!(fx.confirm().selected, 0);
    fx.key_at(KeyCode::Enter, ms(800));
    assert!(fx.ask().is_some(), "the focus move restarted the guard");
    assert!(fx.answers().is_empty());
    fx.key_at(KeyCode::Enter, ms(1300));
    assert!(fx.app.dialog.is_none());
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 2, true));
}

#[test]
fn enter_on_cancel_and_esc_cancel_with_the_notice() {
    for code in [KeyCode::Enter, KeyCode::Esc] {
        let mut fx = Fx::new();
        let c = conn(1);
        let t0 = host_key(&mut fx, &c, 2);
        fx.key_at(code, t0 + Duration::from_millis(700));
        assert!(fx.app.dialog.is_none());
        assert_eq!(one_host_key_answer(&mut fx), (c.id, 2, false));
        let (level, notice) = fx.last_notice().unwrap();
        assert_eq!(level, NoticeLevel::Warning);
        assert_eq!(notice, "web-prod: host key not accepted; nothing was saved");
    }
}

#[test]
fn a_click_on_accept_counts_only_after_the_guard() {
    let mut fx = Fx::new();
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 4);
    fx.draw(80, 24, t0);
    let r = fx.confirm().button_areas[0];
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: r.x,
        row: r.y,
        modifiers: KeyModifiers::NONE,
    };
    let early = crate::commands::dialog::handle_mouse(&mut fx.app, &click, t0);
    assert_eq!(early, crate::ui::dialog::Outcome::Pending);
    let late = t0 + Duration::from_millis(600);
    let o = crate::commands::dialog::handle_mouse(&mut fx.app, &click, late);
    assert_eq!(o, crate::ui::dialog::Outcome::Chosen(0));
}

#[test]
fn the_loop_tick_closes_the_host_key_dialog_after_120_seconds() {
    let mut fx = Fx::new();
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 9);
    fx.app.tick(t0 + Duration::from_secs(119));
    assert!(fx.ask().is_some());
    assert!(fx.answers().is_empty());
    fx.app.tick(t0 + Duration::from_secs(121));
    assert!(fx.app.dialog.is_none());
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 9, false));
    let (_, notice) = fx.last_notice().unwrap();
    assert_eq!(
        notice,
        "web-prod: no answer about the host key in 2 minutes; nothing was saved"
    );
}

#[test]
fn the_tick_redraws_once_the_guard_ends() {
    let mut fx = Fx::new();
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 1);
    fx.app.dirty = false;
    fx.app.tick(t0 + Duration::from_millis(600));
    assert!(
        fx.app.dirty,
        "the frame after the guard draws [Accept] undimmed"
    );
    fx.app.dirty = false;
    crate::commands::dialog::tick(&mut fx.app, t0 + Duration::from_secs(5));
    assert!(!fx.app.dirty, "no redraw long after the guard");
}

#[test]
fn the_fingerprint_wraps_by_characters_on_a_narrow_screen_never_cut() {
    let mut fx = Fx::new();
    let t0 = host_key(&mut fx, &conn(1), 1);
    let screen = fx.draw(44, 30, t0);
    let joined: String = screen
        .iter()
        .map(|l| l.trim_matches(|c| c == ' ' || c == '│'))
        .collect::<Vec<_>>()
        .concat();
    assert!(joined.contains(&FP[7..]), "{screen:#?}");
    assert!(!screen.concat().contains('…'));
}

#[test]
fn a_newer_ask_for_the_same_connection_replaces_the_older_which_answers_cancel() {
    let mut fx = Fx::new();
    let c = conn(1);
    host_key(&mut fx, &c, 1);
    host_key(&mut fx, &c, 2);
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 1, false));
    assert!(matches!(fx.ask(), Some(SshAsk::HostKey { attempt: 2, .. })));
}

#[test]
fn an_ssh_dialog_waits_behind_another_dialog_and_its_guard_starts_when_shown() {
    let mut fx = Fx::new();
    fx.app.open_dialog(
        DialogWidget::Confirm(crate::ui::dialog::ConfirmDialog::new("Other", "x", &["OK"])),
        DialogAction::GotoLine,
    );
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 5);
    assert!(fx.ask().is_none(), "the open dialog is not replaced");
    assert!(ssh_dialogs::is_asking(&fx.app, c.id));
    fx.app.dialog = None;
    let shown = t0 + Duration::from_secs(10);
    crate::commands::dialog::tick(&mut fx.app, shown);
    assert!(fx.ask().is_some());
    assert_eq!(fx.confirm().selected, 1);
    fx.key_at(KeyCode::Left, shown + Duration::from_millis(100));
    assert_eq!(fx.confirm().selected, 1, "the guard restarted when shown");
    // The timeout counts from the ask, not from the show.
    crate::commands::dialog::tick(&mut fx.app, t0 + Duration::from_secs(121));
    assert!(fx.app.dialog.is_none());
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 5, false));
}

/// Esc on the open non-SSH dialog, then one loop pass at `at`.
fn close_other_and_tick(fx: &mut Fx, at: Instant) {
    assert!(fx.ask().is_none(), "the other dialog is on top");
    fx.key_at(KeyCode::Esc, at);
    assert!(fx.app.dialog.is_none());
    crate::commands::dialog::tick(&mut fx.app, at);
}

fn other_dialog(fx: &mut Fx) {
    fx.app.open_dialog(
        DialogWidget::Confirm(crate::ui::dialog::ConfirmDialog::new("Other", "x", &["OK"])),
        DialogAction::GotoLine,
    );
}

#[test]
fn another_dialog_over_the_host_key_dialog_holds_it_and_it_comes_back_with_its_timeout() {
    let mut fx = Fx::new();
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 6);
    fx.key_at(KeyCode::Left, t0 + Duration::from_millis(700));
    assert_eq!(fx.confirm().selected, 0, "focus on [Accept]");
    // A deferred file job asks its own question (place_jobs opens it with App::open_dialog).
    other_dialog(&mut fx);
    assert!(ssh_dialogs::is_asking(&fx.app, c.id), "S4 waits");
    assert!(fx.answers().is_empty(), "no answer while it waits");
    let back = t0 + Duration::from_secs(30);
    close_other_and_tick(&mut fx, back);
    assert!(matches!(fx.ask(), Some(SshAsk::HostKey { attempt: 6, .. })));
    assert_eq!(fx.confirm().selected, 1, "back on [Cancel]");
    fx.key_at(KeyCode::Left, back + Duration::from_millis(100));
    assert_eq!(
        fx.confirm().selected,
        1,
        "the guard restarted when it came back"
    );
    fx.app.tick(t0 + Duration::from_secs(119));
    assert!(fx.ask().is_some() && fx.answers().is_empty());
    fx.app.tick(t0 + Duration::from_secs(121));
    assert!(fx.app.dialog.is_none());
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 6, false));
    let (_, notice) = fx.last_notice().unwrap();
    assert_eq!(
        notice,
        "web-prod: no answer about the host key in 2 minutes; nothing was saved"
    );
}

#[test]
fn another_dialog_over_the_secret_dialog_holds_it_with_what_was_typed() {
    let mut fx = Fx::new();
    let c = conn(1);
    ssh_dialogs::ask_secret(&mut fx.app, &c, 8, SecretKind::Password, AskWhy::Run);
    let t = Instant::now();
    fx.key_at(KeyCode::Char('p'), t);
    other_dialog(&mut fx);
    assert!(ssh_dialogs::is_asking(&fx.app, c.id));
    close_other_and_tick(&mut fx, t);
    assert!(matches!(fx.ask(), Some(SshAsk::Secret { attempt: 8, .. })));
    fx.key_at(KeyCode::Enter, t);
    let a = fx.answers();
    assert!(
        matches!(
            &a[..],
            [Answer::Secret {
                attempt: 8,
                secret: Some(_),
                ..
            }]
        ),
        "{a:?}"
    );
}

#[test]
fn a_waiting_host_key_dialog_ages_and_times_out_behind_another_dialog() {
    let mut fx = Fx::new();
    other_dialog(&mut fx);
    let c = conn(1);
    let t0 = host_key(&mut fx, &c, 5);
    fx.app.tick(t0 + Duration::from_secs(119));
    assert!(ssh_dialogs::is_asking(&fx.app, c.id));
    assert!(fx.answers().is_empty());
    fx.app.tick(t0 + Duration::from_secs(121));
    assert!(
        !ssh_dialogs::is_asking(&fx.app, c.id),
        "gone at its timeout"
    );
    assert_eq!(one_host_key_answer(&mut fx), (c.id, 5, false));
    let (_, notice) = fx.last_notice().unwrap();
    assert!(notice.contains("no answer about the host key in 2 minutes"));
    assert!(fx.app.dialog.is_some(), "the other dialog stays");
    close_other_and_tick(&mut fx, t0 + Duration::from_secs(122));
    assert!(fx.app.dialog.is_none(), "nothing opens for the ended ask");
}

#[test]
fn withdraw_closes_the_ask_of_that_attempt_open_or_waiting_without_an_answer() {
    let mut fx = Fx::new();
    let (a, b) = (conn(1), conn(2));
    host_key(&mut fx, &a, 1);
    ssh_dialogs::ask_secret(&mut fx.app, &b, 3, SecretKind::Password, AskWhy::Run);
    assert!(ssh_dialogs::is_asking(&fx.app, b.id), "the secret waits");
    assert!(
        !ssh_dialogs::withdraw(&mut fx.app, a.id, 2),
        "another attempt"
    );
    assert!(
        !ssh_dialogs::withdraw(&mut fx.app, b.id, 1),
        "another attempt"
    );
    assert!(fx.ask().is_some());
    assert!(ssh_dialogs::withdraw(&mut fx.app, a.id, 1));
    assert!(fx.app.dialog.is_none());
    assert!(ssh_dialogs::withdraw(&mut fx.app, b.id, 3));
    assert!(!ssh_dialogs::is_asking(&fx.app, b.id));
    crate::commands::dialog::tick(&mut fx.app, Instant::now());
    assert!(fx.app.dialog.is_none(), "nothing left to open");
    assert!(fx.answers().is_empty(), "a withdrawn ask answers nothing");
    // Only host-key and secret asks belong to an attempt.
    ssh_dialogs::show_details(&mut fx.app, &a, &Fail::NoKeyring, None);
    assert!(!ssh_dialogs::withdraw(&mut fx.app, a.id, 1));
    assert!(fx.ask().is_some());
}

#[test]
fn host_key_hint_is_the_dim_row_under_the_buttons() {
    for mut fx in [Fx::new(), Fx::vi()] {
        let t0 = host_key(&mut fx, &conn(1), 1);
        let screen = fx.draw(80, 24, t0);
        let lang = fx.app.lang();
        let row_of = |s: &str| screen.iter().position(|r| r.contains(s));
        let accept = format!("[{}]", text(lang, "ssh_conn.hk_accept"));
        let buttons = row_of(&accept).expect("buttons");
        let hint: String = text(lang, "ssh_conn.hk_keys").chars().take(12).collect();
        assert_eq!(
            row_of(&hint),
            Some(buttons + 1),
            "{lang:?}\n{}",
            screen.join("\n")
        );
        assert!(!screen.concat().contains("↑↓"), "{lang:?} fits 80x24");
    }
}

#[test]
fn ssh_said_follows_a_blank_row_in_the_dim_colour() {
    for mut fx in [Fx::new(), Fx::vi()] {
        let fail = Fail::HostKeyChanged {
            hint: "ssh-keygen -R host.example".into(),
        };
        ssh_dialogs::show_details(&mut fx.app, &conn(1), &fail, Some("@@@ WARNING"));
        let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let lang = fx.app.lang();
        let d = fx.app.dialog.as_mut().unwrap();
        t.draw(|f| {
            d.widget
                .render_at(f, f.area(), &Theme::default(), lang, Instant::now())
        })
        .unwrap();
        let b = t.backend().buffer();
        let rows: Vec<String> = (0..b.area.height)
            .map(|y| (0..b.area.width).map(|x| b[(x, y)].symbol()).collect())
            .collect();
        let label = text(lang, "ssh_conn.ssh_said");
        let label = &label[..label.find('{').unwrap()];
        let y = rows
            .iter()
            .position(|r| r.contains(label))
            .expect("ssh said shown");
        assert!(
            rows[y - 1].contains("│ ")
                && rows[y - 1]
                    .trim_matches(|c| c == ' ' || c == '│')
                    .is_empty()
        );
        assert!(rows[y - 2].contains("ssh-keygen -R host.example"));
        let x = rows[y][..rows[y].find(label).unwrap()].chars().count() as u16;
        assert_eq!(b[(x, y as u16)].style().fg, Theme::default().dim.fg);
        assert!(!rows.concat().contains("↑↓"), "{lang:?} fits 80x24");
    }
}

// ---- S5 ----------------------------------------------------------------------------------

#[test]
fn ssh_said_is_one_sanitized_line_of_the_last_512_bytes() {
    let raw = format!(
        "{}\n\u{1b}[31mWARNING\u{202e}\tREMOTE HOST\r\nIDENTIFICATION HAS CHANGED!\u{7}",
        "a".repeat(2000)
    );
    let s = ssh_dialogs::ssh_said(&raw).unwrap();
    assert!(s.len() <= 512);
    assert!(s.chars().all(|c| !c.is_control()), "{s:?}");
    assert!(!s.contains('\u{202e}'));
    assert!(s.ends_with("IDENTIFICATION HAS CHANGED!^G"), "{s:?}");
    assert!(s.contains("^[[31mWARNING"));
    assert_eq!(ssh_dialogs::ssh_said(" \n\t"), None);
}

#[test]
fn keygen_command_quotes_a_port_and_refuses_a_bad_host() {
    assert_eq!(
        ssh_dialogs::keygen_command("host.example", 22).as_deref(),
        Some("ssh-keygen -R host.example")
    );
    assert_eq!(
        ssh_dialogs::keygen_command("db.host.example", 2222).as_deref(),
        Some("ssh-keygen -R '[db.host.example]:2222'")
    );
    assert_eq!(
        ssh_dialogs::keygen_command("2001:db8::1", 22).as_deref(),
        Some("ssh-keygen -R 2001:db8::1")
    );
    assert_eq!(
        ssh_dialogs::keygen_command("2001:db8::1", 2222).as_deref(),
        Some("ssh-keygen -R '[2001:db8::1]:2222'")
    );
    for bad in ["a;rm -rf ~", "-oProxyCommand=x", "a b", "$(id)", "h'x"] {
        assert_eq!(ssh_dialogs::keygen_command(bad, 22), None, "{bad}");
    }
}

#[test]
fn host_key_changed_details_has_no_accept_and_copies_the_checked_command() {
    let mut fx = Fx::new();
    let c = conn(1);
    let fail = Fail::HostKeyChanged {
        hint: "ssh-keygen -R '[alias.example]:2200'".into(),
    };
    ssh_dialogs::show_details(&mut fx.app, &c, &fail, Some("@@@ WARNING\n@@@"));
    assert_eq!(fx.buttons(), ["Copy Command", "Close"]);
    assert_eq!(fx.confirm().title, "Host Key Changed");
    let msg = fx.message();
    assert!(msg.contains("The host key of host.example is not the one saved"));
    assert!(
        msg.ends_with("\n  ssh-keygen -R '[alias.example]:2200'\n"),
        "a blank row before ssh said: {msg}"
    );
    assert_eq!(
        fx.confirm().note.as_deref(),
        Some("ssh said: @@@ WARNING @@@")
    );
    let t = Instant::now();
    fx.key_at(KeyCode::Left, t);
    fx.key_at(KeyCode::Enter, t);
    assert_eq!(
        fx.clip.contents().as_deref(),
        Some("ssh-keygen -R '[alias.example]:2200'")
    );
    assert!(fx.ask().is_some(), "the dialog stays after Copy");
    fx.key_at(KeyCode::Esc, t);
    assert!(fx.app.dialog.is_none());
    assert!(fx.answers().is_empty(), "Details answers nothing");
}

/// D-SSH2-79: the SSHFP mismatch has no known_hosts line to remove, so its Details never offers
/// `ssh-keygen -R`; it names the saved host, says vr-ide does not connect and how to check the
/// key out of band, in both languages, with Close only.
#[test]
fn sshfp_mismatch_details_never_hint_ssh_keygen() {
    let c = conn(1);
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        let said = "Update the SSHFP RR in DNS with the new host key to get rid of this message.";
        ssh_dialogs::show_details(&mut fx.app, &c, &Fail::HostKeyDnsMismatch, Some(said));
        assert_eq!(
            fx.buttons(),
            [crate::i18n::t(lang, "ssh_conn.close")],
            "{lang:?}"
        );
        let msg = fx.message();
        assert!(!msg.contains("ssh-keygen"), "{lang:?}: {msg}");
        assert!(!msg.contains("known_hosts"), "{lang:?}: {msg}");
        assert!(msg.contains("host.example"), "{lang:?}: {msg}");
        assert!(msg.contains("SSHFP"), "{lang:?}: {msg}");
        assert!(fx.clip.contents().is_none(), "{lang:?}");
        // Its S10 notice (D-SSH2-82) is a warning like the changed key's, without the hint.
        let (level, note) = ssh_dialogs::note_text(lang, &Note::HostKeyDnsMismatch, &c);
        assert_eq!(level, NoticeLevel::Warning, "{lang:?}");
        assert!(
            note.contains("web-prod") && note.contains("host.example") && note.contains("SSHFP"),
            "{lang:?}: {note}"
        );
        assert!(!note.contains("ssh-keygen"), "{lang:?}: {note}");
    }
    let mut fx = Fx::new();
    ssh_dialogs::show_details(&mut fx.app, &c, &Fail::HostKeyDnsMismatch, None);
    assert!(
        fx.message().contains("vr-ide does not connect"),
        "{}",
        fx.message()
    );
}

/// The saved host may be a name ssh stored no key under: without a checked command there is none
/// to copy, and the text names no file.
#[test]
fn a_hint_that_is_not_a_checked_command_gives_no_command() {
    let c = conn(1);
    for hint in [
        "ssh-keygen -R '[host.example]:22'",
        "ssh-keygen -R host.example; rm -rf ~",
        "ssh-keygen -R [evil]:22",
        "ssh-keygen -R '[a b]:22'",
        "ssh-keygen -R 'x\u{1b}]:22'",
        "",
    ] {
        let mut fx = Fx::new();
        let fail = Fail::HostKeyChanged { hint: hint.into() };
        ssh_dialogs::show_details(&mut fx.app, &c, &fail, None);
        let msg = fx.message();
        assert!(
            msg.starts_with("The host key of host.example is not the one saved"),
            "{msg}"
        );
        assert!(msg.ends_with("vr-ide does not connect."), "{hint:?}: {msg}");
        assert!(
            !msg.contains("ssh-keygen") && !msg.contains("known_hosts"),
            "{hint:?}: {msg}"
        );
        assert_eq!(fx.buttons(), ["Close"], "{hint:?}");
        assert_eq!(fx.confirm().note, None, "no ssh said line without output");
    }
}

#[test]
fn other_classes_get_a_fixed_body_and_close_only() {
    let c = conn(1);
    let cases = [
        (
            Fail::SshTooOld {
                version: Some("OpenSSH_8.2p1 Ubuntu-4, OpenSSL 1.1.1f".into()),
            },
            "this system has OpenSSH_8.2p1.",
        ),
        (
            Fail::SshTooOld {
                version: Some("\u{1b}]0;x".into()),
            },
            "this system has an older OpenSSH.",
        ),
        (
            Fail::NeedsInput { jump: false },
            "(ssh deploy@host.example)",
        ),
        (
            Fail::NeedsInput { jump: true },
            "A jump host set in ~/.ssh/config asked for input (a password, a host key confirmation or other input).",
        ),
        (Fail::NoKeyring, "No secure store on this system"),
    ];
    for (fail, body) in cases {
        let mut fx = Fx::new();
        ssh_dialogs::show_details(&mut fx.app, &c, &fail, None);
        assert_eq!(fx.buttons(), ["Close"]);
        assert!(fx.message().contains(body), "{fail:?}: {}", fx.message());
        let reason = crate::commands::ssh_form::fail_text(Lang::En, &fail);
        assert_eq!(fx.confirm().title, format!("web-prod: {reason}"));
    }
}

// ---- S7 ----------------------------------------------------------------------------------

#[test]
fn remove_when_not_connected_names_what_it_deletes_and_starts_on_cancel() {
    let mut fx = Fx::new();
    let c = conn(1);
    let facts = RemoveFacts {
        recovery: vec![".env".into()],
        ..RemoveFacts::default()
    };
    ssh_dialogs::ask_remove(&mut fx.app, &c, &facts);
    assert_eq!(fx.confirm().title, "Remove web-prod");
    assert_eq!(fx.buttons(), ["Remove", "Cancel"]);
    assert_eq!(fx.confirm().selected, 1);
    assert_eq!(
        fx.message(),
        [
            "vr-ide deletes this connection and its saved password from the system keyring.",
            "The helper vr-ide installed on the server stays there (it is removed at a disconnect only).",
            "1 recovery copy of its unsaved server files is deleted: .env.",
            "~/.ssh (keys, known_hosts, config) is not touched.",
        ]
        .join("\n")
    );
    let t = Instant::now();
    fx.key_at(KeyCode::Enter, t);
    assert!(fx.answers().is_empty(), "Enter on [Cancel] removes nothing");
    ssh_dialogs::ask_remove(&mut fx.app, &c, &facts);
    fx.key_at(KeyCode::Left, t);
    fx.key_at(KeyCode::Enter, t);
    let a = fx.answers();
    assert!(
        matches!(a[..], [Answer::Remove { id, save_all: false }] if id == c.id),
        "{a:?}"
    );
}

#[test]
fn remove_while_connected_with_an_unsaved_file_offers_save_all_only() {
    let mut fx = Fx::new();
    let mut c = conn(1);
    c.auth = AuthKind::Key {
        identity: PathBuf::from("/home/u/.ssh/id_example"),
    };
    c.has_password = false;
    c.has_passphrase = true;
    let facts = RemoveFacts {
        connected: Some(LeaveFacts {
            unsaved: vec![".env".into()],
            running: vec![">_ web-prod (2)".into()],
            terminals: 2,
        }),
        ..RemoveFacts::default()
    };
    ssh_dialogs::ask_remove(&mut fx.app, &c, &facts);
    assert_eq!(fx.buttons(), ["Save All", "Cancel"]);
    let msg = fx.message();
    assert!(msg.starts_with(
        "vr-ide deletes this connection and its saved passphrase from the system keyring.\nIt is connected: Remove disconnects it first, which ends:\n- 1 unsaved file (.env)\n- a program running in >_\u{a0}web-prod\u{a0}(2)\n- 2 terminals\nThe helper vr-ide installed on the server is removed after the disconnect"
    ), "{msg}");
    assert!(msg.ends_with("Save All saves the files on the server, then removes."));
    let t = Instant::now();
    fx.key_at(KeyCode::Left, t);
    fx.key_at(KeyCode::Enter, t);
    let a = fx.answers();
    assert!(
        matches!(a[..], [Answer::Remove { save_all: true, .. }]),
        "{a:?}"
    );
}

#[test]
fn remove_of_an_entry_without_a_secret_says_so() {
    let mut fx = Fx::new();
    let mut c = conn(1);
    c.has_password = false;
    ssh_dialogs::ask_remove(&mut fx.app, &c, &RemoveFacts::default());
    assert!(
        fx.message()
            .starts_with("vr-ide deletes this connection.\n")
    );
}

#[test]
fn the_longest_dialog_fits_80x24_in_both_languages() {
    for mut fx in [Fx::new(), Fx::vi()] {
        let c = conn(1);
        let facts = RemoveFacts {
            connected: Some(LeaveFacts {
                unsaved: vec![".env".into()],
                running: vec![">_ web-prod (2)".into()],
                terminals: 2,
            }),
            ..RemoveFacts::default()
        };
        ssh_dialogs::ask_remove(&mut fx.app, &c, &facts);
        let screen = fx.draw(80, 24, Instant::now());
        assert!(
            !screen.concat().contains("↑↓"),
            "{:?}: scrolls\n{}",
            fx.app.lang(),
            screen.join("\n")
        );
        let last = text(fx.app.lang(), "ssh_conn.rm_save_note");
        let tail: String = last
            .chars()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        assert!(screen.concat().contains(&tail), "{}", screen.join("\n"));
    }
}

#[test]
fn the_jump_host_details_fit_80x24_in_both_languages() {
    for mut fx in [Fx::new(), Fx::vi()] {
        ssh_dialogs::show_details(
            &mut fx.app,
            &conn(1),
            &Fail::NeedsInput { jump: true },
            None,
        );
        let screen = fx.draw(80, 24, Instant::now());
        let lang = fx.app.lang();
        assert!(
            !screen.concat().contains("↑↓"),
            "{lang:?}: scrolls\n{}",
            screen.join("\n")
        );
        let body = text(lang, "ssh_conn.jump_body");
        let tail: String = body
            .chars()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        assert!(
            screen.concat().contains(&tail),
            "{lang:?}\n{}",
            screen.join("\n")
        );
        assert!(fx.message().contains(body), "{lang:?}");
    }
}

// ---- S8 ----------------------------------------------------------------------------------

#[test]
fn disconnect_with_nothing_running_asks_nothing() {
    let mut fx = Fx::new();
    let facts = LeaveFacts {
        terminals: 3,
        ..LeaveFacts::default()
    };
    assert!(ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts));
    assert!(fx.app.dialog.is_none());
}

/// Long tab names that differ only by their `(n)` suffix stay distinct after the cut, and
/// `>_` never separates from its name.
#[test]
fn long_tab_names_keep_their_suffix_and_stay_together() {
    let mut fx = Fx::new();
    let facts = LeaveFacts {
        unsaved: vec![],
        running: (1..=3)
            .map(|n| format!(">_ a-very-long-name ({n})"))
            .collect(),
        terminals: 3,
    };
    ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts);
    let msg = fx.message();
    for n in 1..=3 {
        assert!(
            msg.contains(&format!(">_\u{a0}a-very-l…\u{a0}({n})")),
            "{msg}"
        );
    }
}

#[test]
fn disconnect_with_programs_only_has_no_discard_and_cuts_tab_names() {
    let mut fx = Fx::new();
    let facts = LeaveFacts {
        unsaved: vec![],
        running: vec![
            ">_ a-very-long-connection-name (2)".into(),
            ">_ b".into(),
            ">_ c".into(),
            ">_ d".into(),
        ],
        terminals: 4,
    };
    assert!(!ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts));
    assert_eq!(fx.confirm().title, "Disconnect from web-prod");
    assert_eq!(fx.buttons(), ["Disconnect", "Cancel"]);
    assert_eq!(fx.confirm().selected, 1);
    assert_eq!(
        fx.message(),
        "Disconnecting web-prod ends:\n- programs running in >_\u{a0}a-very-l…\u{a0}(2), >_\u{a0}b, >_\u{a0}c, …\n- 4 terminals"
    );
    let t = Instant::now();
    fx.key_at(KeyCode::Enter, t);
    assert!(fx.answers().is_empty());
    ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts);
    fx.key_at(KeyCode::Left, t);
    fx.key_at(KeyCode::Enter, t);
    let a = fx.answers();
    assert!(
        matches!(
            a[..],
            [Answer::Disconnect {
                choice: Leave::Disconnect,
                ..
            }]
        ),
        "{a:?}"
    );
}

#[test]
fn disconnect_with_an_unsaved_file_offers_save_all_and_discard() {
    let facts = LeaveFacts {
        unsaved: vec![".env".into()],
        running: vec![],
        terminals: 1,
    };
    for (lefts, want) in [(2, Leave::SaveAll), (1, Leave::Discard)] {
        let mut fx = Fx::new();
        assert!(!ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts));
        assert_eq!(fx.buttons(), ["Save All", "Discard", "Cancel"]);
        assert!(
            fx.message()
                .ends_with("- 1 terminal\nDiscard keeps a copy in the recovery folder.")
        );
        let t = Instant::now();
        for _ in 0..lefts {
            fx.key_at(KeyCode::Left, t);
        }
        fx.key_at(KeyCode::Enter, t);
        let a = fx.answers();
        assert!(
            matches!(&a[..], [Answer::Disconnect { choice, .. }] if *choice == want),
            "{a:?}"
        );
    }
}

// ---- S9 ----------------------------------------------------------------------------------

#[test]
fn ask_once_names_the_target_and_where_the_secret_is_kept() {
    let c = conn(1);
    let cases = [
        (
            AskWhy::Session,
            "No keyring service: it is kept until you log out.",
        ),
        (
            AskWhy::Run,
            "No keyring service: it is kept until vr-ide closes.",
        ),
        (
            AskWhy::Locked,
            "The keyring did not open: the password is used for this connection until vr-ide closes.",
        ),
        (
            AskWhy::KeyringAfterMismatch,
            "It is saved in the system keyring once the connection works.",
        ),
    ];
    for (why, line) in cases {
        let mut fx = Fx::new();
        ssh_dialogs::ask_secret(&mut fx.app, &c, 1, SecretKind::Password, why);
        let DialogWidget::Prompt(p) = &fx.app.dialog.as_ref().unwrap().widget else {
            panic!("no prompt");
        };
        assert_eq!(p.title, "Password for web-prod");
        assert_eq!(
            p.label,
            format!("Password for deploy@host.example.\n{line}")
        );
        assert!(p.secret.is_some(), "a secret field");
        let screen = fx.draw(80, 24, Instant::now()).join("\n");
        assert!(
            screen.contains("Password for deploy@host.example."),
            "{screen}"
        );
    }
    let mut fx = Fx::new();
    let mut k = conn(2);
    k.auth = AuthKind::Key {
        identity: PathBuf::from("/home/user/.ssh/id_example"),
    };
    ssh_dialogs::ask_secret(&mut fx.app, &k, 1, SecretKind::Passphrase, AskWhy::Run);
    let DialogWidget::Prompt(p) = &fx.app.dialog.as_ref().unwrap().widget else {
        panic!("no prompt");
    };
    assert_eq!(p.title, "Passphrase for web-prod");
    assert!(
        p.label
            .starts_with("Passphrase for /home/user/.ssh/id_example.\n")
    );
}

#[test]
fn a_typed_secret_goes_to_the_answer_and_esc_keeps_nothing() {
    let mut fx = Fx::new();
    let c = conn(1);
    ssh_dialogs::ask_secret(&mut fx.app, &c, 4, SecretKind::Password, AskWhy::Locked);
    fx.app.handle_paste("hunter2");
    let t = Instant::now();
    fx.key_at(KeyCode::Enter, t);
    assert!(fx.app.dialog.is_none());
    let a = fx.answers();
    let dbg = format!("{a:?}");
    assert!(!dbg.contains("hunter2"), "{dbg}");
    match &a[..] {
        [
            Answer::Secret {
                id,
                attempt: 4,
                secret: Some(s),
            },
        ] => {
            assert_eq!(*id, c.id);
            assert_eq!(s.expose(), b"hunter2");
        }
        other => panic!("{other:?}"),
    }
    ssh_dialogs::ask_secret(&mut fx.app, &c, 5, SecretKind::Password, AskWhy::Locked);
    fx.app.handle_paste("typed");
    fx.key_at(KeyCode::Esc, t);
    let a = fx.answers();
    assert!(
        matches!(
            a[..],
            [Answer::Secret {
                attempt: 5,
                secret: None,
                ..
            }]
        ),
        "{a:?}"
    );
}

#[test]
fn enter_on_an_empty_secret_asks_again() {
    let mut fx = Fx::new();
    ssh_dialogs::ask_secret(&mut fx.app, &conn(1), 1, SecretKind::Password, AskWhy::Run);
    fx.key_at(KeyCode::Enter, Instant::now());
    assert!(matches!(fx.ask(), Some(SshAsk::Secret { .. })));
    assert!(fx.answers().is_empty());
}

#[test]
fn copy_from_the_secret_field_is_refused_with_a_notice() {
    let mut fx = Fx::new();
    ssh_dialogs::ask_secret(&mut fx.app, &conn(1), 1, SecretKind::Password, AskWhy::Run);
    fx.app.handle_paste("hunter2");
    fx.app.handle_key_at(
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        Instant::now(),
    );
    assert_eq!(fx.clip.contents(), None);
    let (_, notice) = fx.last_notice().unwrap();
    assert_eq!(notice, text(Lang::En, "ssh_conn.secret_no_copy"));
    assert!(fx.ask().is_some());
}

// ---- S10 ---------------------------------------------------------------------------------

fn every_note() -> Vec<Note> {
    vec![
        Note::Saved,
        Note::Removed,
        Note::Disconnected,
        Note::HostKeyCancelled,
        Note::HostKeyTimeout,
        Note::HostKeyUnknown,
        Note::HostKeyChanged,
        Note::HostKeyDnsMismatch,
        Note::Rejected(Rejected::Password),
        Note::Rejected(Rejected::Key),
        Note::Rejected(Rejected::Passphrase),
        Note::KeyringLocked,
        Note::Mismatch(SecretKind::Password),
        Note::Mismatch(SecretKind::Passphrase),
        Note::LastTabClosed,
        Note::TooManyConnections,
        Note::TooManyTabs,
        Note::NotConnected,
        Note::NotRemoved,
        Note::SecretNotDeleted {
            error: Some("org.freedesktop.Secret.Error.IsLocked".into()),
        },
        Note::SecretNotDeleted { error: None },
    ]
}

#[test]
fn the_notices_read_as_the_spec_says() {
    let c = conn(1);
    let en = |n: Note| ssh_dialogs::note_text(Lang::En, &n, &c).1;
    assert_eq!(
        en(Note::Rejected(Rejected::Password)),
        "web-prod: password rejected by host.example; nothing is tried again until you Retry or Edit"
    );
    assert_eq!(
        en(Note::Rejected(Rejected::Passphrase)),
        "web-prod: the key file's passphrase was wrong (checked on this machine); nothing is tried again until you Retry or Edit"
    );
    assert_eq!(
        en(Note::HostKeyChanged),
        "web-prod: the host key of host.example changed; not connected (Details in its explorer menu)"
    );
    assert_eq!(
        en(Note::HostKeyDnsMismatch),
        "web-prod: the host key of host.example does not match its SSHFP record; not connected. Check DNS (see Details)"
    );
    assert_eq!(
        en(Note::Mismatch(SecretKind::Password)),
        "web-prod: the saved password no longer matches this connection and was deleted; Edit to enter it again"
    );
    assert_eq!(
        en(Note::SecretNotDeleted {
            error: Some("locked".into())
        }),
        "web-prod removed; its saved password could not be deleted from the keyring (locked) and is deleted at the next start"
    );
    assert_eq!(
        en(Note::TooManyConnections),
        "16 connections are open; disconnect one first"
    );
    assert_eq!(en(Note::from(NoticeKind::Removed)), "Removed web-prod");
}

#[test]
fn every_notice_fits_the_notice_rows_at_60_and_80_columns_in_both_languages() {
    let mut c = conn(1);
    // The longest name the store keeps, a long host and a long keyring error.
    c.name = "n".repeat(crate::ssh_conn::store::NAME_MAX);
    c.host = format!("{}.example", "h".repeat(200));
    let long_error = "org.freedesktop.Secret.Error.IsLocked: the collection is locked".repeat(3);
    let mut failed = Vec::new();
    for mut fx in [Fx::new(), Fx::vi()] {
        let lang = fx.app.lang();
        let mut notes = every_note();
        notes.push(Note::SecretNotDeleted {
            error: Some(long_error.clone()),
        });
        for note in notes {
            for cols in [60u16, 80] {
                fx.app.notices.clear();
                ssh_dialogs::notice(&mut fx.app, note.clone(), &c);
                let text = crate::ui::status_bar::notice_text(&fx.app).unwrap();
                assert!(!text.contains('{'), "{lang:?} {note:?}: {text}");
                // Drawn on four rows: the fourth stays empty when the text fits the three
                // notice rows (the bottom line's own wrap and its `(Esc)` hint included).
                let area = ratatui::layout::Rect::new(0, 0, cols, 4);
                let mut buf = ratatui::buffer::Buffer::empty(area);
                crate::ui::status_bar::render_notice(&mut buf, area, &fx.app, &Theme::default());
                let rows: Vec<String> = (0..4)
                    .map(|y| (0..cols).map(|x| buf[(x, y)].symbol()).collect())
                    .collect();
                if !rows[3].trim().is_empty() {
                    failed.push(format!("{lang:?} {cols} {note:?}:\n{}", rows.join("\n")));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

#[test]
fn a_notice_cuts_a_long_name_host_or_error_with_an_ellipsis() {
    let mut c = conn(1);
    c.name = "n".repeat(40);
    c.host = "h".repeat(40);
    let (_, t) = ssh_dialogs::note_text(Lang::En, &Note::HostKeyChanged, &c);
    let cut = |ch: &str| format!("{}…", ch.repeat(23));
    assert_eq!(
        t,
        format!(
            "{}: the host key of {} changed; not connected (Details in its explorer menu)",
            cut("n"),
            cut("h")
        )
    );
    let (_, t) = ssh_dialogs::note_text(
        Lang::En,
        &Note::SecretNotDeleted {
            error: Some("e".repeat(30)),
        },
        &conn(1),
    );
    assert!(t.contains(&format!("({})", cut("e"))), "{t}");
}

#[test]
fn notice_shows_the_text_at_its_level() {
    let mut fx = Fx::new();
    let c = conn(1);
    ssh_dialogs::notice(&mut fx.app, NoticeKind::Saved, &c);
    assert_eq!(
        fx.last_notice(),
        Some((NoticeLevel::Info, "Saved web-prod".to_string()))
    );
    ssh_dialogs::notice(&mut fx.app, Note::KeyringLocked, &c);
    assert_eq!(fx.last_notice().unwrap().0, NoticeLevel::Warning);
}

#[test]
fn names_from_the_store_are_shown_sanitized() {
    let mut fx = Fx::new();
    let mut c = conn(1);
    c.name = "web\u{1b}[2J\u{202e}prod".into();
    host_key(&mut fx, &c, 1);
    let msg = fx.message();
    assert!(
        !msg.contains('\u{1b}') && !msg.contains('\u{202e}'),
        "{msg:?}"
    );
}

fn long_named() -> SavedConnection {
    let mut c = conn(1);
    c.name = "n".repeat(40);
    c
}

#[test]
fn the_cancel_notice_cuts_a_long_name_to_24_cells() {
    let mut fx = Fx::new();
    let c = long_named();
    let t0 = host_key(&mut fx, &c, 2);
    fx.key_at(KeyCode::Esc, t0 + Duration::from_millis(700));
    let (_, notice) = fx.last_notice().unwrap();
    let cut = format!("{}…", "n".repeat(23));
    assert!(notice.starts_with(&format!("{cut}: ")), "{notice}");
    assert!(!notice.contains(&c.name), "{notice}");
}

#[test]
fn the_timeout_notice_cuts_a_long_name_to_24_cells() {
    let mut fx = Fx::new();
    let c = long_named();
    let t0 = host_key(&mut fx, &c, 9);
    fx.app.tick(t0 + Duration::from_secs(121));
    let (_, notice) = fx.last_notice().unwrap();
    let cut = format!("{}…", "n".repeat(23));
    assert!(notice.starts_with(&format!("{cut}: ")), "{notice}");
    assert!(!notice.contains(&c.name), "{notice}");
}

// ---- Snapshots (UI spec S4, S5, S7, S8, S9, S10; AC-4, AC-5, AC-11) ------------------------

impl Fx {
    /// The open dialog drawn at `now` on a `cols`×`rows` screen.
    fn shot(&mut self, cols: u16, rows: u16, now: Instant) -> Terminal<TestBackend> {
        let mut t = Terminal::new(TestBackend::new(cols, rows)).unwrap();
        let lang = self.app.lang();
        let d = self.app.dialog.as_mut().unwrap();
        t.draw(|f| {
            d.widget
                .render_at(f, f.area(), &Theme::default(), lang, now)
        })
        .unwrap();
        t
    }

    fn for_lang(lang: Lang) -> Fx {
        match lang {
            Lang::En => Fx::new(),
            Lang::Vi => Fx::vi(),
        }
    }
}

fn tag(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Vi => "vi",
    }
}

const SIZES: &[(u16, u16)] = &[(80, 24), (160, 48)];
const LANGS: [Lang; 2] = [Lang::En, Lang::Vi];

/// Snapshots the open dialog as `<name>_<lang>_<cols>x<rows>`, drawn after the input guard.
fn snap(fx: &mut Fx, name: &str, sizes: &[(u16, u16)]) {
    let later = Instant::now() + Duration::from_secs(5);
    let lang = tag(fx.app.lang());
    for &(w, h) in sizes {
        let t = fx.shot(w, h, later);
        insta::assert_snapshot!(format!("{name}_{lang}_{w}x{h}"), t.backend());
    }
}

/// S4: the unknown host key dialog, with the fingerprint wrapped by characters on a narrow
/// screen (never cut).
#[test]
fn snapshot_host_key() {
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        host_key(&mut fx, &conn(1), 1);
        snap(&mut fx, "s4_host_key", SIZES);
        snap(&mut fx, "s4_host_key", &[(50, 24)]);
        // While the input guard runs.
        let t = fx.shot(80, 24, Instant::now());
        assert!(t.backend().to_string().contains(&FP[..20]));
    }
}

/// S5: the host key changed dialog (port 22, another port, with and without `ssh said:`).
#[test]
fn snapshot_host_key_changed() {
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        let fail = Fail::HostKeyChanged {
            hint: "ssh-keygen -R host.example".into(),
        };
        let said = "@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@\nWARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!";
        ssh_dialogs::show_details(&mut fx.app, &conn(1), &fail, Some(said));
        snap(&mut fx, "s5_changed", SIZES);
        let mut fx = Fx::for_lang(lang);
        let fail = Fail::HostKeyChanged {
            hint: "ssh-keygen -R '[db.host.example]:2222'".into(),
        };
        ssh_dialogs::show_details(&mut fx.app, &conn(1), &fail, None);
        snap(&mut fx, "s5_changed_port_no_said", &[(80, 24)]);
    }
}

/// S5: every other failure class has its Details dialog.
#[test]
fn snapshot_details_every_class() {
    let fails: Vec<(&str, Fail)> = vec![
        ("offline", Fail::Offline),
        ("rejected_password", Fail::Rejected(Rejected::Password)),
        ("rejected_key", Fail::Rejected(Rejected::Key)),
        ("rejected_passphrase", Fail::Rejected(Rejected::Passphrase)),
        ("host_key_unknown", Fail::HostKeyUnknown),
        ("host_key_check_failed", Fail::HostKeyCheckFailed),
        ("host_key_dns_mismatch", Fail::HostKeyDnsMismatch),
        ("keyring_locked", Fail::KeyringLocked),
        (
            "mismatch_password",
            Fail::SecretMismatch(SecretKind::Password),
        ),
        (
            "mismatch_passphrase",
            Fail::SecretMismatch(SecretKind::Passphrase),
        ),
        ("invalid_entry", Fail::InvalidEntry),
        (
            "ssh_too_old",
            Fail::SshTooOld {
                version: Some("OpenSSH_8.2p1 Ubuntu-4, OpenSSL 1.1.1f".into()),
            },
        ),
        ("ssh_too_old_unknown", Fail::SshTooOld { version: None }),
        ("other_window", Fail::OtherWindow),
        ("needs_input", Fail::NeedsInput { jump: false }),
        ("needs_input_jump", Fail::NeedsInput { jump: true }),
        ("edited", Fail::Edited),
        ("no_secret_password", Fail::NoSecret(SecretKind::Password)),
        (
            "no_secret_passphrase",
            Fail::NoSecret(SecretKind::Passphrase),
        ),
        ("unreachable", Fail::Unreachable),
        ("no_keyring", Fail::NoKeyring),
        (
            "server_not_supported",
            Fail::ServerNotSupported {
                detail: Some("the server runs another system".into()),
            },
        ),
        (
            "helper_failed",
            Fail::HelperFailed {
                detail: Some("the helper did not start".into()),
            },
        ),
    ];
    for lang in LANGS {
        for (name, fail) in &fails {
            let mut fx = Fx::for_lang(lang);
            ssh_dialogs::show_details(&mut fx.app, &conn(1), fail, Some("ssh: connect failed"));
            snap(&mut fx, &format!("s5_details_{name}"), &[(80, 24)]);
        }
    }
}

/// S5: a Details body gives the class's fix, never its title's reason again, and an automatic
/// attempt's unknown host key is not worded as a refusal.
#[test]
fn a_details_body_is_never_its_title_reason_again() {
    let fails = [
        Fail::Offline,
        Fail::Unreachable,
        Fail::Rejected(Rejected::Password),
        Fail::Rejected(Rejected::Key),
        Fail::Rejected(Rejected::Passphrase),
        Fail::HostKeyUnknown,
        Fail::HostKeyCheckFailed,
        Fail::KeyringLocked,
        Fail::SecretMismatch(SecretKind::Password),
        Fail::InvalidEntry,
        Fail::Edited,
        Fail::NoSecret(SecretKind::Passphrase),
        Fail::OtherWindow,
        Fail::ServerNotSupported { detail: None },
        Fail::HelperFailed { detail: None },
    ];
    for lang in LANGS {
        for fail in &fails {
            let mut fx = Fx::for_lang(lang);
            ssh_dialogs::show_details(&mut fx.app, &conn(1), fail, None);
            let Some(DialogWidget::Confirm(d)) = fx.app.dialog.as_ref().map(|d| &d.widget) else {
                panic!("no Details dialog for {fail:?}");
            };
            let reason = d.title.split_once(": ").map(|(_, r)| r).unwrap_or("");
            assert_ne!(d.message.trim(), reason, "{lang:?} {fail:?}");
            assert!(d.message.len() > reason.len() + 20, "{lang:?} {fail:?}");
            assert!(!d.message.contains('{'), "{lang:?} {fail:?}: {}", d.message);
            if matches!(fail, Fail::HostKeyUnknown) {
                assert!(
                    !d.title.contains(fx.app.t("ssh_conn.test_hk_cancelled")),
                    "{}",
                    d.title
                );
            }
        }
    }
}

/// S7: the Remove confirm, not connected (with recovery copies, without a secret) and
/// connected (unsaved file, running program, terminals).
#[test]
fn snapshot_remove() {
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        let facts = RemoveFacts {
            recovery: vec![".env".into()],
            ..RemoveFacts::default()
        };
        ssh_dialogs::ask_remove(&mut fx.app, &conn(1), &facts);
        snap(&mut fx, "s7_remove_copies_listed", SIZES);

        let mut fx = Fx::for_lang(lang);
        ssh_dialogs::ask_remove(&mut fx.app, &conn(1), &RemoveFacts::default());
        snap(&mut fx, "s7_remove_plain", &[(80, 24)]);

        // Copies the entry cannot be matched to: kept, not deleted.
        let mut fx = Fx::for_lang(lang);
        let facts = RemoveFacts {
            unmatched: true,
            ..RemoveFacts::default()
        };
        ssh_dialogs::ask_remove(&mut fx.app, &conn(1), &facts);
        snap(&mut fx, "s7_remove_copies_kept_not_connected_here", SIZES);

        let mut fx = Fx::for_lang(lang);
        let facts = RemoveFacts {
            connected: Some(LeaveFacts {
                unsaved: vec![".env".into()],
                running: vec![">_ web-prod (2)".into()],
                terminals: 2,
            }),
            ..RemoveFacts::default()
        };
        ssh_dialogs::ask_remove(&mut fx.app, &conn(1), &facts);
        snap(&mut fx, "s7_remove_connected", SIZES);

        let mut fx = Fx::for_lang(lang);
        let facts = RemoveFacts {
            shared_with: Some("web-staging".into()),
            ..RemoveFacts::default()
        };
        ssh_dialogs::ask_remove(&mut fx.app, &conn(1), &facts);
        snap(&mut fx, "s7_remove_shared", &[(80, 24)]);
    }
}

/// S8: the Disconnect dialog with an unsaved file and a program, and with programs only.
#[test]
fn snapshot_disconnect() {
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        let facts = LeaveFacts {
            unsaved: vec![".env".into()],
            running: vec![">_ web-prod (2)".into()],
            terminals: 2,
        };
        ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts);
        snap(&mut fx, "s8_disconnect_files", SIZES);

        let mut fx = Fx::for_lang(lang);
        let facts = LeaveFacts {
            unsaved: vec![],
            running: (1..=4)
                .map(|n| format!(">_ a-very-long-name ({n})"))
                .collect(),
            terminals: 4,
        };
        ssh_dialogs::ask_disconnect(&mut fx.app, &conn(1), &facts);
        snap(&mut fx, "s8_disconnect_programs", &[(80, 24)]);
    }
}

/// S9: ask once, in each case, for a password and a passphrase; a typed secret draws 8 bullets
/// whatever its length.
#[test]
fn snapshot_ask_once() {
    for lang in LANGS {
        for (why, name) in [
            (AskWhy::Session, "session"),
            (AskWhy::Run, "run"),
            (AskWhy::Locked, "locked"),
            (AskWhy::KeyringAfterMismatch, "after_mismatch"),
        ] {
            let mut fx = Fx::for_lang(lang);
            ssh_dialogs::ask_secret(&mut fx.app, &conn(1), 1, SecretKind::Password, why);
            snap(&mut fx, &format!("s9_password_{name}"), SIZES);
        }
        let mut k = conn(2);
        k.auth = AuthKind::Key {
            identity: PathBuf::from("/home/user/.ssh/id_example"),
        };
        let mut fx = Fx::for_lang(lang);
        ssh_dialogs::ask_secret(&mut fx.app, &k, 1, SecretKind::Passphrase, AskWhy::Run);
        snap(&mut fx, "s9_passphrase_run", &[(80, 24)]);

        let mut shots = Vec::new();
        let mut cursors = Vec::new();
        for s in ["cn3", "canary-secret-of-forty-chars-0123456789!"] {
            let mut fx = Fx::for_lang(lang);
            ssh_dialogs::ask_secret(&mut fx.app, &conn(1), 1, SecretKind::Password, AskWhy::Run);
            let t0 = Instant::now() + Duration::from_secs(5);
            for c in s.chars() {
                fx.key_at(KeyCode::Char(c), t0);
            }
            let mut t = fx.shot(80, 24, t0);
            cursors.push(t.get_cursor_position().unwrap());
            let text = t.backend().to_string();
            assert!(!text.contains(s), "the typed secret is on screen");
            assert_eq!(text.matches('•').count(), 8, "{text}");
            if s == "cn3" {
                snap(&mut fx, "s9_password_typed", &[(80, 24)]);
            }
            shots.push(text);
        }
        assert_eq!(shots[0], shots[1], "{lang:?}: length-blind");
        assert_eq!(
            cursors[0], cursors[1],
            "{lang:?}: cursor moved with the length"
        );
    }
}

/// S10: every notice, as the bottom notice rows draw it at 80 columns.
#[test]
fn snapshot_notices() {
    let c = conn(1);
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        let mut out = String::new();
        // The notices of the form and the explorer: copy refused, store not read.
        for extra in 0..every_note().len() + 2 {
            fx.app.notices.clear();
            let notes = every_note();
            let n = notes.len();
            if extra < n {
                ssh_dialogs::notice(&mut fx.app, notes.into_iter().nth(extra).unwrap(), &c);
            } else if extra == n {
                let text = fx.app.t("ssh_conn.secret_no_copy").to_string();
                fx.app.info(text);
            } else {
                let text = fx.app.t("ssh_conn.row_store_refused_add").to_string();
                fx.app.warn(text);
            }
            let area = ratatui::layout::Rect::new(0, 0, 80, 3);
            let mut buf = ratatui::buffer::Buffer::empty(area);
            crate::ui::status_bar::render_notice(&mut buf, area, &fx.app, &Theme::default());
            for y in 0..3 {
                let row: String = (0..80).map(|x| buf[(x, y)].symbol()).collect();
                out.push_str(row.trim_end());
                out.push('\n');
            }
            out.push_str("--\n");
        }
        insta::assert_snapshot!(format!("s10_notices_{}_80", tag(lang)), out);
    }
}

/// S10: the quit and reload questions with live connections (one and two).
#[test]
fn snapshot_quit_and_reload_guards() {
    use crate::ssh_conn::model::{ConnState, TermId};
    for lang in LANGS {
        for (n, name) in [(1usize, "one"), (2, "two")] {
            for command in ["app.quit", "ide.reload"] {
                let mut fx = Fx::for_lang(lang);
                let entries: Vec<SavedConnection> = (1..=n as u8).map(conn).collect();
                fx.app.ssh.registry.set_entries(entries);
                for i in 1..=n as u8 {
                    let place = fx.app.places.test_add("web-prod");
                    let v = fx.app.ssh.registry.get_mut(&ConnId([i; 16])).unwrap();
                    v.state = ConnState::Connected { place };
                    v.tabs = (0..2).map(|k| TermId(u64::from(i) * 10 + k)).collect();
                }
                fx.app.run_command(command, crate::commands::CmdArgs::None);
                let which = command.split('.').next_back().unwrap();
                snap(&mut fx, &format!("s10_guard_{which}_{name}"), &[(80, 24)]);
            }
        }
    }
}

/// S5 / S1-k: the Details of a refused saved-connections file, one fixed reason per class,
/// as the bottom notice rows draw it at 80 columns.
#[test]
fn snapshot_store_refused_details() {
    use crate::commands::explorer_ssh::store_refused_text;
    use crate::ssh_conn::store::Refused;
    for lang in LANGS {
        let mut fx = Fx::for_lang(lang);
        let mut out = String::new();
        for why in [
            Refused::Link,
            Refused::NotRegular,
            Refused::OtherOwner,
            Refused::WritableByOthers,
            Refused::TooLarge,
            Refused::TooMany,
            Refused::NotValid,
            Refused::Unreadable,
        ] {
            fx.app.notices.clear();
            let body = store_refused_text(fx.app.lang(), why).1;
            fx.app.warn(body);
            let area = ratatui::layout::Rect::new(0, 0, 80, 4);
            let mut buf = ratatui::buffer::Buffer::empty(area);
            crate::ui::status_bar::render_notice(&mut buf, area, &fx.app, &Theme::default());
            for y in 0..4 {
                let row: String = (0..80).map(|x| buf[(x, y)].symbol()).collect();
                out.push_str(row.trim_end());
                out.push('\n');
            }
            out.push_str("--\n");
        }
        insta::assert_snapshot!(format!("s5_store_refused_details_{}_80", tag(lang)), out);
    }
}

/// The SSHFP-mismatch notice carries a remedy hint (check DNS) in both languages, and still
/// points to Details.
#[test]
fn the_sshfp_notice_carries_a_remedy_hint() {
    for (lang, hint, details) in [
        (Lang::En, "Check DNS", "Details"),
        (Lang::Vi, "kiểm tra DNS", "Chi tiết"),
    ] {
        let text = i18n::t(lang, "ssh_conn.hkd_notice");
        assert!(text.contains(hint) && text.contains(details), "{text}");
        assert!(!text.contains("ssh-keygen"), "{text}");
    }
}
