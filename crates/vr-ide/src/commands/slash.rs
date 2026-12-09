//! Slash commands of the F1 command window (T20, D258/D263): input that starts with `/` in
//! the palette names one of [`SLASH_COMMANDS`]. The one registry feeds the palette list,
//! `/help` and the table in `docs/commands.md` (a test keeps that table equal to
//! [`docs_table`]).

use std::path::{Path, PathBuf};

use super::dialog::DocRef;
use super::palette;
use super::registry::CmdArgs;
use super::terminal::LineTarget;
use crate::app::App;
use crate::ui::dialog::{DialogWidget, PromptDialog};
use vr_core::place::{At, PlaceId};

/// What a slash command takes after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// Nothing; any text after the name is an error.
    None,
    /// A path, completed from the disk with Tab. `dirs`: only folders are offered.
    Path { required: bool, dirs: bool },
    /// Free text, sent as typed (`/run`).
    Text,
    /// Free text that may be left out (`/ai`: none opens the picker).
    OptionalText,
    /// One of a fixed list.
    Choice(&'static [&'static str]),
    /// Optional: a root of the workspace by name (default: the root of the active file).
    Root,
    /// Optional: the number of a recent workspace (no number: the list is shown).
    Recent,
    /// Optional: the number (or part of the path) of a recently opened file.
    RecentFile,
    /// A language id with a compiled-in grammar.
    Language,
    /// A setting name, then its value.
    Setting,
    /// Optional: an ssh argument line, the words that would follow `ssh ` in a terminal; the
    /// list shows open sessions, recently used lines and the aliases of the ssh config.
    Ssh,
    /// Optional: an ssh target to open as an SSH workspace, or `#n` for a recent remote
    /// workspace; the list shows those and the hosts of the ssh config (R28, AC-R1).
    Remote,
    /// Optional: a saved ssh target to forget; the list shows every target the recent lists
    /// save, once (FT-FORGET).
    RemoteForget,
}

impl ArgKind {
    pub fn required(self) -> bool {
        matches!(
            self,
            ArgKind::Path { required: true, .. }
                | ArgKind::Text
                | ArgKind::Choice(_)
                | ArgKind::Language
                | ArgKind::Setting
        )
    }

    /// An empty argument with Enter takes the highlighted value of the list.
    fn picks_from_list(self) -> bool {
        matches!(
            self,
            ArgKind::Choice(_)
                | ArgKind::Root
                | ArgKind::Recent
                | ArgKind::RecentFile
                | ArgKind::Language
                | ArgKind::Ssh
                | ArgKind::Remote
                | ArgKind::RemoteForget
        )
    }
}

/// One slash command.
#[derive(Debug, Clone, Copy)]
pub struct SlashCommand {
    /// Without the slash; may hold a space ("ws add").
    pub name: &'static str,
    /// Argument hint shown after the name ("<folder>", "[path]"), "" for none.
    pub args: &'static str,
    pub arg: ArgKind,
    pub description: &'static str,
    /// Runs with the trimmed argument (already checked against `arg`). `Err` keeps the window
    /// open with the message under the input.
    pub run: fn(&mut App, &str) -> Result<(), String>,
}

impl SlashCommand {
    /// The description in the language in use (the `slash.<name>` catalog entry; English when a
    /// language has none).
    pub fn describe(&self, lang: crate::i18n::Lang) -> &'static str {
        crate::i18n::slash_description(lang, self.name, self.description)
    }

    /// "/name args" as listed.
    pub fn usage(&self) -> String {
        if self.args.is_empty() {
            format!("/{}", self.name)
        } else {
            format!("/{} {}", self.name, self.args)
        }
    }
}

pub const THEMES: &[&str] = &["synthwave", "dracula", "dark", "light"];
pub const INDENTS: &[&str] = &["2", "4", "tab"];
pub const EOLS: &[&str] = &["lf", "crlf"];

const fn cmd(
    name: &'static str,
    args: &'static str,
    arg: ArgKind,
    description: &'static str,
    run: fn(&mut App, &str) -> Result<(), String>,
) -> SlashCommand {
    SlashCommand {
        name,
        args,
        arg,
        description,
        run,
    }
}

const NO_ARG: ArgKind = ArgKind::None;

/// Every slash command, in the order `/help` and the docs list them.
pub const SLASH_COMMANDS: &[SlashCommand] = &[
    cmd(
        "save-as",
        "[path]",
        ArgKind::Path {
            required: false,
            dirs: false,
        },
        "Save under another name (no path: the Save As prompt)",
        save_as,
    ),
    cmd(
        "reload-file",
        "",
        NO_ARG,
        "Reload the file from disk",
        reload_file,
    ),
    cmd(
        "rename",
        "<name>",
        ArgKind::Text,
        "Rename the file on disk (the tab follows)",
        rename,
    ),
    cmd(
        "copy-path",
        "",
        NO_ARG,
        "Copy the file's full path",
        copy_path,
    ),
    cmd(
        "copy-relpath",
        "",
        NO_ARG,
        "Copy the path within its workspace folder",
        copy_relpath,
    ),
    cmd(
        "recent",
        "[n|name]",
        ArgKind::RecentFile,
        "Open a recent file (no argument: list them)",
        recent,
    ),
    cmd(
        "sort",
        "",
        NO_ARG,
        "Sort the selected lines (none: the file)",
        sort,
    ),
    cmd(
        "unique",
        "",
        NO_ARG,
        "Drop repeated lines (selection or file)",
        unique,
    ),
    cmd(
        "upper",
        "",
        NO_ARG,
        "Upper-case the selection (or the file)",
        upper,
    ),
    cmd(
        "lower",
        "",
        NO_ARG,
        "Lower-case the selection (or the file)",
        lower,
    ),
    cmd(
        "trim",
        "",
        NO_ARG,
        "Drop trailing spaces (selection or file)",
        trim,
    ),
    cmd(
        "indent",
        "2|4|tab",
        ArgKind::Choice(INDENTS),
        "Re-indent; set the file's indent unit",
        indent,
    ),
    cmd(
        "eol",
        "lf|crlf",
        ArgKind::Choice(EOLS),
        "Convert the file's line breaks",
        eol,
    ),
    cmd(
        "lang",
        "en|vi|<id>",
        ArgKind::Language,
        "Interface language (en, vi; kept in settings.toml), or highlight the file as language <id>",
        lang,
    ),
    cmd(
        "term right",
        "",
        NO_ARG,
        "Terminal panel on the right, for this session",
        term_right,
    ),
    cmd(
        "term bottom",
        "",
        NO_ARG,
        "Terminal panel at the bottom, for this session",
        term_bottom,
    ),
    cmd(
        "run",
        "<command>",
        ArgKind::Text,
        "Type the command and Enter into the terminal (opens one)",
        run,
    ),
    cmd(
        "ai",
        "[<tool> [@account]]",
        ArgKind::OptionalText,
        "Start an AI tool of ai_tools in the AI panel (none: pick one); /ai rename <name>, usage, autoswitch on/off",
        ai,
    ),
    cmd(
        "team",
        "[@account]",
        ArgKind::OptionalText,
        "Start the AI team: claude with the ai-dev-team plugin, in the workspace folder; /team board, /team monitor, /team monitor on/off: the Team views and the monitor switch; /team report: the run report; /team update: download the newest ai-dev-team now; /team hangs-up, /team iam-back: type the plugin's command into the active claude tab",
        team,
    ),
    cmd(
        "ssh",
        "[ssh args]",
        ArgKind::Ssh,
        "Open an SSH session, args as after ssh (none: list hosts)",
        ssh,
    ),
    cmd(
        "remote",
        "[host|#n]",
        ArgKind::Remote,
        "Open a folder of an SSH host as this window's workspace (none: list hosts)",
        remote,
    ),
    cmd(
        "remote forget",
        "[host]",
        ArgKind::RemoteForget,
        "Forget a saved SSH target: its recent entries, after a question (none: list them); ~/.ssh is not touched",
        remote_forget,
    ),
    cmd(
        "ws add",
        "<folder>",
        ArgKind::Path {
            required: true,
            dirs: true,
        },
        "Add a folder to the workspace",
        ws_add,
    ),
    cmd(
        "ws remove",
        "[root]",
        ArgKind::Root,
        "Remove a workspace folder (default: the active file's)",
        ws_remove,
    ),
    cmd(
        "ws save",
        "[file]",
        ArgKind::Path {
            required: false,
            dirs: false,
        },
        "Save the workspace folders to a .vr-workspace file",
        ws_save,
    ),
    cmd(
        "ws open",
        "<folder|file>",
        ArgKind::Path {
            required: true,
            dirs: false,
        },
        "Open a folder or a .vr-workspace file as the workspace",
        ws_open,
    ),
    cmd(
        "ws recent",
        "[n]",
        ArgKind::Recent,
        "Open a recent workspace (no number: list them)",
        ws_recent,
    ),
    cmd(
        "theme",
        "synthwave|dracula|dark|light",
        ArgKind::Choice(THEMES),
        "Switch the colour theme for this session",
        theme,
    ),
    cmd(
        "hidden",
        "",
        NO_ARG,
        "Show or hide hidden files in the explorer",
        hidden,
    ),
    cmd(
        "ignored",
        "",
        NO_ARG,
        "Show or hide ignored files in the explorer",
        ignored,
    ),
    cmd(
        "set",
        "<name> <value>",
        ArgKind::Setting,
        "Change a setting for this session",
        set,
    ),
    cmd(
        "config",
        "",
        NO_ARG,
        "Open settings.toml (made when missing)",
        config,
    ),
    cmd(
        "keymap",
        "",
        NO_ARG,
        "Open keymap.toml (made when missing)",
        keymap,
    ),
    cmd(
        "keys",
        "",
        NO_ARG,
        "Show the key table (read-only tab)",
        keys,
    ),
    cmd("help", "", NO_ARG, "List the slash commands", help),
    cmd(
        "reload",
        "",
        NO_ARG,
        "Restart vr-ide; files, terminals and AI sessions reopen, running commands run again",
        reload_ide,
    ),
    cmd("q", "", NO_ARG, "Quit (asks about unsaved files)", quit),
    cmd(
        "q!",
        "",
        NO_ARG,
        "Quit, discarding unsaved changes (copy kept in recovery)",
        quit_discard,
    ),
];

