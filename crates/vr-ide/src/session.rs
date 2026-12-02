//! The session store (D1–D3, SEC-6): what a `vr-ide --session` window has open, kept in
//! `state_dir()/session.toml` and restored by the next `--session` launch (the desktop
//! launcher). Every other launch never reads or writes it.
//!
//! - Each SSH place (plan ssh-ws §2, SEC-R9, SEC-S5, AC-R20) is kept in its own `[[ssh]]`
//!   entry only: the validated target, its server folders and its expanded folders, at most
//!   [`MAX_SSH`] places. Roots, tabs, terminal folders and AI sessions are LOCAL's only, so no
//!   server path ever lands in a field a later start would open on the local disk; no server
//!   file tab or server terminal is kept. The restore connects to nothing (D36 Q3, D118-4):
//!   each entry comes back as a disconnected section that spawns and reads nothing until
//!   Enter or a click on its header connects with the visible login. The `[remote]` section
//!   of the old single-place remote window is read as one entry and never written.
//! - Kept: workspace roots, file tabs (cursor, scroll, read/edit mode), the active tab, the
//!   explorer's expanded folders, the terminal panel's layout and each terminal's folder, and
//!   the AI panel's own section ([`AiSection`]). Never kept: buffer text, terminal input,
//!   commands, ssh lines or anything secret; a restore starts each terminal as a fresh shell
//!   and runs nothing else.
//! - An IDE reload (D116, `crate::reload`) hands the same snapshot to the vr-ide it starts in a
//!   one-shot file of its own (`reload/<pid>.toml`, written like this one, removed once restored),
//!   with a `[reload]` section: the foreground command of each terminal, typed into it again.
//!   That section is dropped from the session file on load.
//! - Only the window holding the exclusive lock on `session.lock` writes the file; a second
//!   `--session` window says so and runs without saving.
//! - Writes are atomic (a private temp file in the same folder, fsync, rename), 0600 inside a
//!   0700 folder; a symlink at the path is replaced, never followed. The file is written at
//!   quit and at most [`SAVE_DELAY`] + 2 × [`CHECK_EVERY`] after a change.
//! - A file that is not a regular file of the user's, writable by others or over
//!   [`MAX_BYTES`] is ignored; one that does not parse is kept as [`BAD_FILE`]. Both give one
//!   notice and start without a folder. Counts are capped and numbers clamped on load; roots go
//!   through the workspace's folder rules and tabs open only regular files inside a root.
//!
//! # The AI panel's section
//! [`Session::ai`] belongs to the AI panel; nothing here acts on it. The section read at start
//! is handed out once, and only to the window that saves, by [`take_restored_ai`] (strings
//! with control characters and entries over the caps already dropped, but tool, account and
//! folder still unchecked: the panel applies its own rules before it starts anything). Until
//! the panel reports its state with [`set_ai`] (on every change of its tabs, accounts,
//! visibility or width), the section read at start is written back unchanged.

use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vr_config::TerminalPosition;
use vr_core::Selection;

use crate::app::{App, NoticeLevel};
use crate::recovery::{create_private_dir, create_private_file};
use crate::workspace::{Workspace, WorkspaceError, normalize};

pub const SESSION_FILE: &str = "session.toml";
/// Where an unreadable session file is moved, so the next save does not destroy it.
pub const BAD_FILE: &str = "session.toml.bad";
pub const LOCK_FILE: &str = "session.lock";

pub const MAX_BYTES: u64 = 1 << 20;
pub const MAX_ROOTS: usize = 64;
pub const MAX_TABS: usize = 200;
pub const MAX_EXPANDED: usize = 2_000;
pub const MAX_TERMINALS: usize = 32;
pub const MAX_AI_SESSIONS: usize = 32;
/// Longest tool, account or label kept in the AI section, in characters.
pub const MAX_AI_TEXT: usize = 256;
/// Cursor lines and columns and scroll positions are clamped to this on load (and to the
/// file's real size when the tab opens).
const MAX_POSITION: u64 = 1 << 40;
const MAX_LEFT: usize = 1 << 20;

/// How often a `--session` window compares what it has open with what it last saved.
pub const CHECK_EVERY: Duration = Duration::from_millis(500);
/// A change is written this long after it was first seen (later changes ride along).
pub const SAVE_DELAY: Duration = Duration::from_millis(750);
/// How long the quit waits for the last write: only a stuck state folder takes this long.
const QUIT_WAIT: Duration = Duration::from_secs(5);

/// How long a dropped keeper waits for its writer to finish the queue and unlock: nothing is
/// queued after a quit save that finished, so this is only reached on a hung state folder.
const DROP_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub roots: Vec<PathBuf>,
    /// Index into `tabs`.
    pub active_tab: usize,
    pub expanded: Vec<PathBuf>,
    pub tabs: Vec<TabState>,
    pub terminal: TerminalLayout,
    pub ai: AiSection,
    /// The SSH places of the window, each with its own folders (server paths only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ssh: Vec<SshSection>,
    /// The old remote window's section: read from older files only, moved into `ssh` on load
    /// (every local path field is then emptied, as that window had none), never written.
    #[serde(skip_serializing)]
    pub remote: Option<RemoteSection>,
    /// The team Board or Agent view the AI panel showed (P2-15, AC-O9): kind and task ID only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<TeamView>,
    /// Only in the one-shot file an IDE reload hands to the vr-ide it starts (D116, RL-1);
    /// never written to, nor read from, the session file itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reload: Option<ReloadSection>,
}

/// `[reload]`: what an IDE reload (D116) hands to the next vr-ide besides the session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReloadSection {
    /// The window that reloaded kept the session file: the new one takes the session over.
    pub keep_session: bool,
    /// The commands the terminals ran, typed into them again once their shells start.
    pub commands: Vec<TerminalCommand>,
    /// Where the unsaved buffers were kept (the recovery folder), for the notice.
    pub kept: Vec<PathBuf>,
    /// Terminals that ran a command which is not run again (a pipeline, a redirect, an
    /// interactive shell or one that could not be read in full), for the notice.
    pub skipped: usize,
}

/// A terminal's foreground command at reload: its argv and its folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalCommand {
    /// Index into [`TerminalLayout::folders`].
    pub terminal: usize,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

/// Most arguments a re-run command may have, and its longest argv in bytes (all arguments).
pub const MAX_ARGS: usize = 256;
pub const MAX_ARGV_BYTES: usize = 16 * 1024;

impl TerminalCommand {
    /// Safe to type into a shell: arguments with no control character (a tab or a newline
    /// would complete or run part of the line, an escape would be a key), within the caps,
    /// and a plain absolute folder.
    pub fn typable(&self) -> bool {
        !self.argv.is_empty()
            && !self.argv[0].is_empty()
            && self.argv.len() <= MAX_ARGS
            && self.argv.iter().map(String::len).sum::<usize>() <= MAX_ARGV_BYTES
            && self.argv.iter().all(|a| !a.chars().any(char::is_control))
            && self
                .cwd
                .to_str()
                .is_some_and(|c| !c.chars().any(char::is_control))
            && plain_absolute(&self.cwd)
    }
}

/// The folder of the reload files, in the state folder (private, as the state folder).
pub const RELOAD_DIR: &str = "reload";

/// The reload file of the vr-ide with pid `pid`, relative to the state folder.
pub fn reload_file_name(pid: u32) -> PathBuf {
    Path::new(RELOAD_DIR).join(format!("{pid}.toml"))
}

