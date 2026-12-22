//! The explorer's SSH section: what the rows of saved connections are, which action each state
//! offers (click, Enter-highlight, menu item 1) and the status line text in its long, mid and
//! short forms. Pure functions of the model types: the registry's states reach the explorer as
//! an [`SshView`] set by the owner, and the actions leave as [`SshRequest`]s the owner drains.
//! Code decides every action (USER-13); nothing here connects.

use vr_core::place::PlaceId;

use crate::i18n::{self, Lang};
use crate::ssh_conn::model::{Busy, ConnId, ConnState, Fail, Rejected, SecretKind, SshAction};
use crate::ssh_conn::store::Refused;

/// The kind of a section row of the explorer: the WORKSPACES section's header and add row and
/// the SSH section's rows (no selection, no file command, their own Enter, click and menu).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshRowKind {
    /// The WORKSPACES header (its `+` adds a workspace folder).
    WorkspacesHeader,
    /// The WORKSPACES add row, shown while the window has no folder.
    WorkspacesAdd,
    Header,
    AddRow,
    StoreError,
    Connection(ConnId),
    Status(ConnId),
    FolderError,
}

/// One saved connection as its row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshConn {
    pub id: ConnId,
    pub name: String,
    pub user: Option<String>,
    pub host: String,
    pub state: ConnState,
    /// The place of a connected (or reconnecting) connection: its tree is listed under the row.
    pub place: Option<PlaceId>,
}

impl SshConn {
    /// `user@host`, or the host alone.
    pub fn target(&self) -> String {
        match &self.user {
            Some(u) => format!("{u}@{}", self.host),
            None => self.host.clone(),
        }
    }
}

/// What the explorer's SSH section shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshView {
    /// Why the store file was refused (SEC-S2-1): an error row, no connections, Add is off.
    pub store_refused: Option<Refused>,
    pub conns: Vec<SshConn>,
}

/// What a row asks of its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshRequest {
    Add,
    StoreDetails(Refused),
    Do(SshAction, ConnId),
}

/// The actions a state offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Left click on the row; `None`: nothing (busy) or, when connected, expand / collapse.
    pub click: Option<SshAction>,
    /// The menu item Enter highlights.
    pub enter: SshAction,
    /// Menu item 1.
    pub first: SshAction,
    pub first_enabled: bool,
    /// The Details item is shown (error states).
    pub details: bool,
}

pub fn plan(state: &ConnState) -> Plan {
    use SshAction::*;
    let p = |click, enter, first, details| Plan {
        click,
        enter,
        first,
        first_enabled: true,
        details,
    };
    match state {
        ConnState::Idle => p(Some(Connect), Connect, Connect, false),
        ConnState::Busy(_) => p(None, Stop, Stop, false),
        ConnState::Connected { .. } => p(None, NewTerminal, Disconnect, false),
        ConnState::Failed { fail, .. } => match fail {
            Fail::Offline | Fail::KeyringLocked | Fail::OtherWindow | Fail::Unreachable => {
                p(Some(Retry), Retry, Retry, true)
            }
            Fail::Rejected(_) => p(Some(Edit), Edit, Retry, true),
            Fail::HostKeyUnknown | Fail::Edited | Fail::NoSecret(_) => {
                p(Some(Connect), Connect, Connect, true)
            }
            Fail::HostKeyChanged { .. }
            | Fail::HostKeyDnsMismatch
            | Fail::SshTooOld { .. }
            | Fail::NeedsInput { .. } => p(Some(Details), Details, Connect, true),
            Fail::SecretMismatch(_) => p(Some(Edit), Edit, Connect, true),
            Fail::InvalidEntry => Plan {
                first_enabled: false,
                ..p(Some(Edit), Edit, Connect, true)
            },
            Fail::HostKeyCheckFailed
            | Fail::NoKeyring
            | Fail::ServerNotSupported { .. }
            | Fail::HelperFailed { .. } => p(Some(Details), Details, Retry, true),
        },
    }
}

/// One drawn piece of a status line: text and the action a click on it runs.
pub type Piece = (String, Option<SshAction>);