/// The command `input` names (the longest name it starts with, followed by a space or the
/// end) and its trimmed argument.
pub fn lookup(input: &str) -> Option<(&'static SlashCommand, &str)> {
    let body = input.strip_prefix('/')?;
    SLASH_COMMANDS
        .iter()
        .filter(|c| {
            body.strip_prefix(c.name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        })
        .max_by_key(|c| c.name.len())
        .map(|c| (c, body[c.name.len()..].trim()))
}

/// The command `input` names and its trimmed argument checked against the command's
/// [`ArgKind`], or the message to show under the input.
pub fn parse(
    lang: crate::i18n::Lang,
    input: &str,
) -> Result<(&'static SlashCommand, String), String> {
    use crate::i18n::tf;
    let Some((c, arg)) = lookup(input) else {
        let typed = input.trim();
        if typed == "/" {
            return Err(crate::i18n::t(lang, "slash.type_command").to_string());
        }
        return Err(tf(lang, "slash.unknown_command", &[("typed", &typed)]));
    };
    match c.arg {
        ArgKind::None if !arg.is_empty() => {
            Err(tf(lang, "slash.takes_no_arg", &[("name", &c.name)]))
        }
        k if k.required() && arg.is_empty() => Err(tf(
            lang,
            "slash.needs",
            &[("name", &c.name), ("args", &c.args)],
        )),
        ArgKind::Choice(list) if !list.contains(&arg) => Err(tf(
            lang,
            "slash.not_one_of",
            &[("name", &c.name), ("arg", &arg), ("list", &list.join(", "))],
        )),
        _ => Ok((c, arg.to_string())),
    }
}

// ---- list, Tab, Enter -----------------------------------------------------------------------

/// One row of the window in slash mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub detail: String,
    /// The input Tab (or Enter on a partial name) puts in place.
    pub fill: String,
}

/// The command whose argument is being typed: a known name followed by a space.
pub(crate) fn in_argument(input: &str) -> Option<(&'static SlashCommand, &str)> {
    let (c, _) = lookup(input)?;
    let rest = &input[1 + c.name.len()..];
    rest.starts_with(' ').then(|| (c, rest.trim_start()))
}

fn command_row(lang: crate::i18n::Lang, c: &SlashCommand) -> Row {
    let space = if c.arg == ArgKind::None { "" } else { " " };
    Row {
        title: c.usage(),
        detail: c.describe(lang).to_string(),
        fill: format!("/{}{space}", c.name),
    }
}

/// Rows for `input`: the commands whose name starts with what is typed, or, while the
/// argument of a known command is typed, the values Tab can complete (else that command).
pub fn rows(app: &App, input: &str) -> Vec<Row> {
    if let Some((c, arg)) = in_argument(input) {
        let values = candidates(app, c, arg);
        if values.is_empty() {
            return vec![command_row(app.lang(), c)];
        }
        return values
            .into_iter()
            .map(|(value, label)| Row {
                title: label,
                detail: String::new(),
                fill: format!("/{} {value}", c.name),
            })
            .collect();
    }
    let typed = input.strip_prefix('/').unwrap_or(input).trim_start();
    SLASH_COMMANDS
        .iter()
        .filter(|c| c.name.starts_with(typed))
        .map(|c| command_row(app.lang(), c))
        .collect()
}

/// What Enter does with the input.
#[derive(Debug, Clone)]
pub enum Submit {
    /// Run this command with this argument.
    Run(&'static SlashCommand, String),
    /// Put this text in the input (a partial name of a command that needs an argument).
    Fill(String),
    /// Show this message under the input.
    Error(String),
}

/// Enter: a complete command runs; a partial name takes the highlighted command (run when it
/// needs no argument); an empty choice takes the highlighted value.
pub fn submit(lang: crate::i18n::Lang, input: &str, rows: &[Row], selected: usize) -> Submit {
    // A listed choice with nothing typed yet ("/ws recent "): the highlighted value. The ssh
    // list always runs its highlighted row: what was typed is its first row when it is a target.
    if let Some((c, typed)) = in_argument(input)
        && (typed.is_empty()
            || matches!(
                c.arg,
                ArgKind::Ssh | ArgKind::Remote | ArgKind::RemoteForget
            ))
        && c.arg.picks_from_list()
        && let Some(row) = rows.get(selected)
        && let Ok((listed, arg)) = parse(lang, &row.fill)
    {
        // A listed word naming another command (`/remote forget`) goes in the input: Enter on
        // it never runs what was typed as the first command's argument.
        if listed.name != c.name {
            return Submit::Fill(row.fill.clone());
        }
        // A listed ssh line that makes ssh run a local program is put in the input to be
        // read first; Enter on it then runs it (SEC-5).
        if !arg.is_empty()
            && c.arg == ArgKind::Ssh
            && arg != typed.trim()
            && crate::ssh::args::split(&arg, None)
                .ok()
                .and_then(|w| crate::ssh::args::local_command_word(&w))
                .is_some()
        {
            return Submit::Fill(row.fill.clone());
        }
        if !arg.is_empty() {
            return Submit::Run(listed, arg);
        }
    }
    let err = match parse(lang, input) {
        Ok((c, arg)) => return Submit::Run(c, arg),
        Err(e) => e,
    };
    let picks = match lookup(input) {
        // Nothing typed after the slash: no command is guessed.
        None => input.trim() != "/",
        Some((c, arg)) => arg.is_empty() && c.arg.picks_from_list(),
    };
    match rows.get(selected) {
        Some(row) if picks && row.fill != input => match parse(lang, &row.fill) {
            Ok((c, arg)) => Submit::Run(c, arg),
            Err(_) => Submit::Fill(row.fill.clone()),
        },
        _ => Submit::Error(err),
    }
}

/// Values the argument of `kind` can take for the partial `arg`: (value, label).
fn candidates(app: &App, c: &SlashCommand, arg: &str) -> Vec<(String, String)> {
    match c.arg {
        ArgKind::None | ArgKind::Text | ArgKind::OptionalText => Vec::new(),
        ArgKind::Path { dirs, .. } => path_candidates(app, c, arg, dirs),
        ArgKind::Choice(list) => list
            .iter()
            .filter(|v| v.starts_with(arg))
            .map(|v| (v.to_string(), v.to_string()))
            .collect(),
        ArgKind::Root => app
            .workspace
            .roots()
            .iter()
            .filter(|r| r.name.starts_with(arg))
            .filter_map(|r| {
                let label = format!("{}  {}", r.name, r.local_path()?.display());
                Some((r.name.clone(), label))
            })
            .collect(),
        ArgKind::Recent => app
            .recent_workspaces
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| ((i + 1).to_string(), recent_label(i, e)))
            .filter(|(v, _)| v.starts_with(arg))
            .collect(),
        ArgKind::RecentFile => app
            .recent_files
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let n = (i + 1).to_string();
                let shown = app.display_path(p);
                (n.starts_with(arg) || shown.contains(arg))
                    .then(|| (n.clone(), format!("{n}  {shown}")))
            })
            .collect(),
        // The interface languages first (AC-19), then the grammars.
        ArgKind::Language => vr_config::UiLanguage::ALL
            .into_iter()
            .filter(|l| l.id().starts_with(arg))
            .map(|l| {
                let label = format!("{}  {} · {}", l.id(), l.native_name(), app.t("lang.row"));
                (l.id().to_string(), label)
            })
            .chain(
                app.syntax
                    .language_ids()
                    .into_iter()
                    .filter(|id| id.starts_with(arg))
                    .map(|id| (id.clone(), id)),
            )
            .collect(),
        ArgKind::Setting => setting_candidates(app, arg),
        ArgKind::Ssh => {
            let held = app.palette.as_ref().and_then(|p| p.ssh_hosts.as_deref());
            super::ssh::rows(app, arg, held.unwrap_or_default())
        }
        ArgKind::Remote => {
            let held = app.palette.as_ref().and_then(|p| p.ssh_hosts.as_deref());
            super::remote::rows(app, arg, held.unwrap_or_default())
        }
        ArgKind::RemoteForget => super::remote::forget_rows(app, arg),
    }
}