/// [`TeamView::kind`] of the Board view.
pub const VIEW_BOARD: &str = "board";
/// [`TeamView::kind`] of the Board view with the Agent pane open.
pub const VIEW_AGENT: &str = "agent";
/// [`TeamView::kind`] of the Monitor view; its data is read again from the monitor store.
pub const VIEW_MONITOR: &str = "monitor";
/// Longest task ID kept.
const MAX_TASK_ID: usize = 64;

/// `[view]`: which team view was open and, for the Agent pane, its task ID. Never a path, a
/// token, a handle or any board data; the board is read again on restore, in a local window only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TeamView {
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
}

impl TeamView {
    fn valid_task(t: &str) -> bool {
        t.len() <= MAX_TASK_ID
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    }

    /// The view as the file may keep it: a known kind, a plain task ID (agent only).
    fn sanitized(self) -> Option<TeamView> {
        match self.kind.as_str() {
            VIEW_BOARD | VIEW_MONITOR => Some(TeamView {
                kind: self.kind,
                task: String::new(),
            }),
            VIEW_AGENT if Self::valid_task(&self.task) => Some(self),
            _ => None,
        }
    }
}

/// `[remote]` of an older file: the validated ssh target and the server folders of the old
/// remote window. Never read as local paths; loaded as one [`SshSection`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteSection {
    pub host: String,
    pub folders: Vec<PathBuf>,
}

/// Most SSH places a session keeps.
pub const MAX_SSH: usize = 8;

/// `[[ssh]]`: one SSH place. Every path is a server path: never read on this disk, restored
/// only as the place's section. Checked on load and save by the recent remote list's own rules
/// (a valid target, one to a few plain absolute folders); `expanded` keeps only folders inside
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SshSection {
    pub target: String,
    pub folders: Vec<PathBuf>,
    pub expanded: Vec<PathBuf>,
    /// The host name the server reported, saved once the place has connected (empty: not
    /// known, as in entries written before it was kept). With `install_id` it names the
    /// place's recovery copies ([`crate::recovery::place_prefix`]), so Forget finds them
    /// before the place connects again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// The helper's install id on that server, 32 lowercase hex digits (empty: not known).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub install_id: String,
}

impl SshSection {
    /// The entry as the file may keep it, or `None` when the recent remote list would refuse
    /// its target or folders. Expanded folders outside the folders, the folders themselves,
    /// repeats and paths that list would refuse are dropped, the rest sorted and capped.
    fn checked(target: &str, folders: Vec<PathBuf>, expanded: &[PathBuf]) -> Option<SshSection> {
        let e = crate::ssh::remote_recent::Entry::new(target, folders)?;
        let mut kept: Vec<PathBuf> = expanded
            .iter()
            .filter(|p| !e.folders.contains(p) && e.folders.iter().any(|f| p.starts_with(f)))
            // The same rules as a folder of the list (plain, absolute, nothing hidden).
            .filter(|p| {
                crate::ssh::remote_recent::Entry::new(&e.host, vec![(*p).clone()]).is_some()
            })
            .cloned()
            .collect();
        kept.sort();
        kept.dedup();
        kept.truncate(MAX_EXPANDED);
        Some(SshSection {
            target: e.host,
            folders: e.folders,
            expanded: kept,
            ..Default::default()
        })
    }

    /// The entry with the server it names: `host` and `install_id` as the place has them, kept
    /// only when the id is 32 lowercase hex digits (not all zero) and the host is at most 255
    /// bytes without control characters; else neither is kept.
    fn with_server(mut self, host: &str, install_id: &str) -> SshSection {
        if parse_install_id(install_id).is_some() && host_ok(host) {
            self.host = host.to_string();
            self.install_id = install_id.to_string();
        }
        self
    }

    /// The server's host name and helper install id, when the entry keeps them.
    pub fn server(&self) -> Option<(String, [u8; 16])> {
        let id = parse_install_id(&self.install_id)?;
        host_ok(&self.host).then(|| (self.host.clone(), id))
    }
}

/// A server host name an entry may keep: at most 255 bytes, no control character.
fn host_ok(host: &str) -> bool {
    host.len() <= 255 && !host.chars().any(char::is_control)
}

/// An install id written as 32 lowercase hex digits, not all zero (zero means not known).
fn parse_install_id(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut id = [0u8; 16];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    (id != [0; 16]).then_some(id)
}

/// `id` as 32 lowercase hex digits.
fn install_id_hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// A file tab. Lines and columns count from 0, columns in characters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabState {
    pub path: PathBuf,
    pub line: u64,
    pub column: u64,
    pub top: u64,
    pub left: u64,
    pub edit: bool,
}

/// The terminal panel. Absent values keep the settings; each folder is one terminal, started
/// as a fresh shell there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalLayout {
    pub shown: bool,
    pub position: Option<TerminalPosition>,
    pub height_percent: Option<u16>,
    pub width_percent: Option<u16>,
    pub folders: Vec<PathBuf>,
    /// Index into `folders`.
    pub active: usize,
}

/// The AI panel's part of the session (see the module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSection {
    pub shown: bool,
    /// Panel width in percent of the screen, 10..=90 after load.
    pub width: Option<u16>,
    pub sessions: Vec<AiSession>,
}

/// One agent tab: the configured tool's name, the account name, its folder and its label, and
/// the id of its conversation when the tool reported one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSession {
    pub tool: String,
    pub account: String,
    pub folder: PathBuf,
    pub label: String,
    /// The conversation the tab resumes (SEC-31): a canonical lowercase UUID, else empty — an
    /// id that is anything else is dropped on load (SEC-24).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    /// What the tab was started as (SEC-T9): `"team"` for "AI: Start Team", empty for an
    /// ordinary session. Only the kind is kept, never a path, flag or prompt: the team's copy is
    /// checked again on reopen. Any other value is cleared on load (ordinary).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// The team run of a team tab (P4-2a): the id of its run record under `<state>/team/runs`,
    /// which holds the ai-dev-team commit the run pinned. An id, never a path or commit; any
    /// value that is not a run id, or on an ordinary tab, is cleared on load.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run: String,
}

/// [`AiSession::kind`] of a team tab.
pub const AI_KIND_TEAM: &str = "team";

/// The home folder (`$HOME` when absolute): where a terminal starts without a workspace folder.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
}

// ---- start and restore -----------------------------------------------------------------------

/// What [`start`] found: the workspace to build the app on, and the rest for [`restore`].
pub struct Started {
    pub workspace: Workspace,
    pub restore: Restore,
}

pub struct Restore {
    keeper: Keeper,
    session: Option<Session>,
    notices: Vec<(NoticeLevel, StartNotice)>,
    /// Another window holds the lock (not a lock error).
    other_window: bool,
    /// Started by an IDE reload (D116): the AI section reopens even in a window that does not
    /// keep the session (it was this window's own).
    reloaded: bool,
    /// The reload file read: removed once the restore is done (a crash before leaves it for
    /// another `--reload` start).
    reload_file: Option<PathBuf>,
}

