//! The dialogs and notices of saved SSH connections (UI spec S4, S5, S7, S8, S9, S10).
//!
//! The openers take the saved entry (validated store fields) and what the caller counted; they
//! never run anything. Each answer waits in [`State`] until the connection owner takes it with
//! [`take_answers`]. One SSH dialog per connection is open or waiting at a time: a newer one
//! replaces the older, which answers Cancel. An SSH dialog that arrives while another dialog is
//! open waits and opens from [`super::dialog::tick`] once the screen is free; one that is open
//! when another dialog opens goes back to the waiting queue ([`hold`]). Waiting dialogs age like
//! open ones, and [`withdraw`] closes the dialog of an attempt that ended.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ratatui::text::Span;

use super::dialog::DialogAction;
use crate::app::{App, Dialog, NoticeLevel};
use crate::i18n::{self, Lang};
use crate::ssh_conn::model::{
    AskWhy, AuthKind, ConnId, Fail, NoticeKind, Rejected, SavedConnection, Secret, SecretKind,
};
use crate::ui::dialog::{ConfirmDialog, DialogWidget, Outcome, PromptDialog};
use crate::ui::safe_text::sanitize;

/// Every key and click on the host-key dialog is ignored this long after it opens and after
/// each focus move (S4).
pub const HOST_KEY_GUARD: Duration = Duration::from_millis(500);
/// No answer about a host key in this time counts as Cancel (S4).
pub const HOST_KEY_TIMEOUT: Duration = Duration::from_secs(120);
/// Bytes of ssh's output the Details dialog shows at most (SEC-S2-20).
pub const SSH_SAID_MAX: usize = 512;
/// Open connections per window and terminals per connection (S10 `too_many*` notices).
pub const MAX_OPEN: usize = 16;
/// Cells of a tab name in the running-program line (S8).
const TAB_NAME_CELLS: usize = 16;
/// Tab names listed in the running-program line before `…` (S8).
const TAB_NAMES_SHOWN: usize = 3;

/// The answers waiting for the connection owner and the SSH dialogs waiting for the screen.
#[derive(Debug, Default)]
pub struct State {
    answers: Vec<Answer>,
    waiting: VecDeque<Waiting>,
}

/// An SSH dialog held while another dialog is open.
#[derive(Debug)]
struct Waiting {
    widget: DialogWidget,
    ask: SshAsk,
}

/// What the user answered, for the connection owner (S2-19 hands it to the registry).
#[derive(Debug)]
pub enum Answer {
    /// S4: `accept` true only after [Accept]; Cancel, Esc, the timeout and a refused prompt
    /// give false (askpass exit 1).
    HostKey {
        id: ConnId,
        attempt: u64,
        accept: bool,
    },
    /// S9: the typed secret, or `None` after Esc (nothing stored).
    Secret {
        id: ConnId,
        attempt: u64,
        secret: Option<Secret>,
    },
    /// S8: what to do with the connection's unsaved files before it disconnects.
    Disconnect { id: ConnId, choice: Leave },
    /// S7: remove the entry; `save_all` first saves the unsaved files on the server (a failed
    /// save removes nothing, notice [`Note::NotRemoved`]).
    Remove { id: ConnId, save_all: bool },
}

/// The Disconnect dialog's choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    SaveAll,
    /// The unsaved text goes to the recovery folder.
    Discard,
    /// Nothing unsaved: only running programs end.
    Disconnect,
}

/// The SSH dialog behind an open [`DialogAction::Ssh`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshAsk {
    HostKey {
        id: ConnId,
        attempt: u64,
        name: String,
    },
    Secret {
        id: ConnId,
        attempt: u64,
    },
    /// `command`: the `ssh-keygen -R` text [Copy Command] copies (host key changed only).
    Details {
        id: ConnId,
        command: Option<String>,
    },
    Disconnect {
        id: ConnId,
        unsaved: bool,
    },
    Remove {
        id: ConnId,
        unsaved: bool,
    },
}

impl SshAsk {
    pub fn id(&self) -> ConnId {
        match self {
            SshAsk::HostKey { id, .. }
            | SshAsk::Secret { id, .. }
            | SshAsk::Details { id, .. }
            | SshAsk::Disconnect { id, .. }
            | SshAsk::Remove { id, .. } => *id,
        }
    }

    /// The answer a dialog that goes away unanswered gives (replaced by a newer one).
    fn unanswered(&self) -> Option<Answer> {
        match *self {
            SshAsk::HostKey { id, attempt, .. } => Some(Answer::HostKey {
                id,
                attempt,
                accept: false,
            }),
            SshAsk::Secret { id, attempt } => Some(Answer::Secret {
                id,
                attempt,
                secret: None,
            }),
            _ => None,
        }
    }
}

/// What disconnecting a connection ends, counted by the caller (S8, S7 connected).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeaveFacts {
    /// Names of the connection's unsaved files.
    pub unsaved: Vec<String>,
    /// Saved names of the tabs running a program other than the shell (`>_ web-prod (2)`).
    pub running: Vec<String>,
    /// The connection's open terminals.
    pub terminals: usize,
}