/// `/set`: setting names (with their value now) until a space, then the values a setting of
/// a fixed set takes (true / false, theme names).
fn setting_candidates(app: &App, arg: &str) -> Vec<(String, String)> {
    let Some((name, value)) = arg.split_once(' ') else {
        return vr_config::Settings::names()
            .into_iter()
            .filter(|n| n.starts_with(arg))
            .map(|n| {
                let now = app.settings.value_text(&n).unwrap_or_default();
                (format!("{n} "), format!("{n}  {now}"))
            })
            .collect();
    };
    let value = value.trim_start();
    let choices: &[&str] = match app.settings.value_text(name).as_deref() {
        Some("true" | "false") => &["true", "false"],
        _ if name == "theme" => THEMES,
        _ if name == "language" => &["en", "vi"],
        _ => &[],
    };
    choices
        .iter()
        .filter(|v| v.starts_with(value))
        .map(|v| (format!("{name} {v}"), v.to_string()))
        .collect()
}

fn recent_label(i: usize, e: &vr_config::RecentWorkspace) -> String {
    let what = match &e.file {
        Some(f) => f.display().to_string(),
        None => e
            .roots
            .iter()
            .map(|r| r.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
    };
    format!("{}  {what}", i + 1)
}

/// One folder's entries as path completion needs them: (name, is a folder), sorted by name.
/// The window keeps the last one read while it is open, so typing in the same folder, an
/// index update or a Tab does not read the folder again (a large or slow folder is read once).
/// Keyed by place and folder: a listing of this disk's folder is never served for a server
/// folder of the same path, nor the reverse (SEC-S2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirListing {
    place: PlaceId,
    base: PathBuf,
    entries: Vec<(String, bool)>,
}

impl DirListing {
    fn empty(place: PlaceId, base: &Path) -> DirListing {
        DirListing {
            place,
            base: base.to_path_buf(),
            entries: Vec::new(),
        }
    }

    /// Whether this is the listing of `base` on `place`.
    fn is_of(&self, place: PlaceId, base: &Path) -> bool {
        self.place == place && self.base == base
    }

    /// `base` on SSH place `place`, listed by that place's own file system (one helper call,
    /// bounded like a local read); empty when the place has no connection.
    fn read_on(app: &App, place: PlaceId, base: &Path) -> DirListing {
        #[cfg(test)]
        LISTINGS.with(|c| c.set(c.get() + 1));
        let at = At::new(place, base);
        let nodes = app
            .places
            .fs(place)
            .and_then(|fs| fs.children(&at, &at, true, true).ok())
            .unwrap_or_default();
        let mut entries: Vec<(String, bool)> = nodes
            .into_iter()
            .take(READ_LIMIT)
            .filter_map(|n| {
                let name = n.at.file_name()?.to_str()?.to_string();
                Some((name, n.kind.is_expandable()))
            })
            .collect();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        DirListing {
            place,
            base: base.to_path_buf(),
            entries,
        }
    }

    fn read(base: &Path) -> DirListing {
        #[cfg(test)]
        LISTINGS.with(|c| c.set(c.get() + 1));
        // place: guarded (read_listing, local window only)
        let mut entries: Vec<(String, bool)> = std::fs::read_dir(base)
            .map(|rd| {
                // Bounded (SEC-4): a huge folder is read only up to the cap.
                rd.take(READ_LIMIT)
                    .filter_map(Result::ok)
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        let kind = e.file_type().ok()?;
                        // Only a link costs a stat: it completes like what it points to.
                        let is_dir = if kind.is_symlink() {
                            // place: guarded (read_listing, local window only)
                            std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir())
                        } else {
                            // place: guarded (read_listing, local window only)
                            kind.is_dir()
                        };
                        Some((name, is_dir))
                    })
                    .collect()
            })
            .unwrap_or_default();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        DirListing {
            place: PlaceId::LOCAL,
            base: base.to_path_buf(),
            entries,
        }
    }
}