/// The session lock, or why not (a notice); true when another window holds it.
fn lock_or_notice(
    dir: &Path,
    notices: &mut Vec<(NoticeLevel, StartNotice)>,
) -> (Option<File>, bool) {
    let lock = match take_lock(dir) {
        Ok(Some(f)) => Some(f),
        Ok(None) => {
            notices.push((NoticeLevel::Warning, StartNotice::AnotherWindow));
            return (None, true);
        }
        Err(e) => {
            notices.push((
                NoticeLevel::Warning,
                StartNotice::Lock {
                    path: dir.join(LOCK_FILE).display().to_string(),
                    error: e.to_string(),
                },
            ));
            None
        }
    };
    if lock.is_some() {
        remove_stale_temps(dir);
    }
    (lock, false)
}

/// Takes the lock and reads the session kept in `dir`; without one (or with a file that is
/// ignored or unreadable) the workspace has no folder (D1); a session saved without a folder
/// starts without one again (AC-4).
pub fn start(dir: &Path) -> Started {
    let file = dir.join(SESSION_FILE);
    let mut notices = Vec::new();
    let (lock, other_window) = lock_or_notice(dir, &mut notices);
    let session = match load(&file) {
        Loaded::Missing => None,
        // A `[reload]` section belongs to the one-shot reload file only: commands are never
        // run from the session file (D116).
        Loaded::Read(s) => Some(Session {
            reload: None,
            ..sanitize(*s)
        }),
        Loaded::Ignored(reason) => {
            notices.push((NoticeLevel::Error, StartNotice::Ignored(reason)));
            None
        }
        Loaded::Corrupt { line, handle } => {
            let kept = if lock.is_none() {
                Kept::No
            } else {
                match keep_bad(&file, &handle) {
                    Ok(()) => Kept::As,
                    Err(e) => Kept::Failed(e.to_string()),
                }
            };
            let text = StartNotice::Unreadable { line, kept };
            notices.push((NoticeLevel::Error, text));
            None
        }
    };
    let workspace = workspace_of(session.as_ref(), &mut notices);
    Started {
        workspace,
        restore: Restore {
            keeper: Keeper::new(file, lock),
            session,
            notices,
            other_window,
            reloaded: false,
            reload_file: None,
        },
    }
}

/// The workspace a session names; `from_paths` refuses only an empty list: no folder saved is
/// no folder now.
fn workspace_of(
    session: Option<&Session>,
    notices: &mut Vec<(NoticeLevel, StartNotice)>,
) -> Workspace {
    let (workspace, refused) = session
        .and_then(|s| Workspace::from_paths(&s.roots).ok())
        .unwrap_or_else(|| (Workspace::empty(), Vec::new()));
    for e in refused {
        if !matches!(e, WorkspaceError::Duplicate { .. }) {
            notices.push((NoticeLevel::Warning, StartNotice::Refused(e)));
        }
    }
    workspace
}

/// The start of a vr-ide an IDE reload started (D116): reads the reload file the vr-ide with
/// pid `pid` wrote in `dir` (with the same checks as the session file); [`restore`] removes it
/// once done. A file refused (a link, not the user's, writable by others, unreadable) is
/// removed at once. When that window kept the session, this one takes the lock and keeps it
/// from now on; otherwise it never writes the session file.
pub fn start_reload(dir: &Path, pid: u32) -> Started {
    let file = dir.join(reload_file_name(pid));
    let mut notices = Vec::new();
    let mut reload_file = None;
    let session = match load(&file) {
        Loaded::Read(s) => {
            reload_file = Some(file.clone());
            Some(sanitize(*s))
        }
        Loaded::Missing => {
            notices.push((NoticeLevel::Error, StartNotice::Ignored("cannot read it")));
            None
        }
        Loaded::Ignored(reason) => {
            // A link is removed, never followed.
            let _ = std::fs::remove_file(&file);
            notices.push((NoticeLevel::Error, StartNotice::Ignored(reason)));
            None
        }
        Loaded::Corrupt { line, .. } => {
            let _ = std::fs::remove_file(&file);
            let text = StartNotice::Unreadable {
                line,
                kept: Kept::No,
            };
            notices.push((NoticeLevel::Error, text));
            None
        }
    };
    let keep = session
        .as_ref()
        .and_then(|s| s.reload.as_ref())
        .is_some_and(|r| r.keep_session);
    let (lock, other_window) = if keep {
        lock_or_notice(dir, &mut notices)
    } else {
        (None, false)
    };
    let workspace = workspace_of(session.as_ref(), &mut notices);
    Started {
        workspace,
        restore: Restore {
            keeper: Keeper::new(dir.join(SESSION_FILE), lock),
            session,
            notices,
            other_window,
            reloaded: true,
            reload_file,
        },
    }
}

/// Writes the reload file `file` (private and atomic, as the session file).
pub(crate) fn write_reload(file: &Path, s: &Session) -> io::Result<()> {
    let body = toml::to_string(s).map_err(io::Error::other)?;
    write_file(
        file,
        format!("# vr-ide reload: read once by the vr-ide it starts\n{body}").as_bytes(),
    )
}

/// Whether this window keeps the session file (an IDE reload hands that on).
pub(crate) fn keeps(app: &App) -> bool {
    keeper_saves(app)
}

/// What the window has open now with the AI panel as it is (a window without `--session`
/// does not track it otherwise): what an IDE reload hands on.
pub(crate) fn snapshot_for_reload(app: &mut App) -> Session {
    crate::ai::restore::report(app);
    let mut s = snapshot(app);
    s.ai = crate::ai::restore::capture(app);
    s
}

/// Puts the session back into `app` (built on [`Started::workspace`], with the file watcher
/// started) and keeps it from now on. Files are read as they are on disk now.
pub fn restore(app: &mut App, r: Restore) {
    let Restore {
        keeper,
        session,
        notices,
        other_window,
        reloaded,
        reload_file,
    } = r;
    restore_session(app, keeper, session, notices, other_window, reloaded);
    // One shot, once the restore is done: a second start never runs the commands again.
    if let Some(f) = reload_file {
        let _ = std::fs::remove_file(f);
    }
}

fn restore_session(
    app: &mut App,
    mut keeper: Keeper,
    session: Option<Session>,
    notices: Vec<(NoticeLevel, StartNotice)>,
    other_window: bool,
    reloaded: bool,
) {
    for (level, notice) in notices {
        app.notify(level, notice.text(app.lang()));
    }
    if let Some(s) = &session {
        keeper.ai = s.ai.clone();
        // Only the window that keeps the session resumes its agents: the holder of the lock
        // already runs them in the same folders and accounts, and a second copy would resume
        // the same conversations (D2, D7). A reload's section is its own window's: the agents
        // it ran ended with it.
        if keeper.saves() || reloaded {
            keeper.restored_ai = Some(s.ai.clone());
            // Never in a remote window: its sanitized session has no view.
            keeper.restored_view = s.view.clone();
        } else if !s.ai.sessions.is_empty() {
            let why = if other_window {
                app.t("session.ai_elsewhere")
            } else {
                app.t("session.ai_not_kept")
            };
            app.warn(why);
        }
    }
    app.session = Some(keeper);
    let Some(s) = session else {
        return;
    };
    let recent = keeper_saves(app) || reloaded;
    restore_places(app, &s.ssh, recent);
    restore_explorer(app, &s.expanded);
    let skipped = restore_tabs(app, &s);
    let commands = s.reload.as_ref().map_or(&[][..], |r| &r.commands[..]);
    let ran = restore_terminal(app, &s.terminal, commands);
    if !skipped.is_empty() {
        app.warn(skipped_notice(app.lang(), &skipped));
    }
    if let Some(reload) = &s.reload {
        reload_notice(app, ran, reload);
    }
}