impl LeaveFacts {
    /// Code decides (§U): a dialog only when a file is unsaved or a tab runs a program.
    pub fn needs_dialog(&self) -> bool {
        !self.unsaved.is_empty() || !self.running.is_empty()
    }
}

/// What Remove deletes besides the entry (S7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoveFacts {
    /// `Some` while connected: Remove disconnects first.
    pub connected: Option<LeaveFacts>,
    /// Recovery copies of unsaved server files that are deleted (not connected).
    pub recovery: Vec<String>,
    /// The recovery copies cannot be matched to this server and are kept.
    pub unmatched: bool,
    /// Another open entry on the same server: its helper and recovery copies stay.
    pub shared_with: Option<String>,
}

/// A bottom-line notice of S10 (the row keeps its short form).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    Saved,
    Removed,
    Disconnected,
    HostKeyCancelled,
    HostKeyTimeout,
    HostKeyUnknown,
    HostKeyChanged,
    HostKeyDnsMismatch,
    Rejected(Rejected),
    KeyringLocked,
    Mismatch(SecretKind),
    LastTabClosed,
    TooManyConnections,
    TooManyTabs,
    NotConnected,
    NotRemoved,
    /// The secret could not be deleted; `error` is the keyring's answer when known. The id is
    /// in `pending_delete` and deleted at the next start.
    SecretNotDeleted {
        error: Option<String>,
    },
}

impl From<NoticeKind> for Note {
    fn from(kind: NoticeKind) -> Note {
        match kind {
            NoticeKind::Saved => Note::Saved,
            NoticeKind::Removed => Note::Removed,
            NoticeKind::Disconnected => Note::Disconnected,
            NoticeKind::HostKeyCancelled => Note::HostKeyCancelled,
            NoticeKind::HostKeyTimeout => Note::HostKeyTimeout,
            NoticeKind::TooManyConnections => Note::TooManyConnections,
            NoticeKind::TooManyTabs => Note::TooManyTabs,
            NoticeKind::LastTabClosed => Note::LastTabClosed,
            NoticeKind::NotConnected => Note::NotConnected,
            NoticeKind::SecretNotDeleted => Note::SecretNotDeleted { error: None },
        }
    }
}

/// The answers given since the last call, oldest first.
pub fn take_answers(app: &mut App) -> Vec<Answer> {
    std::mem::take(&mut app.ssh.dialogs.answers)
}

/// True while an SSH dialog of `id` is open or waiting.
pub fn is_asking(app: &App, id: ConnId) -> bool {
    open_ask(app).is_some_and(|a| a.id() == id)
        || app.ssh.dialogs.waiting.iter().any(|w| w.ask.id() == id)
}

fn open_ask(app: &App) -> Option<&SshAsk> {
    match app.dialog.as_ref().map(|d| &d.action) {
        Some(DialogAction::Ssh(ask)) => Some(ask),
        _ => None,
    }
}

fn push(app: &mut App, answer: Answer) {
    app.ssh.dialogs.answers.push(answer);
}

/// Opens `widget` now, or holds it while another dialog is open. An open or waiting dialog of
/// the same connection goes away first (SEC-S2-30) and answers Cancel.
fn show(app: &mut App, widget: DialogWidget, ask: SshAsk) {
    let id = ask.id();
    if open_ask(app).is_some_and(|a| a.id() == id) {
        if let Some(d) = app.dialog.take()
            && let DialogAction::Ssh(old) = d.action
            && let Some(a) = old.unanswered()
        {
            push(app, a);
        }
        app.dirty = true;
    }
    let mut kept = VecDeque::new();
    for w in std::mem::take(&mut app.ssh.dialogs.waiting) {
        if w.ask.id() == id {
            if let Some(a) = w.ask.unanswered() {
                push(app, a);
            }
        } else {
            kept.push_back(w);
        }
    }
    app.ssh.dialogs.waiting = kept;
    if app.dialog.is_some() {
        app.ssh.dialogs.waiting.push_back(Waiting { widget, ask });
    } else {
        app.open_dialog(widget, DialogAction::Ssh(ask));
    }
}

/// Opens the oldest waiting SSH dialog when no dialog is open. A guarded dialog starts on its
/// start button again ([Cancel]) and its guard starts now; its timeout still counts from the ask.
pub fn open_waiting(app: &mut App, now: Instant) {
    if app.dialog.is_some() {
        return;
    }
    let Some(w) = app.ssh.dialogs.waiting.pop_front() else {
        return;
    };
    let widget = match w.widget {
        DialogWidget::Confirm(d) if d.guard.is_some() => {
            let (accept, start) = d.guard.map_or((0, d.selected), |g| (g.accept, g.start()));
            DialogWidget::Confirm(d.starting_on(start).guarded(accept, HOST_KEY_GUARD, now))
        }
        other => other,
    };
    app.open_dialog(widget, DialogAction::Ssh(w.ask));
}

/// Called by `App::open_dialog` before another dialog takes the screen: an open SSH dialog goes
/// to the front of the waiting queue with its answer path and timeout, so it is never lost. An
/// open question about a dropped connection is asked again later.
pub fn hold(app: &mut App) {
    crate::remote::lifecycle::hold_question(app);
    if open_ask(app).is_none() {
        return;
    }
    if let Some(Dialog {
        widget,
        action: DialogAction::Ssh(ask),
    }) = app.dialog.take()
    {
        app.ssh.dialogs.waiting.push_front(Waiting { widget, ask });
    }
}