impl DirListing {
    /// Entries held (at most [`READ_LIMIT`]).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Entries read from one folder at most.
pub const READ_LIMIT: usize = 1000;

/// `dir` is, or is under, the accounts folder: nothing in it is listed, not even names (SEC-16).
pub(crate) fn in_accounts(app: &App, dir: &Path) -> bool {
    // A LOCAL path only: a server path is never asked here (the callers read LOCAL only).
    let state = app
        .ai
        .state_dir
        .clone()
        .unwrap_or_else(vr_config::state_dir);
    // The app's own store is always in the shared list the walks and listings consult.
    crate::ai::accounts::protect(&state);
    vr_core::private::is_private(dir)
}

/// The one way path completion reads a folder `base` of `place`: this disk for LOCAL (never
/// the accounts folder), the server for an SSH place through that place's own file system,
/// never the other place's (SEC-S1).
fn read_listing(app: &App, place: PlaceId, base: &Path) -> DirListing {
    if !place.is_local() {
        return DirListing::read_on(app, place, base);
    }
    if in_accounts(app, base) {
        return DirListing::empty(place, base);
    }
    DirListing::read(base)
}

/// The entries of `dir` on `place` (name, is a folder), read once per window: the listing the
/// window holds when it is for that folder of that place, else read now and held.
pub(crate) fn cached_listing(app: &mut App, place: PlaceId, dir: &Path) -> Vec<(String, bool)> {
    if let Some(l) = app
        .palette
        .as_ref()
        .and_then(|p| p.dir_cache.as_ref())
        .filter(|l| l.is_of(place, dir))
    {
        return l.entries.clone();
    }
    let listing = read_listing(app, place, dir);
    let entries = listing.entries.clone();
    if let Some(p) = &mut app.palette {
        p.dir_cache = Some(listing);
    }
    entries
}

/// Folder reads done by path completion on this thread (tests).
#[cfg(test)]
pub fn dir_listings() -> usize {
    LISTINGS.with(std::cell::Cell::get)
}

#[cfg(test)]
thread_local! {
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Paths listed at most for one Tab.
const PATH_LIMIT: usize = 100;

/// `~` and `~/…` name the home folder, as in a shell.
fn expand_home(arg: &str) -> PathBuf {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    match (arg.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            PathBuf::from(home).join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(arg),
    }
}

/// The folder `/ws add` and `/ws open` take: a path of the place `/ws` names
/// ([`arg_place`]: the window's own workspace, LOCAL).
fn ws_path(app: &App, arg: &str) -> Result<PathBuf, String> {
    resolve_arg_at(app, arg_place(app, "ws"), arg)
}

/// The place the path argument of slash command `name` names, decided by code (USER-13):
/// `/save-as` the active document's ([`super::file::typed_place`]), `/run` the place its
/// line runs on (the active terminal it types into, else a new one's), every other path
/// (`/ws …`) the window's own workspace.
pub(crate) fn arg_place(app: &App, name: &str) -> PlaceId {
    match name {
        "save-as" => super::file::typed_place(app),
        "run" => super::terminal::line_place(app),
        _ => PlaceId::LOCAL,
    }
}

/// The home folder of `place` for `~`: this machine's `$HOME`, or the home a live SSH place's
/// server reported; `None` when it is not known.
pub(crate) fn home_of(app: &App, place: PlaceId) -> Option<PathBuf> {
    if place.is_local() {
        return std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from);
    }
    let live = app.places.ssh(place)?.live()?;
    Some(live.remote.info().home.clone())
}

/// The place of the active file tab ([`super::file::doc_place`]); `None` without one (no tab,
/// or a generated tab such as `/keys`).
fn active_file_place(app: &App) -> Option<PlaceId> {
    let view = app.views.get(app.active)?;
    (app.active < app.docs.len() && view.title.is_none())
        .then(|| super::file::doc_place(app, app.active))
}

/// The shown name of SSH place `place`: `SSH: <target>`, the validated target (SEC-S8).
fn place_name(app: &App, place: PlaceId) -> String {
    let target = app.places.ssh(place).map_or("", |s| s.target.as_str());
    super::explorer::section_title(target)
}

/// The folder a relative path of `place` starts from: the root of the active file when that
/// file is on `place`, else `place`'s first folder, else its home. A file of another place
/// never picks the folder: its path names nothing on `place` (SEC-S1).
pub(crate) fn place_base(app: &App, place: PlaceId) -> PathBuf {
    let on_place = active_file_place(app).is_none_or(|p| p == place);
    if place.is_local() && on_place {
        return app.work_dir();
    }
    let file = app
        .active_doc()
        .and_then(|d| d.path.as_deref())
        .filter(|_| on_place);
    crate::place_jobs::workspace_of(app, place)
        .and_then(|ws| file.and_then(|f| ws.root_of(f)).or_else(|| ws.primary()))
        // place: own-place (the base of a path typed for that same place)
        .and_then(|r| r.on(place))
        .map(Path::to_path_buf)
        .or_else(|| home_of(app, place))
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `arg` typed for `place`, made absolute: `~` is that place's home, a relative path starts
/// from [`place_base`]. Only the text is worked on; nothing is read on either side (SEC-R8).
/// On an SSH place `~user` (another account's home) is refused: the helper resolves no account
/// names, and taking it as a relative name would open a different folder.
pub(crate) fn resolve_arg_at(app: &App, place: PlaceId, arg: &str) -> Result<PathBuf, String> {
    if place.is_local() {
        return Ok(resolve_arg(app, arg));
    }
    if let Some(rest) = arg.strip_prefix('~')
        && !rest.is_empty()
        && !rest.starts_with('/')
    {
        let user = rest.split('/').next().unwrap_or(rest);
        return Err(app.tf(
            "rconnect.tilde_user",
            &[("user", &crate::ui::safe_text::sanitize(user))],
        ));
    }
    let path = match (arg.strip_prefix('~'), home_of(app, place)) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(arg),
    };
    if path.is_absolute() {
        return Ok(crate::workspace::normalize(&path));
    }
    Ok(crate::workspace::normalize(
        &place_base(app, place).join(path),
    ))
}

/// The path `arg` names in the window's own workspace: `~` expanded, relative to the active
/// root, which the active file picks only when it is the window's own (a server file's path
/// never picks a local folder, SEC-S1).
pub fn resolve_arg(app: &App, arg: &str) -> PathBuf {
    let path = expand_home(arg);
    if path.is_absolute() {
        return app.resolve(&path);
    }
    crate::workspace::normalize(&place_base(app, PlaceId::LOCAL).join(path))
}

/// `arg` of a path argument on `place` split into its folder part (up to the last `/`) and the
/// name typed after it, with the folder that part names on `place`.
fn split_path_arg<'a>(app: &App, place: PlaceId, arg: &'a str) -> (&'a str, &'a str, PathBuf) {
    let (dir_part, prefix) = match arg.rfind('/') {
        Some(i) => (&arg[..=i], &arg[i + 1..]),
        None => ("", arg),
    };
    let base = if dir_part.is_empty() {
        place_base(app, place)
    } else {
        // `~user/` on a server names no folder vr-ide can list: nothing is offered.
        resolve_arg_at(app, place, dir_part).unwrap_or_default()
    };
    (dir_part, prefix, base)
}

/// Reads the folder a path argument in `input` completes from, unless the window already
/// holds that folder's listing. Called before the rows are built.
pub fn prepare(app: &mut App, input: &str) {
    // An edited line is a typed line: the folder of the listed line it came from is dropped.
    if let Some(p) = &mut app.palette
        && p.ssh_listed.as_ref().is_some_and(|(t, _)| t != input)
    {
        p.ssh_listed = None;
    }
    let Some((c, arg)) = in_argument(input) else {
        return;
    };
    // The ssh config is read once per window, not per key (and `ssh -G` never, SEC-S4).
    if matches!(c.arg, ArgKind::Ssh | ArgKind::Remote) {
        if app.palette.as_ref().is_some_and(|p| p.ssh_hosts.is_none()) {
            let hosts = app
                .ssh
                .home
                .as_deref()
                .map(crate::ssh::config::hosts)
                .unwrap_or_default();
            if let Some(p) = &mut app.palette {
                p.ssh_hosts = Some(hosts);
            }
        }
        return;
    }
    if !matches!(c.arg, ArgKind::Path { .. }) {
        return;
    }
    let place = arg_place(app, c.name);
    let (_, _, base) = split_path_arg(app, place, arg);
    let held = app
        .palette
        .as_ref()
        .and_then(|p| p.dir_cache.as_ref())
        .is_some_and(|l| l.is_of(place, &base));
    if !held {
        let listing = read_listing(app, place, &base);
        if let Some(p) = &mut app.palette {
            p.dir_cache = Some(listing);
        }
    }
}

/// Entries of the folder part of `arg` whose name starts with the rest; folders end in `/`.
/// Hidden entries only when the typed name starts with a dot.
/// `workspaces`: folders and `.vr-workspace` files only (`/ws open`, as Tab offers them).
fn path_candidates(
    app: &App,
    c: &SlashCommand,
    arg: &str,
    dirs_only: bool,
) -> Vec<(String, String)> {
    let workspaces = c.name == "ws open";
    let place = arg_place(app, c.name);
    let (dir_part, prefix, base) = split_path_arg(app, place, arg);
    let held = app
        .palette
        .as_ref()
        .and_then(|p| p.dir_cache.as_ref())
        .filter(|l| l.is_of(place, &base));
    let read;
    let listing = match held {
        Some(l) => l,
        None => {
            read = read_listing(app, place, &base);
            &read
        }
    };
    listing
        .entries
        .iter()
        .filter(|(name, is_dir)| {
            name.starts_with(prefix)
                && (!name.starts_with('.') || prefix.starts_with('.'))
                && !name.chars().any(crate::ui::safe_text::is_unsafe_char)
                && (*is_dir
                    || !dirs_only && (!workspaces || vr_config::is_workspace_file(Path::new(name))))
        })
        .take(PATH_LIMIT)
        .map(|(name, is_dir)| {
            let slash = if *is_dir { "/" } else { "" };
            let value = format!("{dir_part}{name}{slash}");
            (value.clone(), value)
        })
        .collect()
}

// ---- the window -----------------------------------------------------------------------------

fn window_state(app: &App) -> Option<(String, usize)> {
    app.palette
        .as_ref()
        .map(|p| (p.input.text().to_string(), p.selected))
}

pub(crate) fn set_input(app: &mut App, text: &str) {
    if let Some(p) = &mut app.palette {
        p.input.set(text);
        p.error = None;
    }
    palette::refilter(app);
}

/// A listed ssh line put in the input keeps the folder it brings until the input is edited
/// (SEC-4, SEC-5).
pub(crate) fn remember_listed(app: &mut App, input: &str, picked: Option<(String, PathBuf)>) {
    if let (Some((line, base)), Some(p)) = (picked, &mut app.palette)
        && input.strip_prefix(super::ssh::SLASH) == Some(line.as_str())
    {
        p.ssh_listed = Some((input.to_string(), base));
    }
}