/// D116: one notice once the reloaded window is up.
fn reload_notice(app: &mut App, ran: usize, r: &ReloadSection) {
    let lang = app.lang();
    let mut text = crate::i18n::pick(
        ran,
        crate::i18n::tf(lang, "reload.done_one", &[("n", &ran)]),
        crate::i18n::tf(lang, "reload.done_many", &[("n", &ran)]),
    );
    let skipped = r.skipped;
    if skipped > 0 {
        text.push_str(&crate::i18n::pick(
            skipped,
            crate::i18n::tf(lang, "reload.skipped_one", &[("n", &skipped)]),
            crate::i18n::tf(lang, "reload.skipped_many", &[("n", &skipped)]),
        ));
    }
    let kept = &r.kept;
    if !kept.is_empty() {
        let list: Vec<String> = kept.iter().map(|p| shown_name(app, p)).collect();
        text.push_str(&crate::i18n::tf(
            lang,
            "reload.kept",
            &[("files", &list.join(", "))],
        ));
    }
    app.info(text);
}

fn keeper_saves(app: &App) -> bool {
    app.session.as_ref().is_some_and(Keeper::saves)
}

/// The AI section read at start, once, in the window that saves (see the module docs).
pub fn take_restored_ai(app: &mut App) -> Option<AiSection> {
    app.session.as_mut()?.restored_ai.take()
}

/// The team view read at start, once, in the window that saves.
pub fn take_restored_view(app: &mut App) -> Option<TeamView> {
    app.session.as_mut()?.restored_view.take()
}

/// The AI panel's current state; the next save writes it.
pub fn set_ai(app: &mut App, ai: AiSection) {
    if let Some(k) = app.session.as_mut() {
        k.ai = sanitize_ai(ai);
    }
}

/// Each saved SSH place comes back disconnected (SEC-S5, SEC-R17, D118-4): its section shows
/// its folders and keeps its expanded folders, and nothing is connected, started or read (on
/// this disk or the server) until Enter or a click on its header connects it with the visible
/// login. A target already in the window is not added twice. `recent`: the places go first in
/// the recent remote list too (the window that keeps the session, or a reload).
fn restore_places(app: &mut App, entries: &[SshSection], recent: bool) {
    use crate::places::{SshState, SshWorkspace};
    let mut added = Vec::new();
    for e in entries {
        if app.places.all().iter().any(|s| s.target == e.target) {
            continue;
        }
        let id = app.places.reserve_id();
        // The server's host name and install id as saved (S15); an older entry has neither,
        // and the connection brings them.
        let (host, install_id) = e.server().unwrap_or_default();
        let mut ws = SshWorkspace::new(
            id,
            e.target.clone(),
            host,
            install_id,
            SshState::Disconnected { gave_up: false },
        );
        for f in &e.folders {
            // Compared as stored: a server path is never looked up on this disk.
            let _ = ws.ws.add_checked(f.clone());
        }
        if app.places.insert(ws).is_ok() {
            added.push((id, &e.expanded));
        }
    }
    if added.is_empty() {
        return;
    }
    crate::commands::explorer::sync_places(app);
    for (id, expanded) in added {
        // Only names: the folders are read once the place is connected.
        if let Some(s) = app.explorer.sections.iter_mut().find(|s| s.place == id) {
            s.tree.expanded.extend(expanded.iter().cloned());
        }
    }
    if recent {
        // Last first, so the first place saved ends up first in the list.
        for e in entries.iter().rev() {
            app.remote_ui.record_recent(&e.target, e.folders.clone());
        }
    }
    app.dirty = true;
}

fn restore_explorer(app: &mut App, expanded: &[PathBuf]) {
    let roots = app.workspace.local_paths();
    let mut dirs: Vec<&PathBuf> = expanded
        .iter()
        .filter(|d| plain_absolute(d) && !roots.contains(d))
        .filter(|d| roots.iter().any(|r| d.starts_with(r)))
        // A link (possibly leading out of the root) is never expanded from the file, neither
        // as the folder itself nor as a folder on the way to it.
        .filter(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir()))
        .filter(|d| {
            d.canonicalize()
                .is_ok_and(|c| roots.iter().any(|r| c.starts_with(r)))
        })
        .collect();
    if dirs.is_empty() {
        return;
    }
    crate::commands::explorer::ensure_loaded(app);
    dirs.sort_by_key(|d| d.components().count());
    for d in dirs {
        let _ = app.explorer.expand(d);
    }
}

/// Opens the tabs; returns the names of those skipped.
fn restore_tabs(app: &mut App, s: &Session) -> Vec<String> {
    let mut skipped = Vec::new();
    let mut active = None;
    for (i, t) in s.tabs.iter().enumerate() {
        let Some(path) = tab_file(app, &t.path) else {
            skipped.push(shown_name(app, &t.path));
            continue;
        };
        if app.docs.iter().any(|d| d.path.as_deref() == Some(&path)) {
            continue;
        }
        if app.open_path(&path).is_err() {
            skipped.push(shown_name(app, &t.path));
            continue;
        }
        let di = app.docs.len() - 1;
        place_cursor(app, di, t);
        if i == s.active_tab {
            active = Some((di, t.edit));
        }
    }
    if let Some((di, edit)) = active {
        app.set_active(di);
        app.sync_mode();
        if edit && app.active_doc().is_some_and(|d| !d.read_only) {
            app.enter_edit_mode();
        }
    }
    skipped
}

/// `p` when it names a regular file inside a root of the workspace (links resolved).
fn tab_file(app: &App, p: &Path) -> Option<PathBuf> {
    if !plain_absolute(p) {
        return None;
    }
    let root = app.workspace.root_of(p)?;
    let canon = p.canonicalize().ok()?;
    if !root.local_path().is_some_and(|r| canon.starts_with(r)) {
        return None;
    }
    std::fs::metadata(&canon)
        .ok()?
        .is_file()
        .then(|| p.to_path_buf())
}

fn place_cursor(app: &mut App, di: usize, t: &TabState) {
    let (Some(doc), Some(view)) = (app.docs.get_mut(di), app.views.get_mut(di)) else {
        return;
    };
    let text = doc.buffer.text();
    let last = text.len_lines().saturating_sub(1);
    let line = clamp_usize(t.line, last);
    let slice = text.line(line);
    let mut len = slice.len_chars();
    while len > 0 && matches!(slice.char(len - 1), '\n' | '\r') {
        len -= 1;
    }
    let at = text.line_to_char(line) + clamp_usize(t.column, len);
    doc.buffer.set_selection(Selection::point(at));
    view.top = clamp_usize(t.top, last);
    view.left = clamp_usize(t.left, MAX_LEFT);
    view.follow_cursor = false;
}

/// Starts the terminals; each command of an IDE reload is typed into its terminal (the PTY
/// holds the line until the shell reads it). Returns how many were typed.
fn restore_terminal(app: &mut App, t: &TerminalLayout, commands: &[TerminalCommand]) -> usize {
    let p = &mut app.terminal;
    if let Some(pos) = t.position {
        p.position = pos;
    }
    if let Some(h) = t.height_percent {
        p.height_percent = h;
    }
    if let Some(w) = t.width_percent {
        p.width_percent = w;
        p.width_cols = None;
    }
    let mut ran = 0;
    for (i, f) in t.folders.iter().enumerate() {
        let dir = terminal_dir(app, f);
        if !crate::commands::terminal::add_tab_in(app, &dir) {
            continue;
        }
        let Some(c) = commands.iter().find(|c| c.terminal == i) else {
            continue;
        };
        let Some(line) = crate::reload::command_line(c, &dir) else {
            continue;
        };
        if let Some(tab) = app.terminal.tabs.last()
            && tab.write(line.as_bytes()).is_ok()
        {
            ran += 1;
        }
    }
    let p = &mut app.terminal;
    if !p.tabs.is_empty() {
        p.active = t.active.min(p.tabs.len() - 1);
        p.visible = t.shown;
    }
    ran
}