/// Ages the waiting SSH dialogs like open ones: one whose timeout is due goes away with the
/// timeout's answer ([`timed_out`]: S4 gives Cancel and the `hk_timeout` notice).
pub fn tick_waiting(app: &mut App, now: Instant) {
    let mut due = Vec::new();
    app.ssh.dialogs.waiting.retain_mut(|w| {
        let pending = w.widget.tick(now) == Outcome::Pending;
        if !pending {
            due.push(w.ask.clone());
        }
        pending
    });
    for ask in due {
        timed_out(app, ask);
    }
}

/// Closes the host-key or secret dialog of `attempt` of `id`, open or waiting, without an
/// answer: the attempt ended (ssh exited, its deadline passed, a disconnect), so nothing waits
/// for one. A typed secret goes away with the widget (zeroized on drop). True when one closed.
pub fn withdraw(app: &mut App, id: ConnId, attempt: u64) -> bool {
    let of = |a: &SshAsk| {
        matches!(*a,
            SshAsk::HostKey { id: i, attempt: n, .. } | SshAsk::Secret { id: i, attempt: n }
                if i == id && n == attempt)
    };
    let mut closed = false;
    if open_ask(app).is_some_and(of) {
        app.dialog = None;
        app.dirty = true;
        closed = true;
    }
    let before = app.ssh.dialogs.waiting.len();
    app.ssh.dialogs.waiting.retain(|w| !of(&w.ask));
    closed || app.ssh.dialogs.waiting.len() != before
}

// ---- S4 unknown host key ---------------------------------------------------------------

/// Why no host-key dialog opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyRefused {
    /// An automatic attempt: the row shows `host key unknown · Connect` (SEC-S2-17).
    Automatic,
    /// ssh's prompt did not parse: the attempt fails with `host key check failed`.
    Unparsed,
}

/// `[A-Z0-9-]{1,16}` (`ED25519`, `ECDSA`, `RSA`).
pub fn key_type_ok(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}

/// `SHA256:` + 43 of `[A-Za-z0-9+/]`.
pub fn fingerprint_ok(s: &str) -> bool {
    s.strip_prefix("SHA256:").is_some_and(|h| {
        h.len() == 43
            && h.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
    })
}

/// S4: asks whether to trust the server's key. Name, host and port come from the saved entry;
/// from ssh only the key type and fingerprint, each checked by its strict pattern. Only for a
/// user-started attempt; otherwise, or when they do not parse, no dialog opens and the answer
/// is a refusal (askpass exit 1). Starts on [Cancel], guarded, Cancel after 120 s.
pub fn ask_host_key(
    app: &mut App,
    conn: &SavedConnection,
    attempt: u64,
    key_type: &str,
    fingerprint: &str,
    user_started: bool,
) -> Result<(), HostKeyRefused> {
    let refused = if !user_started {
        Some(HostKeyRefused::Automatic)
    } else if !key_type_ok(key_type) || !fingerprint_ok(fingerprint) {
        Some(HostKeyRefused::Unparsed)
    } else {
        None
    };
    if let Some(why) = refused {
        push(
            app,
            Answer::HostKey {
                id: conn.id,
                attempt,
                accept: false,
            },
        );
        return Err(why);
    }
    let name = sanitize(&conn.name);
    let host = sanitize(&conn.host);
    let a: [(&str, &dyn std::fmt::Display); 3] =
        [("name", &name), ("host", &host), ("port", &conn.port)];
    let message = format!(
        "{}\n\n{key_type} {fingerprint}\n\n{} {}",
        app.tf("ssh_conn.hk_first", &a),
        app.t("ssh_conn.hk_note"),
        app.t("ssh_conn.hk_timeout_note"),
    );
    let now = app.now();
    let mut d = ConfirmDialog::new(
        app.t("ssh_conn.hk_title"),
        message,
        &[app.t("ssh_conn.hk_accept"), app.t("dialog.cancel")],
    )
    .starting_on(1)
    .guarded(0, HOST_KEY_GUARD, now)
    .timing_out(HOST_KEY_TIMEOUT, Outcome::Cancelled, now);
    d.footer = Some(app.t("ssh_conn.hk_keys").to_string());
    show(
        app,
        DialogWidget::Confirm(d),
        SshAsk::HostKey {
            id: conn.id,
            attempt,
            name,
        },
    );
    Ok(())
}

// ---- S5 Details ------------------------------------------------------------------------

/// ssh's output as the one `ssh said:` line (SEC-S2-20): the last ≤ 512 bytes, newlines and
/// tabs as spaces, every other control or direction character made visible. `None` when ssh
/// wrote nothing.
pub fn ssh_said(raw: &str) -> Option<String> {
    let flat: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let clean = sanitize(&flat);
    let mut from = clean.len().saturating_sub(SSH_SAID_MAX);
    while !clean.is_char_boundary(from) {
        from += 1;
    }
    let tail = clean[from..].trim();
    (!tail.is_empty()).then(|| tail.to_string())
}