/// Enter in slash mode: runs the command after closing the window; a refused input or a
/// command that fails leaves the window open with the text and the message under it.
pub fn enter(app: &mut App) {
    let Some((text, selected)) = window_state(app) else {
        return;
    };
    prepare(app, &text);
    let picked = super::ssh::picked(app);
    match submit(app.lang(), &text, &rows(app, &text), selected) {
        Submit::Run(c, arg) => {
            palette::close(app);
            // The command guard (SEC-R8, AC-R19): the notice replaces the window.
            if !app.place_allows(crate::place_table::slash(c.name, &arg)) {
                app.dirty = true;
                return;
            }
            app.ssh.picked = picked.clone().filter(|_| c.arg == ArgKind::Ssh);
            let ran = (c.run)(app, &arg);
            app.ssh.picked = None;
            if let Err(e) = ran {
                reopen(app, &text, e);
                remember_listed(app, &text, picked);
            }
            app.dirty = true;
        }
        Submit::Fill(fill) => {
            set_input(app, &fill);
            remember_listed(app, &fill, picked);
        }
        Submit::Error(e) => show_error(app, e),
    }
}

fn show_error(app: &mut App, e: String) {
    if let Some(p) = &mut app.palette {
        p.error = Some(e);
    }
    app.dirty = true;
}

/// The window again with `text` and the message `e` (a command that failed).
fn reopen(app: &mut App, text: &str, e: String) {
    // A dialog the command opened (Save As asking to replace) speaks for itself.
    if app.dialog.is_some() {
        app.error(e);
        return;
    }
    palette::open(app);
    set_input(app, text);
    show_error(app, e);
}

// ---- handlers -------------------------------------------------------------------------------

/// Text for a terminal is one line: a line break or another control byte would run more than
/// what the window showed.
fn one_line(app: &App, name: &str, text: &str) -> Result<(), String> {
    if text.chars().any(char::is_control) {
        return Err(app.tf("slash.one_line", &[("name", &name)]));
    }
    Ok(())
}

fn save_as(app: &mut App, arg: &str) -> Result<(), String> {
    if app.docs.is_empty() {
        return Err(app.t("slash.no_file").into());
    }
    if arg.is_empty() {
        app.run_command("file.save_as", CmdArgs::None);
        return Ok(());
    }
    // The typed path is a file of the document's own place: a server document's is resolved
    // against that server's folders and home, and never looked up on this disk; the remote
    // Save As checks it (SEC-R8, SEC-S1).
    let place = arg_place(app, "save-as");
    let target = resolve_arg_at(app, place, arg)?;
    // place: guarded (LOCAL place only)
    if place.is_local() && target.is_dir() {
        return Err(app.tf("file.is_folder", &[("name", &app.display_path(&target))]));
    }
    // The Save As prompt's own path: an existing file asks before it is replaced, and a
    // refusal reopens that prompt with the message.
    let widget = DialogWidget::Prompt(PromptDialog::new(
        app.t("file.save_as_title"),
        app.t("file.save_as_label"),
        arg,
    ));
    let doc = DocRef::of(app, app.active);
    super::file::answer_save_as(app, widget, doc, &target.to_string_lossy());
    Ok(())
}

fn reload_file(app: &mut App, _: &str) -> Result<(), String> {
    if app.docs.is_empty() {
        return Err(app.t("slash.no_file").into());
    }
    app.run_command("file.reload", CmdArgs::None);
    Ok(())
}

/// D116: the "IDE: Reload" command.
fn reload_ide(app: &mut App, _: &str) -> Result<(), String> {
    app.run_command("ide.reload", CmdArgs::None);
    Ok(())
}

/// `/ssh [ssh args]`: no argument shows the list.
fn ssh(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        palette::open(app);
        set_input(app, super::ssh::SLASH);
        return Ok(());
    }
    super::ssh::connect(app, arg)
}

fn remote(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        palette::open(app);
        set_input(app, super::remote::SLASH);
        return Ok(());
    }
    super::remote::slash(app, arg)
}

/// `/remote forget [host]`: no word shows the saved targets (none saved: the message).
fn remote_forget(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.is_empty() && !super::remote::forget_rows(app, "").is_empty() {
        palette::open(app);
        set_input(app, super::remote::FORGET_SLASH);
        return Ok(());
    }
    super::remote::forget_slash(app, arg)
}

fn term_right(app: &mut App, _: &str) -> Result<(), String> {
    super::terminal::set_position(app, vr_config::TerminalPosition::Right);
    Ok(())
}

fn term_bottom(app: &mut App, _: &str) -> Result<(), String> {
    super::terminal::set_position(app, vr_config::TerminalPosition::Bottom);
    Ok(())
}

/// Only the user's Enter in the window gets here; the text is typed once, as written.
fn run(app: &mut App, line: &str) -> Result<(), String> {
    one_line(app, "run", line)?;
    super::terminal::type_line(app, line, LineTarget::Active)
}

/// `/ai <tool> [@account]` starts a tool of `ai_tools` in the AI panel (D7) as argv, never through
/// a shell (SEC-8); `/ai rename <name>` names the active session (AI: Rename Session); `/ai`
/// alone opens the tool picker, as ctrl+f12 does.
fn ai(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.trim().is_empty() {
        crate::ai::open_picker(app);
        return Ok(());
    }
    one_line(app, "ai", arg)?;
    if let Some(rest) = arg.strip_prefix("rename")
        && (rest.is_empty() || rest.starts_with(' '))
    {
        return crate::ai::rename(app, rest);
    }
    if let Some(rest) = arg.strip_prefix("autoswitch")
        && (rest.is_empty() || rest.starts_with(' '))
    {
        return crate::ai::switch::command(app, rest);
    }
    if let Some(rest) = arg.strip_prefix("usage")
        && (rest.is_empty() || rest.starts_with(' '))
    {
        return crate::ai::usage::show(app, rest);
    }
    crate::ai::open_tool(app, arg)
}

/// `/team [@account]` is "AI: Start Team" (T4a): the account as for `/ai claude`.
fn team(app: &mut App, arg: &str) -> Result<(), String> {
    one_line(app, "team", arg)?;
    // R1: `/team report` rebuilds the run report and opens it; an account named `report` is
    // still reached as `/team @report`.
    if arg.trim() == "report" {
        return crate::ai::run_report::command(app);
    }
    // AW-4: `/team update` is "AI: Update Team Plugin" (an account named `update`: `@update`).
    if arg.trim() == "update" {
        crate::ai::team_update::run(app);
        return Ok(());
    }
    // D-WS2-28: the views the palette does not list. An account named like a word below is
    // still reached as `/team @word`.
    match arg.trim() {
        "board" => {
            app.run_command("team.board", super::registry::CmdArgs::None);
            return Ok(());
        }
        "monitor" => {
            app.run_command("team.monitor", super::registry::CmdArgs::None);
            return Ok(());
        }
        "monitor on" => {
            super::team::monitor_set(app, true);
            return Ok(());
        }
        "monitor off" => {
            super::team::monitor_set(app, false);
            return Ok(());
        }
        w if w.starts_with("monitor ") => {
            return Err(app.t("team.takes").into());
        }
        _ => {}
    }
    // AW-5: shortcuts that type the plugin's command into the active claude tab.
    match arg.trim() {
        "hangs-up" => {
            crate::ai::team_cmds::send(app, crate::ai::team_cmds::Cmd::HangsUp);
            return Ok(());
        }
        "iam-back" => {
            crate::ai::team_cmds::send(app, crate::ai::team_cmds::Cmd::IamBack);
            return Ok(());
        }
        _ => {}
    }
    crate::ai::team_start::start(app, arg)
}

/// The W-1 checks apply: a missing folder, a file, a repeat or a folder nested in (or
/// holding) a root is refused with one message naming that root (D-WS2-2); nothing asks.
fn ws_add(app: &mut App, arg: &str) -> Result<(), String> {
    let path = ws_path(app, arg)?;
    // The checks run off the UI thread (W-2); a slow answer comes later as a notice.
    match app.add_root_checked(&path) {
        Some(Err(e)) => Err(e.message(app.lang())),
        Some(Ok(_)) | None => Ok(()),
    }
}