/// A terminal's folder when it is an existing folder inside a root; else the first root
/// still on disk (the first root when none is).
fn terminal_dir(app: &App, f: &Path) -> PathBuf {
    let inside = plain_absolute(f)
        && app.workspace.root_of(f).is_some()
        && f.canonicalize()
            .is_ok_and(|c| app.workspace.root_of(&c).is_some() && c.is_dir());
    if inside {
        return f.to_path_buf();
    }
    app.workspace
        .roots()
        .iter()
        .filter_map(|r| r.local_path())
        .map(Path::to_path_buf)
        .find(|p| p.is_dir())
        .or_else(|| {
            let first = app.workspace.primary()?.local_path()?;
            Some(first.to_path_buf())
        })
        .unwrap_or_else(|| app.work_dir())
}

fn shown_name(app: &App, p: &Path) -> String {
    app.display_path(p)
        .chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// UI spec S6: `Session restored; 2 tabs skipped, files not found: a, b` (names that do not
/// fit end with `… +N`).
fn skipped_notice(lang: crate::i18n::Lang, names: &[String]) -> String {
    const SHOWN: usize = 5;
    const WIDTH: usize = 100;
    let mut list = String::new();
    let mut shown = 0;
    for n in names {
        if shown == SHOWN || (shown > 0 && list.len() + n.len() + 2 > WIDTH) {
            break;
        }
        if shown > 0 {
            list.push_str(", ");
        }
        list.push_str(n);
        shown += 1;
    }
    let rest = names.len() - shown;
    let more = if rest > 0 {
        crate::i18n::tf(lang, "session.more", &[("n", &rest)])
    } else {
        String::new()
    };
    let n = names.len();
    let args: [(&str, &dyn std::fmt::Display); 3] = [("n", &n), ("list", &list), ("more", &more)];
    crate::i18n::pick(
        n,
        crate::i18n::tf(lang, "session.skipped_one", &args),
        crate::i18n::tf(lang, "session.skipped_many", &args),
    )
}

/// A problem found while reading the session, before the window and its language exist.
#[derive(Debug)]
enum StartNotice {
    AnotherWindow,
    Lock { path: String, error: String },
    Ignored(&'static str),
    Unreadable { line: Option<usize>, kept: Kept },
    Refused(WorkspaceError),
}

/// What became of an unreadable session file.
#[derive(Debug)]
enum Kept {
    /// This window does not hold the lock, so it left the file alone.
    No,
    As,
    Failed(String),
}

impl StartNotice {
    fn text(&self, lang: crate::i18n::Lang) -> String {
        use crate::i18n::{t, tf};
        match self {
            Self::AnotherWindow => t(lang, "session.another_window").into(),
            Self::Lock { path, error } => tf(
                lang,
                "session.lock_failed",
                &[("path", path), ("error", error)],
            ),
            Self::Ignored(reason) => {
                let why = match *reason {
                    "cannot read it" => t(lang, "session.why_unreadable"),
                    "larger than 1 MiB" => t(lang, "session.why_large"),
                    "not a regular file" => t(lang, "session.why_not_file"),
                    "not owned by you" => t(lang, "session.why_not_owner"),
                    "writable by others" => t(lang, "session.why_writable"),
                    other => other,
                };
                tf(lang, "session.ignored", &[("why", &why)])
            }
            Self::Unreadable { line, kept } => {
                let at = line
                    .map(|n| tf(lang, "session.at_line", &[("n", &n)]))
                    .unwrap_or_default();
                match kept {
                    Kept::No => tf(lang, "session.unreadable", &[("at", &at)]),
                    Kept::As => tf(
                        lang,
                        "session.unreadable_kept",
                        &[("at", &at), ("file", &BAD_FILE)],
                    ),
                    Kept::Failed(e) => tf(
                        lang,
                        "session.unreadable_keep_failed",
                        &[("at", &at), ("file", &BAD_FILE), ("error", e)],
                    ),
                }
            }
            Self::Refused(e) => e.message(lang),
        }
    }
}

/// A failed session write, kept as data until the UI thread shows it in the language in use.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SaveError {
    Encode(String),
    Write { file: String, error: String },
}

impl SaveError {
    fn text(&self, lang: crate::i18n::Lang) -> String {
        match self {
            Self::Encode(e) => crate::i18n::tf(lang, "session.encode_failed", &[("error", e)]),
            Self::Write { file, error } => crate::i18n::tf(
                lang,
                "session.write_failed",
                &[("file", file), ("error", error)],
            ),
        }
    }
}

// ---- keeping it --------------------------------------------------------------------------

/// The `--session` window's store: compares what is open with what was saved and writes
/// changes off the UI thread. Without the lock it never writes.
pub struct Keeper {
    file: PathBuf,
    /// Held for the window's life by the keeper itself only when no writer thread could be
    /// started; otherwise the writer holds it (see [`Writer`]).
    lock: Option<File>,
    writer: Option<Writer>,
    saved: Option<Session>,
    /// When the unsaved change was first seen.
    pending: Option<Instant>,
    checked: Option<Instant>,
    ai: AiSection,
    restored_ai: Option<AiSection>,
    /// The team view read at start, handed out once with the AI section.
    restored_view: Option<TeamView>,
    /// The active file tab and its edit mode while no dialog was open: the quit question takes
    /// the keys (read mode) before the quit save, which keeps the mode the user had.
    edit_seen: Option<(PathBuf, bool)>,
    /// The last write error, shared with the writer thread.
    error: Arc<Mutex<Option<SaveError>>>,
    /// The error last shown, so a failing folder gives one notice, not one per change.
    reported: Option<SaveError>,
}

impl Drop for Keeper {
    /// The writer ends once its queue is done and unlocks then; a short wait makes that the
    /// usual case before the next window looks. A hung state folder keeps the lock with the
    /// writer until the write ends or the process does.
    fn drop(&mut self) {
        if let Some(w) = self.writer.take() {
            drop(w.tx);
            let _ = w.ended.recv_timeout(DROP_WAIT);
        }
        if let Some(f) = &self.lock {
            unlock(f);
        }
    }
}

/// The lock belongs to the open file, which a child forked meanwhile by any thread shares until
/// it execs: unlocking (not just closing) frees it for the next window at once.
fn unlock(f: &File) {
    let _ = f.unlock();
}

impl Keeper {
    fn new(file: PathBuf, lock: Option<File>) -> Keeper {
        let error = Arc::new(Mutex::new(None));
        let (writer, lock) = match lock {
            Some(f) => match Writer::start(file.clone(), error.clone(), f) {
                Ok(w) => (Some(w), None),
                Err(f) => (None, Some(f)),
            },
            None => (None, None),
        };
        Keeper {
            file,
            lock,
            writer,
            saved: None,
            pending: None,
            checked: None,
            ai: AiSection::default(),
            restored_ai: None,
            restored_view: None,
            edit_seen: None,
            error,
            reported: None,
        }
    }

    /// This window holds the lock and saves.
    pub fn saves(&self) -> bool {
        self.writer.is_some() || self.lock.is_some()
    }

    fn send(&mut self, s: Session) {
        let body = match toml::to_string(&s) {
            Ok(b) => format!("# vr-ide session, kept by `vr-ide --session`\n{b}"),
            Err(e) => {
                set(&self.error, SaveError::Encode(e.to_string()));
                return;
            }
        };
        self.saved = Some(s);
        match &self.writer {
            Some(w) => {
                let _ = w.tx.send(Msg::Save(body));
            }
            // No writer thread could be started: write here.
            None => {
                if let Err(e) = write_file(&self.file, body.as_bytes()) {
                    set(&self.error, write_error(&self.file, &e));
                }
            }
        }
    }

    /// Waits up to `wait` (`None`: as long as it takes) for what was sent before.
    fn wait(&self, wait: Option<Duration>) {
        let Some(w) = &self.writer else {
            return;
        };
        let (done, rx) = mpsc::channel();
        if w.tx.send(Msg::Flush(done)).is_ok() {
            let _ = match wait {
                Some(t) => rx.recv_timeout(t).map_err(|_| ()),
                None => rx.recv().map_err(|_| ()),
            };
        }
    }

    /// A write error since the last call, shown once per text. The failed session no longer
    /// counts as saved, so the next check writes it again.
    fn new_error(&mut self) -> Option<SaveError> {
        let e = self
            .error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()?;
        self.saved = None;
        if self.reported.as_ref() == Some(&e) {
            return None;
        }
        self.reported = Some(e.clone());
        Some(e)
    }
}

fn set(slot: &Mutex<Option<SaveError>>, error: SaveError) {
    *slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(error);
}

fn write_error(file: &Path, e: &io::Error) -> SaveError {
    SaveError::Write {
        file: file.display().to_string(),
        error: e.to_string(),
    }
}

/// Called from [`App::tick`]: at most every [`CHECK_EVERY`], compares the window with the last
/// save and writes a change [`SAVE_DELAY`] after it was first seen.
pub fn tick(app: &mut App, now: Instant) {
    let Some(k) = app.session.as_ref() else {
        return;
    };
    if !k.saves() {
        return;
    }
    remember_edit_mode(app);
    let Some(k) = app.session.as_ref() else {
        return;
    };
    if k.checked
        .is_some_and(|t| now.saturating_duration_since(t) < CHECK_EVERY)
    {
        return;
    }
    crate::ai::restore::report(app);
    let snap = snapshot(app);
    let Some(k) = app.session.as_mut() else {
        return;
    };
    k.checked = Some(now);
    let error = k.new_error();
    if k.saved.as_ref() == Some(&snap) {
        k.pending = None;
    } else {
        match k.pending {
            None => k.pending = Some(now),
            Some(t) if now.saturating_duration_since(t) >= SAVE_DELAY => {
                k.pending = None;
                k.send(snap);
            }
            Some(_) => {}
        }
    }
    if let Some(e) = error {
        app.warn(e.text(app.lang()));
    }
}

/// Notes the active file tab's edit mode while no dialog holds the keys (see
/// `Keeper::edit_seen`); cheap, so it runs on every pass of the loop.
fn remember_edit_mode(app: &mut App) {
    // A quit question's answer takes the dialog out and leaves the tab in read mode before
    // the quit is seen: once quitting, the mode from before the question stays.
    if app.dialog.is_some() || app.quit {
        return;
    }
    let edit = app.edit_mode();
    let path = app.active_doc().and_then(|d| d.path.as_deref());
    let same = app.session.as_ref().is_some_and(|k| {
        k.edit_seen.as_ref().map(|(p, e)| (p.as_path(), *e)) == path.map(|p| (p, edit))
    });
    if same {
        return;
    }
    let now = path.map(|p| (p.to_path_buf(), edit));
    if let Some(k) = app.session.as_mut() {
        k.edit_seen = now;
    }
}

/// At quit, before the terminals are ended: writes what is open now (bounded wait).
pub fn save_on_quit(app: &mut App) {
    if !app.session.as_ref().is_some_and(Keeper::saves) {
        return;
    }
    crate::ai::restore::report(app);
    let snap = snapshot(app);
    if let Some(k) = app.session.as_mut() {
        k.send(snap);
        // Tests read the file right after; a busy disk must not make them flaky.
        k.wait(if cfg!(test) { None } else { Some(QUIT_WAIT) });
        if let Some(e) = k.new_error() {
            app.exit_messages.push(e.text(app.lang()));
        }
    }
}

/// Writes what is open now at once, off the UI thread, instead of after [`SAVE_DELAY`]: a
/// change that must not wait for the next check (Forget SSH target takes the place's `[[ssh]]`
/// entry out, AC-S7). Nothing in a window that does not save.
pub fn save_now(app: &mut App) {
    if !app.session.as_ref().is_some_and(Keeper::saves) {
        return;
    }
    crate::ai::restore::report(app);
    let snap = snapshot(app);
    if let Some(k) = app.session.as_mut() {
        k.pending = None;
        k.send(snap);
    }
}

/// Waits for every write sent so far (tests).
pub fn flush(app: &mut App) {
    if let Some(k) = app.session.as_ref() {
        k.wait(None);
    }
}

/// What the window has open now, as it would be saved.
pub fn snapshot(app: &App) -> Session {
    let roots = app
        .workspace
        .local_paths()
        .into_iter()
        .filter(|p| utf8(p))
        .take(MAX_ROOTS)
        .collect();
    let edit_seen = app.session.as_ref().and_then(|k| k.edit_seen.as_ref());
    let mut tabs = Vec::new();
    let mut active_tab = 0;
    for (i, (doc, view)) in app.docs.iter().zip(&app.views).enumerate() {
        // Untitled buffers and generated tabs have no file to reopen; their text is never kept.
        let Some(path) = doc.path.as_ref().filter(|p| utf8(p)) else {
            continue;
        };
        // A server file's path is never kept as a local tab (SEC-R9, SEC-S1; S11 keeps an SSH
        // place's tabs in its own section).
        if view.title.is_some() || !view.place.is_local() || tabs.len() == MAX_TABS {
            continue;
        }
        if i == app.active {
            active_tab = tabs.len();
        }
        let text = doc.buffer.text();
        let head = doc.buffer.selection().primary().head.min(text.len_chars());
        let line = text.char_to_line(head);
        // While a dialog holds the keys (the quit question among them) the tab shows read mode;
        // the mode the user had before it is what is kept.
        let edit_before =
            (app.quit || app.dialog.is_some()) && edit_seen.is_some_and(|(p, e)| *e && p == path);
        tabs.push(TabState {
            path: path.clone(),
            line: line as u64,
            column: (head - text.line_to_char(line)) as u64,
            top: view.top as u64,
            left: view.left as u64,
            edit: i == app.active && (view.edit || edit_before),
        });
    }
    let mut expanded: Vec<PathBuf> = app
        .explorer
        .expanded
        .iter()
        .filter(|p| utf8(p))
        .cloned()
        .collect();
    expanded.sort();
    expanded.truncate(MAX_EXPANDED);
    let p = &app.terminal;
    let mut folders = Vec::new();
    let mut active = 0;
    for i in kept_terminals(app) {
        let tab = &p.tabs[i];
        if i == p.active {
            active = folders.len();
        }
        // An exited shell's pid may belong to another process by now.
        let dir = tab
            .running()
            .then(|| tab.pid())
            .flatten()
            .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/cwd")).ok())
            .or_else(|| tab.cwd.clone())
            .filter(|d| utf8(d))
            .unwrap_or_else(|| app.work_dir());
        folders.push(dir);
    }
    Session {
        roots,
        active_tab,
        expanded,
        tabs,
        terminal: TerminalLayout {
            shown: p.visible && !folders.is_empty(),
            position: Some(p.position),
            height_percent: Some(p.height_percent),
            width_percent: Some(p.width_percent),
            folders,
            active,
        },
        ai: app
            .session
            .as_ref()
            .map(|k| k.ai.clone())
            .unwrap_or_default(),
        ssh: ssh_sections(app),
        remote: None,
        view: crate::ai::restore::capture_view(app),
        reload: None,
    }
}

/// Each SSH place as its `[[ssh]]` entry, in the order they were added: its folders (those
/// found missing on the server too, so the next start looks again) and its section's expanded
/// folders. A folder the recent remote list would refuse is dropped alone; a place left with no
/// folder or with no valid target is left out.
fn ssh_sections(app: &App) -> Vec<SshSection> {
    app.places
        .all()
        .iter()
        .filter_map(|s| {
            let mut folders = s.ws.on(s.id());
            for m in &s.missing {
                if !folders.contains(m) {
                    folders.push(m.clone());
                }
            }
            // One folder the list would refuse drops that folder only, not its place.
            folders.retain(|f| {
                crate::ssh::remote_recent::Entry::new(&s.target, vec![f.clone()]).is_some()
            });
            let expanded: Vec<PathBuf> = app
                .explorer
                .section(s.id())
                .map(|sec| sec.tree.expanded.iter().cloned().collect())
                .unwrap_or_default();
            SshSection::checked(&s.target, folders, &expanded)
                .map(|e| e.with_server(&s.host, &install_id_hex(&s.install_id)))
        })
        .take(MAX_SSH)
        .collect()
}

/// The terminal tabs the session keeps, in order (their places in
/// [`TerminalLayout::folders`]). SSH sessions are not reopened (nothing is replayed). A server
/// PTY's folder is a server path and its pid a server pid: neither is read nor kept (R24,
/// SEC-R9). An SSH workspace connect's login runs in vr-ide's state folder and belongs to that
/// connect only.
pub(crate) fn kept_terminals(app: &App) -> Vec<usize> {
    app.terminal
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, t)| t.ssh.is_none() && !t.is_remote() && t.connect_login.is_none())
        .map(|(i, _)| i)
        .take(MAX_TERMINALS)
        .collect()
}