fn act(lang: Lang, a: SshAction) -> Piece {
    let word = match a {
        SshAction::Retry => i18n::t(lang, "ssh_conn.act_retry"),
        SshAction::Edit => i18n::t(lang, "ssh_conn.act_edit"),
        SshAction::Details => i18n::t(lang, "ssh_conn.act_details"),
        _ => i18n::t(lang, "ssh_conn.act_connect"),
    };
    (word.to_string(), Some(a))
}

fn text(s: &str) -> Piece {
    (s.to_string(), None)
}

fn with(lang: Lang, word: &str, acts: &[SshAction]) -> Vec<Piece> {
    let mut v = vec![text(word)];
    v.extend(acts.iter().map(|a| act(lang, *a)));
    v
}

fn only(word: &str) -> Vec<Piece> {
    vec![text(word)]
}

/// The status line candidates of a state, longest first; the first that fits is drawn. Empty
/// for the states without a line (not connected, connected).
pub fn status_forms(lang: Lang, state: &ConnState) -> Vec<Vec<Piece>> {
    use SshAction::*;
    match state {
        ConnState::Idle | ConnState::Connected { .. } => Vec::new(),
        ConnState::Busy(b) => match b {
            Busy::Connecting => vec![only(i18n::t(lang, "ssh_conn.row_connecting"))],
            Busy::HostKey => vec![
                only(i18n::t(lang, "ssh_conn.row_host_key")),
                only(i18n::t(lang, "ssh_conn.row_host_key_short")),
            ],
            Busy::Keyring => vec![
                only(i18n::t(lang, "ssh_conn.row_keyring")),
                only(i18n::t(lang, "ssh_conn.row_keyring_short")),
            ],
            Busy::Copying { percent } => {
                let args: [(&str, &dyn std::fmt::Display); 1] = [("pct", percent)];
                vec![
                    only(&i18n::tf(lang, "ssh_conn.row_copying", &args)),
                    only(&i18n::tf(lang, "ssh_conn.row_copying_short", &args)),
                ]
            }
            Busy::StartingHelper => vec![
                only(i18n::t(lang, "ssh_conn.row_starting")),
                only(i18n::t(lang, "ssh_conn.row_starting_short")),
            ],
            Busy::Reconnecting { n } => {
                let args: [(&str, &dyn std::fmt::Display); 2] =
                    [("n", n), ("max", &vr_remote::supervisor::MAX_TRIES)];
                vec![
                    only(&i18n::tf(lang, "ssh_conn.row_reconnecting", &args)),
                    only(&i18n::tf(lang, "ssh_conn.row_reconnecting_short", &args)),
                ]
            }
        },
        ConnState::Failed { fail, .. } => match fail {
            Fail::Offline => {
                let w = i18n::t(lang, "ssh_conn.row_offline");
                vec![with(lang, w, &[Retry]), only(w)]
            }
            Fail::Rejected(r) => {
                let word = match r {
                    Rejected::Password => i18n::t(lang, "ssh_conn.row_password_rejected"),
                    Rejected::Key => i18n::t(lang, "ssh_conn.row_key_rejected"),
                    Rejected::Passphrase => i18n::t(lang, "ssh_conn.row_passphrase_wrong"),
                };
                vec![
                    with(lang, word, &[Edit, Retry]),
                    with(lang, word, &[Edit]),
                    only(i18n::t(lang, "ssh_conn.row_auth_failed")),
                ]
            }
            Fail::HostKeyUnknown => {
                let w = i18n::t(lang, "ssh_conn.row_hk_unknown");
                vec![with(lang, w, &[Connect]), only(w)]
            }
            Fail::HostKeyChanged { .. } => vec![
                with(
                    lang,
                    i18n::t(lang, "ssh_conn.row_host_key_changed"),
                    &[Details],
                ),
                only(i18n::t(lang, "ssh_conn.row_host_key_changed_short")),
            ],
            Fail::HostKeyDnsMismatch => {
                let w = i18n::t(lang, "ssh_conn.row_hk_dns_mismatch");
                detail_class(lang, w, w)
            }
            Fail::KeyringLocked => {
                let w = i18n::t(lang, "ssh_conn.row_keyring_locked");
                vec![with(lang, w, &[Retry]), only(w)]
            }
            Fail::SecretMismatch(kind) => {
                let secret = row_secret(lang, *kind);
                let long = i18n::tf(lang, "ssh_conn.row_mismatch", &[("secret", &secret)]);
                let short = i18n::t(lang, "ssh_conn.row_mismatch_short");
                vec![
                    with(lang, &long, &[Edit]),
                    with(lang, short, &[Edit]),
                    only(short),
                ]
            }
            Fail::InvalidEntry => {
                let w = i18n::t(lang, "ssh_conn.row_invalid");
                vec![with(lang, w, &[Edit]), only(w)]
            }
            Fail::SshTooOld { .. } => vec![
                with(lang, i18n::t(lang, "ssh_conn.row_ssh_old"), &[Details]),
                only(i18n::t(lang, "ssh_conn.row_ssh_old_short")),
            ],
            Fail::OtherWindow => vec![
                with(lang, i18n::t(lang, "ssh_conn.row_other_window"), &[Retry]),
                with(
                    lang,
                    i18n::t(lang, "ssh_conn.row_other_window_mid"),
                    &[Retry],
                ),
                only(i18n::t(lang, "ssh_conn.row_other_window_short")),
            ],
            Fail::NeedsInput { .. } => vec![
                with(lang, i18n::t(lang, "ssh_conn.row_needs_input"), &[Details]),
                with(
                    lang,
                    i18n::t(lang, "ssh_conn.row_needs_input_short"),
                    &[Details],
                ),
                only(i18n::t(lang, "ssh_conn.row_needs_input_short")),
            ],
            Fail::Edited => {
                let short = i18n::t(lang, "ssh_conn.row_edited_short");
                vec![
                    with(lang, i18n::t(lang, "ssh_conn.row_edited"), &[Connect]),
                    with(lang, short, &[Connect]),
                    only(short),
                ]
            }
            Fail::NoSecret(kind) => {
                let secret = row_secret(lang, *kind);
                let long = i18n::tf(lang, "ssh_conn.row_no_secret", &[("secret", &secret)]);
                let short = i18n::tf(lang, "ssh_conn.row_no_secret_short", &[("secret", &secret)]);
                vec![
                    with(lang, &long, &[Connect]),
                    with(lang, &short, &[Connect]),
                    only(&short),
                ]
            }
            Fail::Unreachable => vec![
                with(lang, i18n::t(lang, "ssh_conn.row_unreachable"), &[Retry]),
                only(i18n::t(lang, "ssh_conn.row_unreachable_short")),
            ],
            Fail::HostKeyCheckFailed => {
                let short = i18n::t(lang, "ssh_conn.row_hk_check_failed_short");
                vec![
                    with(
                        lang,
                        i18n::t(lang, "ssh_conn.row_hk_check_failed"),
                        &[Details],
                    ),
                    with(lang, short, &[Details]),
                    only(short),
                ]
            }
            Fail::NoKeyring => {
                let w = i18n::t(lang, "ssh_conn.row_no_keyring");
                detail_class(lang, w, w)
            }
            Fail::ServerNotSupported { .. } => detail_class(
                lang,
                i18n::t(lang, "ssh_conn.st_unsupported"),
                i18n::t(lang, "ssh_conn.row_unsupported"),
            ),
            Fail::HelperFailed { .. } => detail_class(
                lang,
                i18n::t(lang, "ssh_conn.st_helper_failed"),
                i18n::t(lang, "ssh_conn.row_helper_failed"),
            ),
        },
    }
}