/// Nothing on disk is touched and no tab is closed (W-1).
fn ws_remove(app: &mut App, arg: &str) -> Result<(), String> {
    let id = if arg.is_empty() {
        // The active file's root only when the file is the window's own: a server file's
        // path never picks a local folder of the same path (SEC-S2).
        if let Some(p) = active_file_place(app).filter(|p| !p.is_local()) {
            return Err(app.tf(
                "slash.ws_remove_other_place",
                &[("place", &place_name(app, p))],
            ));
        }
        app.active_root()
            .ok_or_else(|| app.t("slash.ws_no_folder").to_string())?
            .id
    } else {
        let path = resolve_arg(app, arg);
        app.workspace
            .roots()
            .iter()
            .find(|r| r.name == arg || r.local_path() == Some(path.as_path()))
            .map(|r| r.id)
            .ok_or_else(|| app.tf("slash.ws_remove_none", &[("arg", &arg)]))?
    };
    let root = app.remove_root(id).map_err(|e| e.message(app.lang()))?;
    app.info(app.tf("ws.removed_short", &[("name", &root.name)]));
    Ok(())
}

/// No name: the workspace's own file, replacing only the version opened or saved last (a
/// later change is refused). A name gets the `.vr-workspace` extension when it has none;
/// another existing file is never replaced. `pub(crate)` for the place test past the command
/// guard.
pub(crate) fn ws_save(app: &mut App, arg: &str) -> Result<(), String> {
    let own = app.workspace.file().map(Path::to_path_buf);
    let path = if arg.is_empty() {
        own.clone().ok_or(app.t("slash.ws_no_file"))?
    } else {
        let p = resolve_arg(app, arg);
        if vr_config::is_workspace_file(&p) {
            p
        } else {
            let mut s = p.into_os_string();
            s.push(format!(".{}", vr_config::WORKSPACE_EXT));
            PathBuf::from(s)
        }
    };
    // The file is on the active place's disk: a server's is `NotLocal` before any I/O, also
    // when this runs past the command guard (`/ws save` is local-only).
    let local = At::new(app.active_place(), &path)
        .local()
        .ok_or_else(|| format!("{}: {}", path.display(), vr_core::DocError::NotLocal))?;
    // place: guarded (/ws save is LocalOnly)
    let is_own = own.is_some_and(|f| f == path || path.canonicalize().is_ok_and(|p| p == f));
    // Its own file: only the version read or written last is replaced (D244); a hand edit or
    // another window's save since then is refused, never overwritten.
    let changed = changed_on_disk(app, &path);
    let seen = if is_own {
        Some(
            *app.workspace
                .file_version()
                .ok_or_else(|| changed.clone())?,
        )
    } else {
        None
    };
    app.save_workspace(&local, seen.as_ref()).map_err(|e| {
        if is_own && e.ends_with(&vr_core::DocError::ChangedOnDisk.to_string()) {
            changed
        } else {
            e
        }
    })?;
    app.info(app.tf("slash.ws_saved", &[("path", &path.display())]));
    Ok(())
}

fn changed_on_disk(app: &App, path: &Path) -> String {
    app.tf("slash.ws_changed_on_disk", &[("path", &path.display())])
}

/// A folder replaces the workspace as its only root, a `.vr-workspace` file opens its roots.
/// Open terminals and AI sessions, then unsaved files, ask first ([`App::open_workspace`]).
fn ws_open(app: &mut App, arg: &str) -> Result<(), String> {
    let path = ws_path(app, arg)?;
    // A path of the place `/ws` names: if that is ever a server's, it is `NotLocal` before any
    // read, never opened as a path of this disk.
    let file = At::new(arg_place(app, "ws"), &path)
        .local()
        .ok_or_else(|| format!("{}: {}", path.display(), vr_core::DocError::NotLocal))?;
    // Checked and read off the UI thread (W-2): a FIFO or a dead mount never hangs the window.
    let lang = app.lang();
    app.open_folder_or_workspace(file)
        .map_err(|e| e.message(lang))
}

fn ws_recent(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        palette::open(app);
        set_input(app, "/ws recent ");
        return Ok(());
    }
    let entry = arg
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| app.recent_workspaces.entries.get(i))
        .cloned()
        .ok_or_else(|| app.tf("slash.ws_recent_none", &[("arg", &arg)]))?;
    open_recent_workspace(app, &entry)
}

/// Opens a recent-list entry (`/ws recent n`) in place of the open workspace; its file or
/// folders are read off the UI thread. The welcome screen's row adds them instead
/// ([`App::add_recent_workspace`]).
pub fn open_recent_workspace(
    app: &mut App,
    entry: &vr_config::RecentWorkspace,
) -> Result<(), String> {
    // Recent workspaces are folders of this disk (SEC-R8): refused in a remote window here too.
    if !app.place_allows(crate::place_table::RECENT_WORKSPACES) {
        return Ok(());
    }
    let lang = app.lang();
    app.open_workspace_from(entry.file.clone(), entry.roots.clone())
        .map_err(|e| e.message(lang))
}

fn theme(app: &mut App, name: &str) -> Result<(), String> {
    app.settings.theme = name.to_string();
    app.info(app.tf("slash.theme_session", &[("name", &name)]));
    Ok(())
}

fn hidden(app: &mut App, _: &str) -> Result<(), String> {
    app.run_command("explorer.toggle_hidden", CmdArgs::None);
    Ok(())
}

fn ignored(app: &mut App, _: &str) -> Result<(), String> {
    app.run_command("explorer.toggle_ignored", CmdArgs::None);
    Ok(())
}

fn help(app: &mut App, _: &str) -> Result<(), String> {
    palette::open(app);
    set_input(app, "/");
    Ok(())
}

fn quit(app: &mut App, _: &str) -> Result<(), String> {
    app.run_command("app.quit", CmdArgs::None);
    Ok(())
}

/// Quits without the unsaved-files question; the buffers go to the recovery folder first
/// (D57) and nothing is discarded when that write fails. Running terminals and a running
/// project replace still ask or refuse, as for `/q`; their Quit anyway still discards.
fn quit_discard(app: &mut App, _: &str) -> Result<(), String> {
    super::app::quit_discarding(app);
    Ok(())
}

// ---- phase 2: file extras (T20b) --------------------------------------------------------------

/// The active tab's file, or why there is none.
fn active_file(app: &App) -> Result<PathBuf, String> {
    let doc = app.active_doc().ok_or(app.t("slash.no_file"))?;
    doc.path
        .clone()
        .ok_or_else(|| app.t("slash.no_name_yet").to_string())
}

/// The explorer's rename (same checks, open tabs follow) for the active file, on that file's
/// own place, in the workspace folder of that place that holds it: a server file is renamed
/// on its server, never the local file of the same path (SEC-S1).
fn rename(app: &mut App, name: &str) -> Result<(), String> {
    let path = active_file(app)?;
    let place = active_file_place(app).unwrap_or(PlaceId::LOCAL);
    let root = crate::place_jobs::workspace_of(app, place)
        .and_then(|ws| ws.root_of(&path))
        // place: own-place (the rename runs on that same place's file system)
        .and_then(|r| r.on(place))
        .map(Path::to_path_buf)
        .ok_or_else(|| app.tf("slash.rename_outside", &[("path", &path.display())]))?;
    // `rename_in_at` moves the recent-files entry too (LOCAL's files only).
    if let Some(to) = super::explorer::rename_in_at(app, place, &root, &path, name)? {
        let shown = super::explorer::shown_in(app, place, &to);
        app.info(app.tf("slash.renamed", &[("name", &shown)]));
    }
    Ok(())
}

fn copy_text(app: &mut App, text: String) -> Result<(), String> {
    app.clipboard.set(&text).map_err(|e| {
        app.tf(
            "slash.clipboard",
            &[("error", &crate::clipboard::error_text(app.lang(), &e))],
        )
    })?;
    app.info(app.tf("slash.copied", &[("text", &text)]));
    Ok(())
}

fn copy_path(app: &mut App, _: &str) -> Result<(), String> {
    let path = active_file(app)?;
    copy_text(app, path.display().to_string())
}

/// Relative to the workspace folder holding the file (with several roots, its own root), among
/// the folders of the file's own place: a server file never takes a local root's path.
fn copy_relpath(app: &mut App, _: &str) -> Result<(), String> {
    let path = active_file(app)?;
    let place = active_file_place(app).unwrap_or(PlaceId::LOCAL);
    let rel = crate::place_jobs::workspace_of(app, place)
        .and_then(|ws| ws.root_of(&path))
        // place: own-place (the file's path relative to its own place's folder; text only)
        .and_then(|r| path.strip_prefix(r.on(place)?).ok())
        .map(|p| p.display().to_string())
        .ok_or_else(|| app.tf("slash.not_in_root", &[("path", &path.display())]))?;
    copy_text(app, rel)
}