/// Caps counts and clamps numbers of a session read from the file (SEC-6). Paths are checked
/// where they are used.
pub fn sanitize(mut s: Session) -> Session {
    // An old file's `[remote]`: that window had no local folder, so the local path fields are
    // empty whatever the file says (SEC-R9), and the section becomes the first SSH entry.
    if let Some(r) = s.remote.take() {
        s.roots.clear();
        s.tabs.clear();
        s.active_tab = 0;
        s.expanded.clear();
        s.terminal.folders.clear();
        s.terminal.active = 0;
        s.terminal.shown = false;
        s.ai.sessions.clear();
        s.view = None;
        s.ssh.insert(
            0,
            SshSection {
                target: r.host,
                folders: r.folders,
                ..Default::default()
            },
        );
    }
    // An entry the recent remote list would refuse (bad target or folders) is dropped; one
    // place per target (SEC-S7), the first kept.
    let mut targets: Vec<String> = Vec::new();
    s.ssh = std::mem::take(&mut s.ssh)
        .into_iter()
        .filter_map(|e| {
            SshSection::checked(&e.target, e.folders, &e.expanded)
                .map(|c| c.with_server(&e.host, &e.install_id))
        })
        .filter(|e| {
            let new = !targets.contains(&e.target);
            targets.push(e.target.clone());
            new
        })
        .take(MAX_SSH)
        .collect();
    s.roots.retain(|p| plain_absolute(p));
    s.roots.truncate(MAX_ROOTS);
    s.tabs.truncate(MAX_TABS);
    for t in &mut s.tabs {
        for n in [&mut t.line, &mut t.column, &mut t.top, &mut t.left] {
            *n = (*n).min(MAX_POSITION);
        }
    }
    s.active_tab = s.active_tab.min(s.tabs.len().saturating_sub(1));
    s.expanded.retain(|p| plain_absolute(p));
    s.expanded.truncate(MAX_EXPANDED);
    let t = &mut s.terminal;
    t.height_percent = t.height_percent.map(|v| v.clamp(10, 90));
    t.width_percent = t.width_percent.map(|v| v.clamp(10, 90));
    t.folders.truncate(MAX_TERMINALS);
    t.active = t.active.min(t.folders.len().saturating_sub(1));
    s.ai = sanitize_ai(s.ai);
    s.view = s.view.take().and_then(TeamView::sanitized);
    let folders = s.terminal.folders.len();
    if let Some(r) = &mut s.reload {
        // One command per local terminal, only those safe to type (a remote window has none).
        r.commands.retain(|c| c.terminal < folders && c.typable());
        r.commands.dedup_by_key(|c| c.terminal);
        r.commands.truncate(MAX_TERMINALS);
        r.kept.retain(|p| plain_absolute(p) && utf8(p));
        r.kept.truncate(MAX_TABS);
        r.skipped = r.skipped.min(MAX_TERMINALS);
    }
    s
}