fn row_secret(lang: Lang, kind: SecretKind) -> &'static str {
    match kind {
        SecretKind::Password => i18n::t(lang, "ssh_conn.row_secret_password"),
        SecretKind::Passphrase => i18n::t(lang, "ssh_conn.row_secret_passphrase"),
    }
}

/// The forms of a class whose only action is Details: the long text, the short text with the
/// action, the short text alone.
fn detail_class(lang: Lang, long: &str, short: &str) -> Vec<Vec<Piece>> {
    let mut forms = vec![with(lang, long, &[SshAction::Details])];
    if short != long {
        forms.push(with(lang, short, &[SshAction::Details]));
    }
    forms.push(only(short));
    forms
}

/// The separator between the pieces of a status line.
pub const SEP: &str = " · ";

/// A status line as drawn: its text and the cell range (from the line's start) of each
/// clickable word.
pub type Drawn = (String, Vec<(usize, usize, SshAction)>);

/// The first form whose width (after `indent` cells) fits `room`; when none fits, the last
/// (shortest) form without clickable words, which the caller cuts with `fit`.
pub fn pick_status(forms: &[Vec<Piece>], indent: usize, room: usize) -> Option<Drawn> {
    use ratatui::text::Span;
    let width = |s: &str| Span::raw(s).width();
    let build = |pieces: &[Piece]| {
        let mut out = " ".repeat(indent);
        let mut words = Vec::new();
        let mut col = indent;
        for (i, (t, a)) in pieces.iter().enumerate() {
            if i > 0 {
                out.push_str(SEP);
                col += width(SEP);
            }
            if let Some(a) = a {
                words.push((col, col + width(t), *a));
            }
            out.push_str(t);
            col += width(t);
        }
        (out, words, col)
    };
    for f in forms {
        let (s, words, end) = build(f);
        if end <= room {
            return Some((s, words));
        }
    }
    forms.last().map(|f| (build(f).0, Vec::new()))
}