/// `ssh-keygen -R` text for `host` and `port`: port 22 → `ssh-keygen -R host`, else
/// `ssh-keygen -R '[host]:port'` (quoted for the shell). `None` when `host` fails the form's
/// host rules.
pub fn keygen_command(host: &str, port: u16) -> Option<String> {
    if !(crate::ssh::host_name_ok(host) || crate::ssh::v6_ok(host)) {
        return None;
    }
    Some(if port == 22 && !host.contains(':') {
        format!("ssh-keygen -R {host}")
    } else {
        format!("ssh-keygen -R '[{host}]:{port}'")
    })
}

/// The hint the attempt built (from `ssh -G`), kept only when it is exactly a command
/// [`keygen_command`] makes; anything else gives the saved host and port's command.
fn checked_hint(conn: &SavedConnection, hint: &str) -> String {
    let fallback = || keygen_command(&conn.host, conn.port).unwrap_or_default();
    let Some(arg) = hint.strip_prefix("ssh-keygen -R ") else {
        return fallback();
    };
    let parsed = match arg
        .strip_prefix("'[")
        .and_then(|r| r.strip_suffix('\''))
        .and_then(|r| r.rsplit_once("]:"))
    {
        Some((host, port)) => port.parse::<u16>().ok().map(|p| (host, p)),
        None => Some((arg, 22)),
    };
    match parsed.and_then(|(h, p)| keygen_command(h, p)) {
        Some(cmd) if cmd == hint => cmd,
        _ => fallback(),
    }
}

/// `OpenSSH_[0-9.]+p?[0-9]*` from `ssh -V`.
fn ssh_version(raw: &str) -> Option<String> {
    let start = raw.find("OpenSSH_")?;
    let rest = &raw[start + "OpenSSH_".len()..];
    let num = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    if num == 0 {
        return None;
    }
    let mut end = num;
    if rest[end..].starts_with('p') {
        end += 1;
        end += rest[end..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len() - end);
    }
    Some(format!("OpenSSH_{}", &rest[..end]))
}

fn secret_word(lang: Lang, kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => i18n::t(lang, "ssh_conn.secret_password"),
        SecretKind::Passphrase => i18n::t(lang, "ssh_conn.secret_passphrase"),
    }
}

/// The word of the secret `fail` names (empty for a failure that names none).
fn failed_secret(lang: Lang, fail: &Fail) -> String {
    match fail {
        Fail::SecretMismatch(kind) | Fail::NoSecret(kind) => secret_word(lang, *kind).to_string(),
        _ => String::new(),
    }
}

/// `user@host` or `host` (saved fields).
pub(crate) fn target(conn: &SavedConnection) -> String {
    let host = sanitize(&conn.host);
    match &conn.user {
        Some(u) => format!("{}@{host}", sanitize(u)),
        None => host,
    }
}

/// S5: the Details dialog of `fail`. A changed host key gets the fixed warning, the
/// `ssh-keygen -R` hint (text only, never run) and [Copy Command] [Close]; no accept, replace or
/// continue exists (SEC-S2-18). Other classes get `name: reason`, a fixed body and [Close].
/// `details`: ssh's output of the attempt, shown as one sanitized `ssh said:` line.
pub fn show_details(app: &mut App, conn: &SavedConnection, fail: &Fail, details: Option<&str>) {
    show_details_with(app, conn, fail, details, None);
}