fn sanitize_ai(mut ai: AiSection) -> AiSection {
    let text_ok = |s: &str| s.chars().count() <= MAX_AI_TEXT && !s.chars().any(char::is_control);
    ai.sessions.retain(|a| {
        text_ok(&a.tool)
            && text_ok(&a.account)
            && text_ok(&a.label)
            && a.folder.to_str().is_some_and(text_ok)
            && plain_absolute(&a.folder)
    });
    ai.sessions.truncate(MAX_AI_SESSIONS);
    for a in &mut ai.sessions {
        if !crate::ai::usage::valid_session_id(&a.session_id) {
            a.session_id.clear();
        }
        // SEC-T9: an unknown kind is an ordinary session.
        if a.kind != AI_KIND_TEAM {
            a.kind.clear();
        }
        if a.kind.is_empty() || crate::ai::run_record::RunId::new(&a.run).is_none() {
            a.run.clear();
        }
    }
    ai.width = ai.width.map(|v| v.clamp(10, 90));
    ai
}

// ---- the file ----------------------------------------------------------------------------

enum Loaded {
    Missing,
    Read(Box<Session>),
    Ignored(&'static str),
    /// Does not parse; `handle` is the file read, for [`keep_bad`].
    Corrupt {
        line: Option<usize>,
        handle: File,
    },
}

/// Reads the session file without following a link or opening anything but a regular file.
fn load(path: &Path) -> Loaded {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Loaded::Missing,
        Err(_) => return Loaded::Ignored("cannot read it"),
    };
    if let Some(reason) = refused(&meta) {
        return Loaded::Ignored(reason);
    }
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let Ok(mut f) = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
    else {
        return Loaded::Ignored("cannot read it");
    };
    match f.metadata() {
        Ok(m) if m.dev() == meta.dev() && m.ino() == meta.ino() => {
            if let Some(reason) = refused(&m) {
                return Loaded::Ignored(reason);
            }
        }
        _ => return Loaded::Ignored("cannot read it"),
    }
    let mut bytes = Vec::new();
    if (&mut f)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Loaded::Ignored("cannot read it");
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Loaded::Ignored("larger than 1 MiB");
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Loaded::Corrupt {
            line: None,
            handle: f,
        };
    };
    match toml::from_str::<Session>(&text) {
        Ok(s) => Loaded::Read(Box::new(s)),
        Err(e) => Loaded::Corrupt {
            line: e.span().map(|r| {
                let end = r.start.min(text.len());
                text.as_bytes()[..end]
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count()
                    + 1
            }),
            handle: f,
        },
    }
}