/// No argument: the window lists the recent files; a number opens that entry, other text the
/// newest entry whose shown path contains it.
fn recent(app: &mut App, arg: &str) -> Result<(), String> {
    if arg.is_empty() {
        palette::open(app);
        set_input(app, "/recent ");
        return Ok(());
    }
    let entries = &app.recent_files.entries;
    let picked = match arg.parse::<usize>() {
        Ok(n) => n.checked_sub(1).and_then(|i| entries.get(i)),
        Err(_) => entries.iter().find(|p| app.display_path(p).contains(arg)),
    }
    .cloned()
    .ok_or_else(|| format!("/recent: no recent file {arg}"))?;
    app.open_path(&picked).map_err(|e| e.to_string())?;
    app.focus = crate::app::Focus::Editor;
    Ok(())
}

// ---- phase 2: text commands -----------------------------------------------------------------

/// Runs `f` on the active buffer when it may be edited (edit mode, not read-only: else
/// `editable_doc` shows why and nothing changes). `f` returns whether the text changed.
fn edit_text(
    app: &mut App,
    name: &str,
    f: impl FnOnce(&mut vr_core::Document) -> bool,
) -> Result<(), String> {
    if app.docs.is_empty() {
        return Err(app.t("slash.no_file").into());
    }
    let Some(doc) = app.editable_doc() else {
        return Ok(());
    };
    if !f(doc) {
        app.info(app.tf("slash.nothing_to_change", &[("name", &name)]));
    }
    Ok(())
}

fn sort(app: &mut App, _: &str) -> Result<(), String> {
    edit_text(app, "sort", |d| {
        vr_core::edit_ops::rewrite_lines(&mut d.buffer, |mut lines| {
            lines.sort();
            lines
        })
    })
}

/// Keeps the first of equal lines, wherever the others are.
fn unique(app: &mut App, _: &str) -> Result<(), String> {
    edit_text(app, "unique", |d| {
        vr_core::edit_ops::rewrite_lines(&mut d.buffer, |lines| {
            let mut seen = std::collections::HashSet::new();
            lines
                .into_iter()
                .filter(|l| seen.insert(l.clone()))
                .collect()
        })
    })
}

fn upper(app: &mut App, _: &str) -> Result<(), String> {
    edit_text(app, "upper", |d| {
        vr_core::edit_ops::rewrite_selection(&mut d.buffer, str::to_uppercase)
    })
}

fn lower(app: &mut App, _: &str) -> Result<(), String> {
    edit_text(app, "lower", |d| {
        vr_core::edit_ops::rewrite_selection(&mut d.buffer, str::to_lowercase)
    })
}

/// Trailing spaces and tabs of each line.
fn trim(app: &mut App, _: &str) -> Result<(), String> {
    edit_text(app, "trim", |d| {
        vr_core::edit_ops::rewrite_lines(&mut d.buffer, |lines| {
            lines
                .into_iter()
                .map(|l| l.trim_end_matches([' ', '\t']).to_string())
                .collect()
        })
    })
}

/// Display columns of `lead` (spaces and tabs) with tab stops every `tab_width`.
fn lead_cols(lead: &str, tab_width: usize) -> usize {
    lead.chars().fold(0, |cols, c| {
        if c == '\t' {
            (cols / tab_width + 1) * tab_width
        } else {
            cols + 1
        }
    })
}

/// The indent step of the whole document in columns: the most common increase between the
/// indents of consecutive lines (the smaller one on a tie). Blank lines and block-comment
/// continuations (` * text`, ` */`) are skipped, and 1-column increases count only when there
/// are no others, so a doc comment's lead or an aligned line cannot turn every column into
/// a level. `fallback` when no line is indented deeper than the one before it.
fn indent_step(rope: &ropey::Rope, tw: usize, fallback: usize) -> usize {
    let mut counts = std::collections::BTreeMap::<usize, usize>::new();
    let mut prev: Option<usize> = None;
    for line in rope.lines() {
        let line: std::borrow::Cow<str> = line.into();
        let body = line.trim_start_matches([' ', '\t']);
        let body = body.trim_end_matches(['\r', '\n']);
        if body.is_empty() || body.starts_with('*') {
            continue;
        }
        let cols = lead_cols(
            &line[..line.len() - line.trim_start_matches([' ', '\t']).len()],
            tw,
        );
        if let Some(p) = prev.filter(|p| cols > *p) {
            *counts.entry(cols - p).or_default() += 1;
        }
        prev = Some(cols);
    }
    let best = |wide: bool| {
        counts
            .iter()
            .filter(|(d, _)| (**d > 1) == wide)
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(d, _)| *d)
    };
    best(true).or_else(|| best(false)).unwrap_or(fallback)
}

/// Re-indents the lines (selection or file) by the document's indent step ([`indent_step`],
/// taken from the whole file even for a selection, so selected lines keep their level
/// against the rest). Each step becomes the new unit; columns left over stay as spaces. The
/// new unit is the file's indent unit from now on.
fn indent(app: &mut App, arg: &str) -> Result<(), String> {
    let unit = match arg {
        "2" => "  ",
        "4" => "    ",
        _ => "\t",
    };
    edit_text(app, "indent", |d| {
        let opts = d.buffer.options().clone();
        let tw = opts.tab_width.max(1);
        let step = indent_step(d.buffer.text(), tw, lead_cols(&opts.indent_unit, tw).max(1));
        let changed = vr_core::edit_ops::rewrite_lines(&mut d.buffer, |lines| {
            lines
                .into_iter()
                .map(|l| {
                    let body = l.trim_start_matches([' ', '\t']);
                    if body.is_empty() {
                        return l;
                    }
                    let cols = lead_cols(&l[..l.len() - body.len()], tw);
                    format!(
                        "{}{}{body}",
                        unit.repeat(cols / step),
                        " ".repeat(cols % step)
                    )
                })
                .collect()
        });
        d.buffer.set_options(vr_core::BufferOptions {
            tab_width: opts.tab_width,
            indent_unit: unit.to_string(),
        });
        changed || opts.indent_unit != unit
    })
}

/// Every line break becomes LF or CRLF; the file is changed (saved with them).
fn eol(app: &mut App, arg: &str) -> Result<(), String> {
    use vr_core::document::LineEnding;
    let (ending, name) = if arg == "crlf" {
        (LineEnding::CrLf, "CRLF")
    } else {
        (LineEnding::Lf, "LF")
    };
    let mut already = false;
    let mut no_breaks = false;
    edit_text(app, "eol", |d| {
        let changed = vr_core::edit_ops::convert_line_breaks(&mut d.buffer, ending.as_str());
        no_breaks = d.buffer.text().len_lines() == 1;
        already = !changed && !no_breaks && d.line_ending == ending;
        d.line_ending = ending;
        // Nothing to report as "nothing to change": the notices below say more.
        true
    })?;
    if no_breaks {
        app.info(app.tf("slash.eol_none", &[("name", &name)]));
    } else if already {
        app.info(app.tf("slash.eol_already", &[("name", &name)]));
    }
    Ok(())
}

/// `/lang en|vi`: the interface language; any other id: the active file's grammar. Works in
/// read mode too: the text does not change.
fn lang(app: &mut App, id: &str) -> Result<(), String> {
    if let Some(to) = vr_config::UiLanguage::from_id(id) {
        interface_language(app, to);
        return Ok(());
    }
    if app.docs.is_empty() {
        return Err(app.t("slash.no_file").into());
    }
    if !app.syntax.set_language(app.active, id) {
        return Err(app.tf("lang.no_language", &[("id", &id)]));
    }
    app.sync_syntax();
    app.info(app.tf("slash.highlighted", &[("id", &id)]));
    Ok(())
}

/// Switches the interface text to `to` at once (every frame reads `settings.language`) and
/// writes `language` into settings.toml so the next start keeps it (AC-19). A file that cannot
/// be written leaves the switch for this session and says why.
fn interface_language(app: &mut App, to: vr_config::UiLanguage) {
    let name = to.native_name();
    if app.settings.language == to && app.settings_file.language == to {
        app.info(app.tf("lang.already", &[("name", &name)]));
        return;
    }
    let mut new = app.settings.clone();
    new.language = to;
    apply_settings(app, new);
    app.dirty = true;
    let saved = match &app.config_dir {
        Some(dir) => app
            .settings
            .save_value(&dir.join(crate::config_reload::SETTINGS_FILE), "language")
            .map_err(|e| save_error_text(app, &e)),
        None => Err(app.t("lang.err_no_config_dir").to_string()),
    };
    match saved {
        Ok(()) => {
            // The file now says `to`: the watcher's event for this write applies nothing.
            app.settings_file.language = to;
            app.info(app.tf("lang.switched", &[("name", &name)]));
        }
        Err(e) => app.warn(app.tf("lang.session_only", &[("name", &name), ("error", &e)])),
    }
}