/// The cells of a connection row `room` cells wide: the name's width and, when drawn, the
/// width of `user@host` (UI spec truncation rules 1 to 3: chevron and glyph take 4 cells; the
/// target needs the 2-cell gap plus 8).
pub fn row_layout(room: usize, name_width: usize, target_width: usize) -> (usize, Option<usize>) {
    const FIXED: usize = 4;
    const GAP: usize = 2;
    const MIN_TARGET: usize = 8;
    let avail = room.saturating_sub(FIXED);
    let name = name_width.min(avail);
    let left = avail - name;
    if target_width > 0 && left >= GAP + MIN_TARGET {
        (name, Some((left - GAP).min(target_width)))
    } else {
        (name, None)
    }
}

/// The title and body of the Details of a refused store file: one fixed reason, never the
/// file's own words (SEC-S2-1).
pub fn store_refused_text(lang: Lang, why: Refused) -> (String, String) {
    let reason = match why {
        Refused::Link => i18n::t(lang, "ssh_conn.store_refused_link"),
        Refused::NotRegular => i18n::t(lang, "ssh_conn.store_refused_not_regular"),
        Refused::OtherOwner => i18n::t(lang, "ssh_conn.store_refused_other_owner"),
        Refused::WritableByOthers => i18n::t(lang, "ssh_conn.store_refused_writable"),
        Refused::TooLarge => i18n::t(lang, "ssh_conn.store_refused_too_large"),
        Refused::TooMany => i18n::t(lang, "ssh_conn.store_refused_too_many"),
        Refused::NotValid => i18n::t(lang, "ssh_conn.store_refused_not_valid"),
        Refused::Unreadable => i18n::t(lang, "ssh_conn.store_refused_unreadable"),
    };
    (
        i18n::t(lang, "ssh_conn.store_refused_title").to_string(),
        i18n::tf(lang, "ssh_conn.store_refused_body", &[("reason", &reason)]),
    )
}

/// The status-line forms of the store error row, longest first.
pub fn store_error_forms(lang: Lang) -> Vec<Vec<Piece>> {
    let (long, short) = (
        i18n::t(lang, "ssh_conn.store_err_row"),
        i18n::t(lang, "ssh_conn.store_err_short"),
    );
    vec![
        vec![
            text(long),
            (
                i18n::t(lang, "ssh_conn.act_details").to_string(),
                Some(SshAction::Details),
            ),
        ],
        vec![text(short)],
    ]
}

/// The state has a status line under its row.
pub fn has_status(state: &ConnState) -> bool {
    matches!(state, ConnState::Busy(_) | ConnState::Failed { .. })
}

/// The state lists the connection's tree under its row. A dropped place has no rows until its link
/// is up again, so while it reconnects only the row and its status line show.
pub fn lists_tree(state: &ConnState) -> bool {
    matches!(
        state,
        ConnState::Connected { .. } | ConnState::Busy(Busy::Reconnecting { .. })
    )
}