/// [`show_details`] with vr-ide's own detail of the failure (`own`, D-SSH2-29) on its own line
/// after the body, sanitized; it is part of the dialog, so a dialog held behind another one
/// keeps it.
pub fn show_details_with(
    app: &mut App,
    conn: &SavedConnection,
    fail: &Fail,
    details: Option<&str>,
    own: Option<&str>,
) {
    let lang = app.lang();
    let name = sanitize(&conn.name);
    let host = sanitize(&conn.host);
    let (title, body, command) = match fail {
        Fail::HostKeyChanged { hint } => {
            let cmd = checked_hint(conn, hint);
            let body = format!(
                "{}\n\n{}\n  {cmd}",
                app.tf("ssh_conn.hkc_body", &[("host", &host)]),
                app.t("ssh_conn.hkc_fix"),
            );
            (app.t("ssh_conn.hkc_title").to_string(), body, Some(cmd))
        }
        other => {
            // An automatic attempt that met a new key asked nothing, so nothing was refused.
            let reason = if matches!(other, Fail::HostKeyUnknown) {
                app.t("ssh_conn.row_hk_unknown").to_string()
            } else {
                super::ssh_form::fail_text(lang, other)
            };
            let title = app.tf(
                "ssh_conn.details_title",
                &[("name", &name), ("reason", &reason)],
            );
            let h: [(&str, &dyn std::fmt::Display); 4] = [
                ("max", &vr_remote::supervisor::MAX_TRIES),
                ("host", &host),
                ("target", &target(conn)),
                ("secret", &failed_secret(lang, other)),
            ];
            let body = match other {
                Fail::NoKeyring => app.t("ssh_conn.store_none").to_string(),
                Fail::SshTooOld { version } => {
                    let v = version
                        .as_deref()
                        .and_then(ssh_version)
                        .unwrap_or_else(|| app.t("ssh_conn.old_unknown").to_string());
                    app.tf("ssh_conn.old_body", &[("version", &v)])
                }
                Fail::HostKeyDnsMismatch => app.tf("ssh_conn.hk_dns_body", &[("host", &host)]),
                Fail::NeedsInput { jump: true } => app.t("ssh_conn.jump_body").to_string(),
                Fail::NeedsInput { jump: false } => app.tf(
                    "ssh_conn.input_body",
                    &[("host", &host), ("target", &target(conn))],
                ),
                Fail::Edited => app.t("ssh_conn.edited_body").to_string(),
                Fail::NoSecret(_) => app.tf("ssh_conn.no_secret_body", &h),
                Fail::Offline => app.tf("ssh_conn.b_offline", &h),
                Fail::Unreachable => app.tf("ssh_conn.b_unreachable", &h),
                Fail::Rejected(Rejected::Password) => app.tf("ssh_conn.b_password", &h),
                Fail::Rejected(Rejected::Key) => app.tf("ssh_conn.b_key", &h),
                Fail::Rejected(Rejected::Passphrase) => app.tf("ssh_conn.b_passphrase", &h),
                Fail::HostKeyUnknown => app.tf("ssh_conn.b_hk_unknown", &h),
                Fail::HostKeyCheckFailed => app.tf("ssh_conn.b_hk_check", &h),
                Fail::KeyringLocked => app.tf("ssh_conn.b_locked", &h),
                Fail::SecretMismatch(_) => app.tf("ssh_conn.b_mismatch", &h),
                Fail::InvalidEntry => app.tf("ssh_conn.b_invalid", &h),
                Fail::OtherWindow => app.tf("ssh_conn.b_other_window", &h),
                Fail::HelperFailed { .. } => app.tf("ssh_conn.b_helper", &h),
                Fail::ServerNotSupported { .. } => app.tf("ssh_conn.b_unsupported", &h),
                Fail::HostKeyChanged { .. } => reason,
            };
            (title, body, None)
        }
    };
    let buttons: Vec<&str> = if command.is_some() {
        vec![app.t("ssh_conn.hkc_copy"), app.t("ssh_conn.close")]
    } else {
        vec![app.t("ssh_conn.close")]
    };
    let said = details
        .and_then(ssh_said)
        .map(|s| app.tf("ssh_conn.ssh_said", &[("text", &s)]));
    let body = match own.map(sanitize).filter(|t| !t.trim().is_empty()) {
        Some(own) => format!("{body}\n{own}"),
        None => body,
    };
    // A blank row before the dim `ssh said:` line (S5).
    let body = if said.is_some() {
        format!("{body}\n")
    } else {
        body
    };
    let mut d = ConfirmDialog::new(title, body, &buttons).starting_on(buttons.len() - 1);
    d.note = said;
    d.note_dim = true;
    show(
        app,
        DialogWidget::Confirm(d),
        SshAsk::Details {
            id: conn.id,
            command,
        },
    );
}

// ---- S8 Disconnect / S7 Remove ---------------------------------------------------------

/// A tab name of at most 16 cells: a longer one is cut with `…` and keeps its trailing ` (n)`
/// marker, so tabs of one name stay apart. Its spaces are non-breaking: the `>_` marker never
/// wraps away from the name.
fn cut_name(name: &str) -> String {
    let clean = sanitize(name);
    let w = |s: &str| Span::raw(s.to_string()).width();
    let out = if w(&clean) <= TAB_NAME_CELLS {
        clean
    } else {
        let (base, suffix) = match clean.rfind(" (") {
            Some(i)
                if clean.ends_with(')')
                    && clean[i + 2..clean.len() - 1]
                        .chars()
                        .all(|c| c.is_ascii_digit()) =>
            {
                clean.split_at(i)
            }
            _ => (clean.as_str(), ""),
        };
        let room = TAB_NAME_CELLS.saturating_sub(w(suffix) + 1);
        let mut head = String::new();
        let mut used = 0;
        for c in base.chars() {
            let cw = w(&c.to_string());
            if used + cw > room {
                break;
            }
            used += cw;
            head.push(c);
        }
        format!("{head}…{suffix}")
    };
    out.replace(' ', "\u{a0}")
}

/// The `- …` lines of what disconnecting ends (S8).
fn leave_lines(app: &App, f: &LeaveFacts) -> Vec<String> {
    let mut lines = Vec::new();
    let n = f.unsaved.len();
    if n > 0 {
        let files: Vec<String> = f.unsaved.iter().map(|s| sanitize(s)).collect();
        let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &n), ("files", &files.join(", "))];
        lines.push(i18n::pick(
            n,
            app.tf("ssh_conn.d_unsaved_one", &a),
            app.tf("ssh_conn.d_unsaved_many", &a),
        ));
    }
    if !f.running.is_empty() {
        let mut tabs: Vec<String> = f
            .running
            .iter()
            .take(TAB_NAMES_SHOWN)
            .map(|t| cut_name(t))
            .collect();
        if f.running.len() > TAB_NAMES_SHOWN {
            tabs.push("…".to_string());
        }
        let a: [(&str, &dyn std::fmt::Display); 1] = [("tabs", &tabs.join(", "))];
        lines.push(i18n::pick(
            f.running.len(),
            app.tf("ssh_conn.d_running_one", &a),
            app.tf("ssh_conn.d_running_many", &a),
        ));
    }
    if f.terminals > 0 {
        let a: [(&str, &dyn std::fmt::Display); 1] = [("n", &f.terminals)];
        lines.push(i18n::pick(
            f.terminals,
            app.tf("ssh_conn.d_terms_one", &a),
            app.tf("ssh_conn.d_terms_many", &a),
        ));
    }
    lines
}