/// The reason a settings write failed, in the interface language.
fn save_error_text(app: &App, e: &vr_config::SaveError) -> String {
    use vr_config::SaveError;
    match e {
        SaveError::UnknownSetting(key) => app.tf("lang.err_unknown", &[("key", key)]),
        SaveError::Io { path, error } => app.tf("lang.err_io", &[("path", path), ("error", error)]),
        SaveError::Broken { path, detail } => {
            app.tf("lang.err_broken", &[("path", path), ("detail", detail)])
        }
        SaveError::CouldNotPlace { path, key } => {
            app.tf("lang.err_place", &[("path", path), ("key", key)])
        }
    }
}

// ---- phase 2: settings ----------------------------------------------------------------------

/// The setting changes for this session only; settings.toml is not written.
fn set(app: &mut App, arg: &str) -> Result<(), String> {
    let (name, value) = arg
        .split_once(char::is_whitespace)
        .map_or((arg, ""), |(n, v)| (n, v.trim()));
    let new = app.settings.with_value(name, value)?;
    if name == "theme" && !THEMES.contains(&new.theme.as_str()) {
        return Err(app.tf(
            "slash.theme_not_one_of",
            &[("theme", &new.theme), ("themes", &THEMES.join(", "))],
        ));
    }
    apply_settings(app, new);
    let now = app.settings.value_text(name).unwrap_or_default();
    app.info(app.tf("slash.set_session", &[("name", &name), ("now", &now)]));
    Ok(())
}

/// Puts `new` in place and brings what reads settings only at startup in step, for the keys
/// that changed only: the open files' tab width (and their indent unit unless `/indent` set
/// their own), the explorer's hidden / ignored toggles and the terminal panel's height, width
/// and position. A key that did not change leaves the current view alone (ctrl+h, terminal
/// grow / shrink, ctrl+f7).
/// `scrollback` and `max_highlight_bytes` apply to terminals and files opened from now on.
pub(crate) fn apply_settings(app: &mut App, new: vr_config::Settings) {
    let before = app.buffer_options();
    let old = std::mem::replace(&mut app.settings, new);
    let after = app.buffer_options();
    if before != after {
        for doc in &mut app.docs {
            let mut o = doc.buffer.options().clone();
            o.tab_width = after.tab_width;
            if o.indent_unit == before.indent_unit {
                o.indent_unit = after.indent_unit.clone();
            }
            doc.buffer.set_options(o);
        }
    }
    let new = &app.settings;
    let hidden =
        old.show_hidden != new.show_hidden && app.explorer.tree.show_hidden() != new.show_hidden;
    let ignored = old.show_ignored != new.show_ignored
        && app.explorer.tree.show_ignored() != new.show_ignored;
    if old.terminal_height_percent != new.terminal_height_percent {
        app.terminal.height_percent = new.terminal_height_percent;
    }
    if old.terminal_width_percent != new.terminal_width_percent {
        app.terminal.width_percent = new.terminal_width_percent;
        app.terminal.width_cols = None;
    }
    if old.ai_width_percent != new.ai_width_percent {
        app.ai.width_percent = new.ai_width_percent;
        app.ai.width_cols = None;
        app.dirty = true;
    }
    if old.terminal_position != new.terminal_position {
        app.terminal.position = new.terminal_position;
        app.dirty = true;
    }
    if old.language != new.language {
        refresh_keys_tab(app);
    }
    if hidden {
        app.run_command("explorer.toggle_hidden", CmdArgs::None);
    }
    if ignored {
        app.run_command("explorer.toggle_ignored", CmdArgs::None);
    }
}

/// Opens the user file `name` of the configuration folder, first writing it from the
/// built-in defaults (every line commented out) when it does not exist.
fn open_user_file(app: &mut App, name: &str, defaults: &str) -> Result<(), String> {
    let dir = app
        .config_dir
        .clone()
        .ok_or(app.t("lang.err_no_config_dir"))?;
    let path = dir.join(name);
    // place: local-state (config folder)
    if path.symlink_metadata().is_err() {
        // place: local-state (config folder)
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // A folder made just now was not there to watch at start (T24 live reload).
        app.watch_config_files();
        // place: local-state (config folder)
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| {
                use std::io::Write;
                f.write_all(vr_config::user_file_template(defaults).as_bytes())
            });
        match made {
            Ok(()) => app.info(app.tf("slash.made_default", &[("path", &path.display())])),
            // Made meanwhile (another vr-ide): open that one.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    app.open_path(&path).map_err(|e| e.to_string())?;
    app.focus = crate::app::Focus::Editor;
    app.info(app.tf("slash.applied_on_save", &[("name", &name)]));
    Ok(())
}

fn config(app: &mut App, _: &str) -> Result<(), String> {
    open_user_file(app, "settings.toml", vr_config::DEFAULT_SETTINGS)
}

fn keymap(app: &mut App, _: &str) -> Result<(), String> {
    open_user_file(app, "keymap.toml", vr_config::DEFAULT_KEYMAP)
}

const KEYS_TITLE: &str = "keys";

/// The key table of the keymap in use: context, key, command, title; keys a terminal without
/// the kitty protocol does not send are marked.
pub fn key_table(app: &App) -> String {
    let rows: Vec<[String; 4]> = app
        .keymap
        .bindings()
        .map(|(ctx, k, cmd)| {
            let title = super::registry::find(cmd).map_or("", |c| app.cmd_title(c));
            let note = if crate::event_loop::legacy_unreachable(k) {
                app.t("slash.keys_kitty")
            } else {
                ""
            };
            [
                ctx.to_string(),
                k.to_string(),
                cmd.to_string(),
                format!("{title}{note}"),
            ]
        })
        .collect();
    let head = [
        app.t("slash.keys_context"),
        app.t("slash.keys_key"),
        app.t("slash.keys_command"),
        app.t("slash.keys_title"),
    ]
    .map(String::from);
    let width = |i: usize| {
        rows.iter()
            .chain(std::iter::once(&head))
            .map(|r| r[i].chars().count())
            .max()
            .unwrap_or(0)
    };
    let (w0, w1, w2) = (width(0), width(1), width(2));
    let mut out = app.t("slash.keys_heading").to_string();
    out.push_str("\n\n");
    for r in std::iter::once(&head).chain(rows.iter()) {
        let line = format!("{:w0$}  {:w1$}  {:w2$}  {}", r[0], r[1], r[2], r[3]);
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// Writes the key table again into an open `/keys` tab, so a language change reaches it.
fn refresh_keys_tab(app: &mut App) {
    let table = key_table(app);
    if let Some(i) = app.views.iter().position(|v| v.title == Some(KEYS_TITLE)) {
        app.docs[i].buffer = vr_core::Buffer::from_str(&table);
    }
}

/// A read-only tab without a file holding [`key_table`]; a second `/keys` shows it again.
fn keys(app: &mut App, _: &str) -> Result<(), String> {
    let table = key_table(app);
    if let Some(i) = app.views.iter().position(|v| v.title == Some(KEYS_TITLE)) {
        app.set_active(i);
    } else {
        let mut doc = vr_core::Document::untitled();
        doc.buffer = vr_core::Buffer::from_str(&table);
        doc.read_only = true;
        app.docs.push(doc);
        app.views.push(crate::app::View {
            follow_cursor: true,
            title: Some(KEYS_TITLE),
            ..Default::default()
        });
        app.set_active(app.docs.len() - 1);
    }
    app.focus = crate::app::Focus::Editor;
    Ok(())
}

/// The markdown table of `docs/commands.md`.
pub fn docs_table() -> String {
    let mut out = String::from("| Command | What it does |\n|---|---|\n");
    for c in SLASH_COMMANDS {
        // A `|` inside a table cell must be escaped, even in code.
        let usage = c.usage().replace('|', "\\|");
        out.push_str(&format!("| `{usage}` | {} |\n", c.description));
    }
    out
}