fn refused(m: &Metadata) -> Option<&'static str> {
    if !m.file_type().is_file() {
        Some("not a regular file")
    } else if m.uid() != rustix::process::getuid().as_raw() {
        Some("not owned by you")
    } else if m.mode() & 0o022 != 0 {
        Some("writable by others")
    } else if m.len() > MAX_BYTES {
        Some("larger than 1 MiB")
    } else {
        None
    }
}

/// Moves the unreadable file aside as [`BAD_FILE`] (0600, replacing an older one).
fn keep_bad(file: &Path, handle: &File) -> io::Result<()> {
    handle.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(file, file.with_file_name(BAD_FILE))
}

/// The exclusive lock of the saving window; `None` when another window holds it.
fn take_lock(dir: &Path) -> io::Result<Option<File>> {
    private_dir(dir)?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(dir.join(LOCK_FILE))?;
    // Someone else's lock file could be held by them forever (or swapped meanwhile).
    let m = f.metadata()?;
    if !m.file_type().is_file() || m.uid() != rustix::process::getuid().as_raw() {
        return Err(io::Error::other("not your own regular file"));
    }
    // A window that ended without dropping its keeper (killed, or exiting) leaves the lock to
    // the kernel's close, and a child it forked just then keeps it until it execs (the
    // descriptor is close-on-exec): a few short retries keep that from looking like another
    // window. A keeper that is dropped unlocks as soon as its queued writes are done (see
    // `Writer`).
    for _ in 0..10 {
        match f.try_lock() {
            Ok(()) => return Ok(Some(f)),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
        }
    }
    Ok(None)
}

/// The session's folder: created 0700 when missing. An existing one must be a real folder
/// (a link there is refused, never followed) owned by the user; group and other bits are
/// removed (other state files may have created it with the umask's mode).
fn private_dir(dir: &Path) -> io::Result<()> {
    create_private_dir(dir)?;
    let check = || -> io::Result<u32> {
        let m = std::fs::symlink_metadata(dir)?;
        if !m.file_type().is_dir() {
            return Err(io::Error::other(format!(
                "{} is not a folder (links are not followed)",
                dir.display()
            )));
        }
        if m.uid() != rustix::process::getuid().as_raw() {
            return Err(io::Error::other(format!(
                "{} is not your own folder",
                dir.display()
            )));
        }
        Ok(m.mode())
    };
    if check()? & 0o077 == 0 {
        return Ok(());
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    if check()? & 0o077 != 0 {
        return Err(io::Error::other(format!(
            "cannot make {} private",
            dir.display()
        )));
    }
    Ok(())
}

/// Atomic, private write: a new 0600 temp file in the same folder, fsync, rename over `file`
/// (a link there is replaced, not followed), then the folder is synced.
fn write_file(file: &Path, body: &[u8]) -> io::Result<()> {
    let dir = file.parent().unwrap_or(Path::new("."));
    private_dir(dir)?;
    let mut n = 0u32;
    let (tmp, mut f) = loop {
        let tmp = dir.join(format!(".{SESSION_FILE}.{}-{n}.tmp", std::process::id()));
        match create_private_file(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(e),
        }
    };
    let done = f
        .write_all(body)
        .and_then(|()| f.sync_all())
        .and_then(|()| std::fs::rename(&tmp, file));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done?;
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Temp files of a write that never finished (the window was killed): with the lock held no
/// other window writes, so every one of them is stale.
fn remove_stale_temps(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!(".{SESSION_FILE}.");
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(&prefix) && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

enum Msg {
    Save(String),
    Flush(Sender<()>),
    /// The session lock, sent first: the writer keeps it until its queue ends.
    Hold(File),
    /// Tests: the writer waits here, as on a hung state folder, until the sender goes.
    #[cfg(test)]
    Pause(mpsc::Receiver<()>),
}

/// Writes off the UI thread, so a slow or hung state folder never holds a frame. It holds the
/// session lock and lets go only when its queue has ended (the keeper is gone), so no write of
/// this window lands after another window took the session.
struct Writer {
    tx: Sender<Msg>,
    /// Closed when the thread has unlocked and ends.
    ended: mpsc::Receiver<()>,
}

impl Writer {
    /// `Err` gives the lock back when no thread could be started.
    fn start(
        file: PathBuf,
        error: Arc<Mutex<Option<SaveError>>>,
        lock: File,
    ) -> Result<Writer, File> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let (end, ended) = mpsc::channel::<()>();
        let started = std::thread::Builder::new()
            .name("vr-session".into())
            .spawn(move || {
                let mut held = None;
                for msg in rx {
                    match msg {
                        Msg::Hold(f) => held = Some(f),
                        Msg::Save(body) => {
                            if let Err(e) = write_file(&file, body.as_bytes()) {
                                set(&error, write_error(&file, &e));
                            }
                        }
                        Msg::Flush(done) => {
                            let _ = done.send(());
                        }
                        #[cfg(test)]
                        Msg::Pause(wait) => {
                            let _ = wait.recv();
                        }
                    }
                }
                if let Some(f) = &held {
                    unlock(f);
                }
                drop(end);
            });
        if started.is_err() {
            return Err(lock);
        }
        match tx.send(Msg::Hold(lock)) {
            Ok(()) => Ok(Writer { tx, ended }),
            Err(mpsc::SendError(Msg::Hold(f))) => Err(f),
            Err(_) => unreachable!("the message sent is a hold"),
        }
    }
}

fn utf8(p: &Path) -> bool {
    p.to_str().is_some()
}

/// Absolute with no `.` or `..` parts.
fn plain_absolute(p: &Path) -> bool {
    p.is_absolute() && normalize(p) == p
}

fn clamp_usize(n: u64, max: usize) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX).min(max)
}

#[cfg(test)]
pub(crate) fn create_private_dir_for_tests(dir: &Path) {
    create_private_dir(dir).unwrap();
}

/// Sends what is open now to the writer without waiting for it.
#[cfg(test)]
pub(crate) fn queue_save_for_tests(app: &mut App) {
    let s = snapshot(app);
    app.session.as_mut().expect("a --session window").send(s);
}

/// The writer stops before its next message, as on a hung state folder, until the returned
/// sender is dropped.
#[cfg(test)]
pub(crate) fn pause_writer_for_tests(app: &App) -> Sender<()> {
    let (go, wait) = mpsc::channel();
    let w = app.session.as_ref().and_then(|k| k.writer.as_ref());
    w.expect("a saving window")
        .tx
        .send(Msg::Pause(wait))
        .unwrap();
    go
}

#[cfg(test)]
pub(crate) fn file_for_tests(app: &App) -> PathBuf {
    app.session
        .as_ref()
        .expect("a --session window")
        .file
        .clone()
}