/// S8: asks before a disconnect that would end unsaved files or running programs. `true`:
/// nothing to ask, the caller disconnects at once. Unsaved files → [Save All] [Discard]
/// [Cancel], else [Disconnect] [Cancel]; starts on [Cancel].
pub fn ask_disconnect(app: &mut App, conn: &SavedConnection, facts: &LeaveFacts) -> bool {
    if !facts.needs_dialog() {
        return true;
    }
    let d = disconnect_dialog(app, &conn.name, facts);
    show(
        app,
        DialogWidget::Confirm(d),
        SshAsk::Disconnect {
            id: conn.id,
            unsaved: !facts.unsaved.is_empty(),
        },
    );
    false
}

/// The S8 dialog about disconnecting `name` (shown sanitized): with unsaved files buttons
/// 0 Save All, 1 Discard, 2 Cancel, else 0 Disconnect, 1 Cancel; starts on Cancel.
pub fn disconnect_dialog(app: &App, name: &str, facts: &LeaveFacts) -> ConfirmDialog {
    let name = sanitize(name);
    let mut lines = vec![app.tf("ssh_conn.d_ask", &[("name", &name)])];
    lines.extend(leave_lines(app, facts));
    let buttons: Vec<&str> = if facts.unsaved.is_empty() {
        vec![app.t("rleave.disconnect"), app.t("dialog.cancel")]
    } else {
        lines.push(app.t("ssh_conn.d_discard_note").to_string());
        vec![
            app.t("ssh_conn.btn_save_all"),
            app.t("ssh_conn.btn_discard"),
            app.t("dialog.cancel"),
        ]
    };
    ConfirmDialog::new(
        app.tf("ssh_conn.d_title", &[("name", &name)]),
        lines.join("\n"),
        &buttons,
    )
    .starting_on(buttons.len() - 1)
}

/// S7: confirms Remove, naming what it deletes and, while connected, what the disconnect ends.
/// Unsaved files → [Save All] [Cancel] (no Discard: Remove also deletes the recovery copies),
/// else [Remove] [Cancel]; starts on [Cancel].
pub fn ask_remove(app: &mut App, conn: &SavedConnection, facts: &RemoveFacts) {
    let name = sanitize(&conn.name);
    let mut lines = Vec::new();
    let kind = if conn.has_passphrase {
        Some(SecretKind::Passphrase)
    } else if conn.has_password {
        Some(SecretKind::Password)
    } else {
        None
    };
    lines.push(match kind {
        Some(k) => app.tf(
            "ssh_conn.rm_ask",
            &[("secret", &secret_word(app.lang(), k))],
        ),
        None => app.t("ssh_conn.rm_ask_plain").to_string(),
    });
    let shared = facts.shared_with.as_deref().map(sanitize);
    if let Some(leave) = &facts.connected {
        let ends = leave_lines(app, leave);
        if !ends.is_empty() {
            lines.push(app.t("ssh_conn.rm_connected").to_string());
            lines.extend(ends);
        }
    }
    match (&shared, facts.connected.is_some()) {
        (Some(other), _) => lines.push(app.tf("ssh_conn.rm_shared", &[("other", other)])),
        (None, true) => lines.push(app.t("ssh_conn.rm_helper").to_string()),
        (None, false) => lines.push(app.t("ssh_conn.rm_helper_stays").to_string()),
    }
    if facts.connected.is_none() && shared.is_none() {
        let n = facts.recovery.len();
        if n > 0 {
            let files: Vec<String> = facts.recovery.iter().map(|s| sanitize(s)).collect();
            let a: [(&str, &dyn std::fmt::Display); 2] = [("n", &n), ("files", &files.join(", "))];
            lines.push(i18n::pick(
                n,
                app.tf("ssh_conn.rm_recovery_one", &a),
                app.tf("ssh_conn.rm_recovery_many", &a),
            ));
        }
        if facts.unmatched {
            lines.push(app.tf("ssh_conn.rm_unmatched", &[("name", &name)]));
        }
    }
    lines.push(app.t("ssh_conn.rm_ssh").to_string());
    let unsaved = facts
        .connected
        .as_ref()
        .is_some_and(|l| !l.unsaved.is_empty());
    let buttons: Vec<&str> = if unsaved {
        lines.push(app.t("ssh_conn.rm_save_note").to_string());
        vec![app.t("ssh_conn.btn_save_all"), app.t("dialog.cancel")]
    } else {
        vec![app.t("ssh_conn.rm_button"), app.t("dialog.cancel")]
    };
    let d = ConfirmDialog::new(
        app.tf("ssh_conn.rm_title", &[("name", &name)]),
        lines.join("\n"),
        &buttons,
    )
    .starting_on(buttons.len() - 1);
    show(
        app,
        DialogWidget::Confirm(d),
        SshAsk::Remove {
            id: conn.id,
            unsaved,
        },
    );
}

// ---- S9 ask once -----------------------------------------------------------------------

/// S9: asks for the password or passphrase once, for a user-started attempt only (an
/// automatic one never asks: the caller stops at `keyring locked` / `auth failed`). The field
/// follows the secret field rules; the value goes to [`Answer::Secret`] by move.
pub fn ask_secret(
    app: &mut App,
    conn: &SavedConnection,
    attempt: u64,
    kind: SecretKind,
    why: AskWhy,
) {
    let lang = app.lang();
    let name = sanitize(&conn.name);
    let (title, first) = match (kind, &conn.auth) {
        (SecretKind::Passphrase, AuthKind::Key { identity }) => (
            app.tf("ssh_conn.ask_title_passphrase", &[("name", &name)]),
            app.tf(
                "ssh_conn.ask_for_passphrase",
                &[("key", &sanitize(&identity.display().to_string()))],
            ),
        ),
        (SecretKind::Passphrase, _) => (
            app.tf("ssh_conn.ask_title_passphrase", &[("name", &name)]),
            app.tf("ssh_conn.ask_for_passphrase", &[("key", &name)]),
        ),
        (SecretKind::Password, _) => (
            app.tf("ssh_conn.ask_title", &[("name", &name)]),
            app.tf("ssh_conn.ask_for", &[("target", &target(conn))]),
        ),
    };
    let second = match why {
        AskWhy::Session => app.t("ssh_conn.ask_kept_session").to_string(),
        AskWhy::Run => app.t("ssh_conn.ask_kept_run").to_string(),
        AskWhy::Locked => app.tf(
            "ssh_conn.ask_locked",
            &[("secret", &secret_word(lang, kind))],
        ),
        AskWhy::KeyringAfterMismatch => app.t("ssh_conn.ask_kept_keyring").to_string(),
    };
    let d = PromptDialog::secret(title, format!("{first}\n{second}"));
    show(
        app,
        DialogWidget::Prompt(d),
        SshAsk::Secret {
            id: conn.id,
            attempt,
        },
    );
}

// ---- answers ---------------------------------------------------------------------------

/// A dialog's answer (from [`super::dialog::answer`]).
pub fn answer(app: &mut App, mut widget: DialogWidget, ask: SshAsk, outcome: Outcome) {
    match (ask, outcome) {
        (_, Outcome::Pending) => {}
        (SshAsk::HostKey { id, attempt, name }, o) => {
            let accept = o == Outcome::Chosen(0);
            push(
                app,
                Answer::HostKey {
                    id,
                    attempt,
                    accept,
                },
            );
            if !accept {
                app.warn(app.tf(
                    "ssh_conn.hk_cancelled",
                    &[("name", &keep_start(&name, NOTICE_NAME_CELLS))],
                ));
            }
        }
        (SshAsk::Secret { id, attempt }, Outcome::SubmittedSecret) => {
            let secret = match &mut widget {
                DialogWidget::Prompt(p) => p.take_secret(),
                DialogWidget::Confirm(_) => None,
            };
            match secret {
                Some(s) if !s.is_empty() => push(
                    app,
                    Answer::Secret {
                        id,
                        attempt,
                        secret: Some(s),
                    },
                ),
                // Enter on an empty field asks again.
                _ => app.open_dialog(widget, DialogAction::Ssh(SshAsk::Secret { id, attempt })),
            }
        }
        (SshAsk::Secret { id, attempt }, _) => push(
            app,
            Answer::Secret {
                id,
                attempt,
                secret: None,
            },
        ),
        (
            SshAsk::Details {
                id,
                command: Some(cmd),
            },
            Outcome::Chosen(0),
        ) => {
            if let Err(e) = app.clipboard.set(&cmd) {
                let kind = app.clipboard.kind();
                app.warn(format!("{kind}: {e}"));
            }
            // The dialog stays: the user may still read it.
            app.open_dialog(
                widget,
                DialogAction::Ssh(SshAsk::Details {
                    id,
                    command: Some(cmd),
                }),
            );
        }
        (SshAsk::Disconnect { id, unsaved }, Outcome::Chosen(b)) => {
            let choice = match (unsaved, b) {
                (true, 0) => Some(Leave::SaveAll),
                (true, 1) => Some(Leave::Discard),
                (false, 0) => Some(Leave::Disconnect),
                _ => None,
            };
            if let Some(choice) = choice {
                push(app, Answer::Disconnect { id, choice });
            }
        }
        (SshAsk::Remove { id, unsaved }, Outcome::Chosen(0)) => {
            push(
                app,
                Answer::Remove {
                    id,
                    save_all: unsaved,
                },
            );
        }
        _ => {}
    }
}

/// The host-key dialog closed by its timeout: Cancel and the `hk_timeout` notice.
pub fn timed_out(app: &mut App, ask: SshAsk) {
    if let SshAsk::HostKey { id, attempt, name } = ask {
        push(
            app,
            Answer::HostKey {
                id,
                attempt,
                accept: false,
            },
        );
        app.warn(app.tf(
            "ssh_conn.hk_timeout",
            &[("name", &keep_start(&name, NOTICE_NAME_CELLS))],
        ));
    } else if let Some(a) = ask.unanswered() {
        push(app, a);
    }
}

// ---- S10 notices -----------------------------------------------------------------------

/// Cells of a name, a host and a keyring error in a notice: with them the longest notice fits
/// the three notice rows at 60 columns in every language (S10).
const NOTICE_NAME_CELLS: usize = 24;
const NOTICE_HOST_CELLS: usize = 24;
const NOTICE_ERROR_CELLS: usize = 24;

/// The start of `text` within `cells` cells; a cut ends in `…`.
fn keep_start(text: &str, cells: usize) -> String {
    if Span::raw(text).width() <= cells {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in text.chars() {
        let w = Span::raw(c.to_string()).width();
        if used + w > cells {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push('…');
    out
}

/// The level and full text of a notice about `conn`; the name, host and error are cut to fit
/// the notice rows.
pub fn note_text(lang: Lang, note: &Note, conn: &SavedConnection) -> (NoticeLevel, String) {
    let name = keep_start(&sanitize(&conn.name), NOTICE_NAME_CELLS);
    let host = keep_start(&sanitize(&conn.host), NOTICE_HOST_CELLS);
    let n: [(&str, &dyn std::fmt::Display); 1] = [("name", &name)];
    let nh: [(&str, &dyn std::fmt::Display); 2] = [("name", &name), ("host", &host)];
    let secret_kind = if conn.has_passphrase {
        SecretKind::Passphrase
    } else {
        SecretKind::Password
    };
    match note {
        Note::Saved => (NoticeLevel::Info, i18n::tf(lang, "ssh_conn.saved", &n)),
        Note::Removed => (NoticeLevel::Info, i18n::tf(lang, "ssh_conn.rm_done", &n)),
        Note::Disconnected => (
            NoticeLevel::Info,
            i18n::tf(lang, "ssh_conn.disconnected", &n),
        ),
        Note::LastTabClosed => (
            NoticeLevel::Info,
            i18n::tf(lang, "ssh_conn.last_tab_closed", &n),
        ),
        Note::HostKeyCancelled => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.hk_cancelled", &n),
        ),
        Note::HostKeyTimeout => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.hk_timeout", &n),
        ),
        Note::HostKeyUnknown => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.hk_unknown_notice", &n),
        ),
        Note::HostKeyChanged => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.hkc_notice", &nh),
        ),
        Note::HostKeyDnsMismatch => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.hkd_notice", &nh),
        ),
        Note::Rejected(r) => {
            let reason = super::ssh_form::fail_text(lang, &Fail::Rejected(*r));
            let a: [(&str, &dyn std::fmt::Display); 3] =
                [("name", &name), ("host", &host), ("reason", &reason)];
            let text = if matches!(r, Rejected::Passphrase) {
                i18n::tf(lang, "ssh_conn.auth_notice_passphrase", &a)
            } else {
                i18n::tf(lang, "ssh_conn.auth_notice", &a)
            };
            (NoticeLevel::Warning, text)
        }
        Note::KeyringLocked => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.locked_notice", &n),
        ),
        Note::Mismatch(kind) => {
            let a: [(&str, &dyn std::fmt::Display); 2] =
                [("name", &name), ("secret", &secret_word(lang, *kind))];
            (
                NoticeLevel::Warning,
                i18n::tf(lang, "ssh_conn.mismatch_notice", &a),
            )
        }
        Note::TooManyConnections => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.too_many", &[("max", &MAX_OPEN)]),
        ),
        Note::TooManyTabs => (
            NoticeLevel::Warning,
            i18n::tf(
                lang,
                "ssh_conn.too_many_tabs",
                &[("name", &name), ("max", &super::terminal::MAX_SSH_TABS)],
            ),
        ),
        Note::NotConnected => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.nt_not_connected", &n),
        ),
        Note::NotRemoved => (
            NoticeLevel::Warning,
            i18n::tf(lang, "ssh_conn.rm_not_saved", &n),
        ),
        Note::SecretNotDeleted { error } => {
            let secret = secret_word(lang, secret_kind);
            let text = match error {
                Some(e) => {
                    let e = keep_start(&sanitize(e), NOTICE_ERROR_CELLS);
                    let a: [(&str, &dyn std::fmt::Display); 3] =
                        [("name", &name), ("secret", &secret), ("error", &e)];
                    i18n::tf(lang, "ssh_conn.rm_secret_failed", &a)
                }
                None => {
                    let a: [(&str, &dyn std::fmt::Display); 2] =
                        [("name", &name), ("secret", &secret)];
                    i18n::tf(lang, "ssh_conn.rm_secret_failed_plain", &a)
                }
            };
            (NoticeLevel::Warning, text)
        }
    }
}

/// Shows an S10 notice about `conn` on the bottom line (UI seam `ssh_ui::notice`).
pub fn notice(app: &mut App, note: impl Into<Note>, conn: &SavedConnection) {
    let (level, text) = note_text(app.lang(), &note.into(), conn);
    app.notify(level, text);
}
