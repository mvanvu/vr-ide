//! The workspace grant (P4-6; spec Track T item 12, AC-T13, AC-T14; D130–D132, D140–D143): a
//! local claude session vr-ide starts may read and edit every open local workspace root of its
//! window without a prompt, and loses a root the moment it leaves the workspace. vr-ide code
//! does all of it; nothing is asked of the model:
//!
//! 1. Start ([`for_session`], [`start_args`], [`allow_rules`], [`hook_entry`]): claude gets
//!    `--add-dir <root>` per grantable local root, before `--settings <file>` (a flag with one
//!    value, so claude's variadic `--add-dir` ends there whatever follows); the one
//!    code-written settings file (P4-2c) gets `Read(//<root>/**)` and `Edit(//<root>/**)`
//!    allows (claude's docs: Read rules cover Glob and Grep, Edit rules every tool that edits
//!    files) and a PreToolUse hook, `vr-ide hook-roots <roots file>`. No permission mode is set
//!    (D141): claude's own mode applies, so shell commands keep their prompts. Not granted:
//!    the native team leader (D142, SEC-O9), a claude older than [`MIN_CLAUDE`] (its hook
//!    failures do not block, one notice), and a root that is `$HOME`, holds vr-ide's state or
//!    config folder, or has a line break (D143).
//! 2. The roots file `<state>/ai-usage/<stem>.roots` (0600, next to the settings file, gone
//!    with it): the current roots, the ones taken back from this session, vr-ide's own
//!    folders, and the folder vr-ide started the session in (its working folder at start, as
//!    code knew it; never the folder the session later changes to). vr-ide rewrites it
//!    atomically on every root change ([`sync`]); one it cannot rewrite is removed, which
//!    makes the hook refuse every call it checks (fail closed). A session that lost a root it
//!    was started with, or its file, is restarted on its conversation at its next idle point
//!    ([`super::restart`]), so its argv and allows no longer name that root.
//! 3. The hook ([`run_hook`], [`decide`]) on every file tool and every shell command
//!    (Bash, PowerShell, Monitor): a path in a taken-back root and in no current root and not
//!    in the session's start folder is denied (exit 2, the reason on stderr: claude's docs say
//!    this blocks the call before its permission rules); so is a write into vr-ide's own state
//!    or config folder, also inside the start folder; a `.claude` path inside a current root is
//!    "ask" for the edit tools; the rest is left to claude's own rules. A file path is checked
//!    as written, with `..` folded, and with every link resolved (a link from the start folder
//!    into a taken-back root is that root's); a command is split into shell words and every
//!    word that can name a path is checked the same way, globs included. Input or a roots file
//!    it cannot read, a panic, or no answer within [`WATCHDOG`] refuses the call.
//!
//! The start folder (D-WS2-34): a session may always read and write everything in the folder
//! it was started in, even after that folder or a folder in it leaves the workspace. A folder
//! and one nested in it are never roots together (the workspace refuses it), so a worktree
//! below the session's folder is a root only while that folder is not; taking the worktree
//! back must not lock the session out of its own folder.
//!
//! A remote window's sessions run on the server and never get any of it (D131).

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use rustix::fs::{FileType, Mode, OFlags};
use serde_json::{Value, json};
use vr_config::AiTool;

use crate::app::App;

/// The tools the hook checks; claude runs it for these only.
pub const TOOLS: [&str; 10] = [
    "Read",
    "Glob",
    "Grep",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Bash",
    "PowerShell",
    "Monitor",
];
/// The tools of [`TOOLS`] that change files.
const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];
/// The tools of [`TOOLS`] that run a command.
const SHELL_TOOLS: [&str; 3] = ["Bash", "PowerShell", "Monitor"];
/// The PreToolUse matcher naming [`TOOLS`] (claude: a `|` list of exact names).
pub const MATCHER: &str =
    "Read|Glob|Grep|Edit|Write|MultiEdit|NotebookEdit|Bash|PowerShell|Monitor";
/// Seconds claude gives the hook; a timeout blocks the call (`onFailure: "block"`).
pub const HOOK_TIMEOUT: u64 = 10;
/// The hook refuses the call itself when it has not answered by then, well before claude's
/// [`HOOK_TIMEOUT`] (a claude that ignores `onFailure` lets a timed-out call go ahead).
pub const WATCHDOG: Duration = Duration::from_secs(5);
/// The first claude whose `onFailure: "block"` makes a hook that crashes, hangs or cannot
/// start block the call (claude's hooks docs: "Requires Claude Code v2.1.295 or later").
pub const MIN_CLAUDE: (u32, u32, u32) = (2, 1, 295);
/// The roots file's name ends so (the stem is the settings file's).
pub const ROOTS_EXT: &str = ".roots";
/// Bytes of the hook's input read at most.
pub const INPUT_MAX: u64 = 1024 * 1024;
/// Bytes of a roots file read at most.
pub const FILE_MAX: u64 = 1024 * 1024;
/// Distinct paths one command may name before the hook gives up on it (refused).
pub const SHELL_PATHS_MAX: usize = 20_000;
/// Links followed while resolving one path, at most (Linux's own limit).
const HOPS_MAX: u32 = 40;
const HEADER: &str = "vr-ide-roots 1";
const END: &str = "end";

/// What claude is told when a call reaches into a folder taken back from the session.
pub const REVOKED: &str = "vr-ide: this folder was removed from the workspace, so this session \
    no longer has access to it. Do not try another way in; work in the open workspace folders.";
/// What claude is told when the hook cannot check a call (fail closed).
pub const BROKEN: &str = "vr-ide: the workspace access check could not read this call or the \
    session's folder list, so the call is refused.";
/// What claude is told when a call would change vr-ide's own state or settings.
pub const OWN: &str = "vr-ide: this path is in vr-ide's own state or settings folder, which AI \
    sessions may not change.";
/// Why a `.claude` path is put to the user.
pub const PROTECTED: &str = "vr-ide never pre-approves files under .claude/: the user decides.";

/// The current roots of a session, the ones taken back from it, vr-ide's own folders (`own`,
/// no writes) with the parts of them sessions use (`exempt`: claude's account folders, the
/// plugin snapshots), and the folder the session was started in (`start_dir`: never taken
/// back).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Roots {
    pub current: Vec<PathBuf>,
    pub revoked: Vec<PathBuf>,
    pub own: Vec<PathBuf>,
    pub exempt: Vec<PathBuf>,
    pub start_dir: Option<PathBuf>,
}

/// The hook's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// No opinion: claude's own rules decide.
    Silent,
    /// Put the call to the user.
    Ask(&'static str),
    /// Refuse the call.
    Deny(&'static str),
}

/// What a new session is granted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Grant {
    /// The roots given at start (`--add-dir`, allows).
    pub roots: Vec<PathBuf>,
    /// vr-ide's own folders and their exempt parts ([`Roots`]).
    pub own: Vec<PathBuf>,
    pub exempt: Vec<PathBuf>,
    /// The folder the session is started in ([`Roots::start_dir`]).
    pub start_dir: Option<PathBuf>,
}

// ---- start --------------------------------------------------------------------------------------

/// vr-ide's own folders (`state`, `config`) and the parts of the state folder sessions use:
/// each account's claude folder (claude keeps its memory there) and the plugin snapshots
/// (sessions run their scripts).
pub fn own_folders(state: Option<&Path>, config: Option<&Path>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let own: Vec<PathBuf> = [state, config]
        .into_iter()
        .flatten()
        .filter(|p| p.is_absolute())
        .map(Path::to_path_buf)
        .collect();
    let exempt = state
        .filter(|p| p.is_absolute())
        .map(|s| {
            vec![
                s.join(super::accounts::ACCOUNTS_DIR),
                s.join(super::team::TEAM_DIR).join(super::plugin_src::SNAP),
            ]
        })
        .unwrap_or_default();
    (own, exempt)
}

/// `root` may be granted (D143): absolute, no line break (the roots file could not name it),
/// not `home`, and holding none of `own` (vr-ide's state and config folders), each compared as
/// written and resolved.
pub fn grantable(root: &Path, home: Option<&Path>, own: &[PathBuf]) -> bool {
    if !root.is_absolute() || root.as_os_str().as_bytes().contains(&b'\n') {
        return false;
    }
    let forms = forms_of(&[root.to_path_buf()]);
    let is_home = home.filter(|h| h.is_absolute()).is_some_and(|h| {
        forms_of(&[h.to_path_buf()])
            .iter()
            .any(|h| forms.contains(h))
    });
    let holds_own = forms_of(own)
        .iter()
        .any(|o| forms.iter().any(|r| o.starts_with(r)));
    !is_home && !holds_own
}

/// The local roots of the window's workspace that may be granted (`App.workspace` holds
/// LOCAL's folders only; an SSH place's folders are never granted).
pub fn local_roots(app: &App) -> Vec<PathBuf> {
    let (own, _) = own_folders(app.ai.state_dir.as_deref(), app.config_dir.as_deref());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    app.workspace
        .roots()
        .iter()
        .filter_map(|r| r.local())
        .map(|l| l.as_path().to_path_buf())
        .filter(|p| grantable(p, home.as_deref(), &own))
        .collect()
}

/// What a new session of `tool` started in the folder `start_dir` (the working folder vr-ide
/// gives the process) is granted, or `None` when it gets no grant: the setting is off or the
/// tool is not claude. Only a local session's start asks (`ai::start_program` refuses another
/// place first).
pub fn for_session(app: &App, tool: &AiTool, start_dir: &Path) -> Option<Grant> {
    if !app.settings.ai_edit_all_workspaces || tool.name != super::spawn::TEAM_TOOL {
        return None;
    }
    let (own, exempt) = own_folders(app.ai.state_dir.as_deref(), app.config_dir.as_deref());
    // place: guarded (local window only): `--add-dir` of a folder that is gone fails claude.
    let roots = local_roots(app)
        .into_iter()
        .filter(|p| p.is_dir())
        .collect();
    Some(Grant {
        roots,
        own,
        exempt,
        start_dir: Some(start_dir.to_path_buf()).filter(|d| d.is_absolute()),
    })
}

/// The claude version of `program`: claude's own installer keeps each version as
/// `…/versions/<x.y.z>` and links the command to it (ai/limits.rs reads the same folder).
pub fn claude_version(program: &Path) -> Option<(u32, u32, u32)> {
    let real = program.canonicalize().ok()?;
    if real.parent()?.file_name()? != "versions" {
        return None;
    }
    let name = real.file_name()?.to_str()?;
    let mut parts = name.split('.').map(|p| {
        (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<u32>().ok())
            .flatten()
    });
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

/// `program` is a claude that blocks a call when its hook fails ([`MIN_CLAUDE`]); else the
/// window is told once that its sessions start without the grant.
pub fn claude_supported(app: &mut App, program: &Path) -> bool {
    if claude_version(program).is_some_and(|v| v >= MIN_CLAUDE) {
        return true;
    }
    if !app.ai.version_warned {
        app.ai.version_warned = true;
        let (a, b, c) = MIN_CLAUDE;
        let text = app.tf(
            "ai_roots.old_claude",
            &[("version", &format!("{a}.{b}.{c}"))],
        );
        app.warn(text);
    }
    false
}

/// The argv put before `--settings <file>`: `--add-dir <root>` each.
pub fn start_args(roots: &[PathBuf]) -> Vec<OsString> {
    let mut out = Vec::with_capacity(roots.len() * 2);
    for r in roots {
        out.push(OsString::from("--add-dir"));
        out.push(r.clone().into_os_string());
    }
    out
}

/// `Read(//<root>/**)` and `Edit(//<root>/**)` per root claude's gitignore-style rules can name
/// exactly. Left out: a root that is not UTF-8, holds a pattern or control character, is `/`, or
/// has a `.claude` folder in it (outside `.claude/worktrees/<name>`).
pub fn allow_rules(roots: &[PathBuf]) -> Vec<String> {
    let mut out = Vec::new();
    for r in roots {
        let Some(text) = r.to_str() else {
            continue;
        };
        let usable = r.is_absolute()
            && text != "/"
            && !text
                .chars()
                .any(|c| c.is_control() || "*?[]\\!#{}".contains(c))
            && !protected(r);
        if usable {
            let text = text.trim_end_matches('/');
            out.push(format!("Read(/{text}/**)"));
            out.push(format!("Edit(/{text}/**)"));
        }
    }
    out
}

/// The settings' PreToolUse entry running `command` for every tool of [`TOOLS`].
pub fn hook_entry(command: &str) -> Value {
    json!({
        "matcher": MATCHER,
        "hooks": [{
            "type": "command",
            "command": command,
            "timeout": HOOK_TIMEOUT,
            "onFailure": "block",
        }],
    })
}

#[cfg(test)]
thread_local! {
    /// Tests: the next roots file this thread makes fails.
    pub(crate) static FAIL_NEXT_CREATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A session's roots file and what it was granted.
#[derive(Debug)]
pub struct RootsFile {
    pub path: PathBuf,
    /// The roots given at start (`--add-dir`, allows).
    pub start: Vec<PathBuf>,
    /// Every root that was current for this session at some point.
    granted: BTreeSet<PathBuf>,
    own: Vec<PathBuf>,
    exempt: Vec<PathBuf>,
    start_dir: Option<PathBuf>,
    /// The file could not be kept current and was removed: it is never made again.
    pub(crate) broken: bool,
}

impl RootsFile {
    /// Makes the file `name` in the usage folder `dir` (new, 0600, no link followed) holding
    /// `grant`.
    pub(crate) fn create(
        dir: &std::os::fd::OwnedFd,
        dir_path: &Path,
        name: &str,
        grant: &Grant,
    ) -> io::Result<RootsFile> {
        #[cfg(test)]
        if FAIL_NEXT_CREATE.with(|f| f.replace(false)) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let body = render(&Roots {
            current: grant.roots.clone(),
            revoked: Vec::new(),
            own: grant.own.clone(),
            exempt: grant.exempt.clone(),
            start_dir: grant.start_dir.clone(),
        });
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = rustix::fs::openat(dir, name, flags, Mode::RUSR | Mode::WUSR)?;
        let path = dir_path.join(name);
        let res = rustix::fs::fchmod(&fd, Mode::RUSR | Mode::WUSR)
            .map_err(io::Error::from)
            .and_then(|()| File::from(fd).write_all(&body));
        if let Err(e) = res {
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        Ok(RootsFile {
            path,
            start: grant.roots.clone(),
            granted: grant.roots.iter().cloned().collect(),
            own: grant.own.clone(),
            exempt: grant.exempt.clone(),
            start_dir: grant.start_dir.clone(),
            broken: false,
        })
    }

    /// The file now holds `current`; every root granted before and not in `current` is
    /// revoked.
    pub fn update(&mut self, current: &[PathBuf]) -> io::Result<()> {
        self.granted.extend(current.iter().cloned());
        let revoked = self
            .granted
            .iter()
            .filter(|g| !current.contains(g))
            .cloned()
            .collect();
        let body = render(&Roots {
            current: current.to_vec(),
            revoked,
            own: self.own.clone(),
            exempt: self.exempt.clone(),
            start_dir: self.start_dir.clone(),
        });
        super::usage::rewrite_roots(&self.path, &body)
    }

    /// A root the session was started with is not in `current`: its argv and allows still
    /// name it.
    fn outdated(&self, current: &[PathBuf]) -> bool {
        self.start.iter().any(|r| !current.contains(r))
    }
}

impl Drop for RootsFile {
    fn drop(&mut self) {
        // remove_file never follows a link.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Every running session's roots file follows the workspace (called on every root change). A
/// file that cannot be rewritten is removed (its hook then refuses every call it checks) and the
/// user is told once per window. A session started with a root that is gone, or whose file was
/// removed, is restarted at its next idle point (D141).
pub fn sync(app: &mut App) {
    // Only local sessions have a roots file (an SSH place's session gets no grant).
    let current = local_roots(app);
    let mut failed = false;
    let mut restart = Vec::new();
    for s in &mut app.ai.sessions {
        let Some(f) = s.usage_files.as_mut().and_then(|u| u.roots.as_mut()) else {
            continue;
        };
        if f.broken {
            continue;
        }
        if f.update(&current).is_err() {
            f.broken = true;
            failed = true;
            // remove_file never follows a link.
            let _ = std::fs::remove_file(&f.path);
        }
        if f.broken || f.outdated(&current) {
            restart.push(s.serial);
        }
    }
    for serial in restart {
        super::restart::plan_roots_restart(app, serial);
    }
    if failed && !app.ai.roots_warned {
        app.ai.roots_warned = true;
        let text = app.t("ai_roots.sync_failed");
        app.warn(text);
    }
}

// ---- the roots file -----------------------------------------------------------------------------

/// The file's text: [`HEADER`], `+<path>` per current root, `-<path>` per revoked one,
/// `=<path>` per own folder, `%<path>` per exempt part, `@<path>` for the start folder,
/// [`END`]. A path that is not absolute or holds a line break is left out (such a root is never
/// granted either; such a start folder only keeps the hook stricter).
pub fn render(r: &Roots) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(HEADER.as_bytes());
    out.push(b'\n');
    let start: Vec<PathBuf> = r.start_dir.iter().cloned().collect();
    let lists = [
        (b'+', &r.current),
        (b'-', &r.revoked),
        (b'=', &r.own),
        (b'%', &r.exempt),
        (b'@', &start),
    ];
    for (mark, list) in lists {
        for p in list {
            let bytes = p.as_os_str().as_bytes();
            if !p.is_absolute() || bytes.contains(&b'\n') {
                continue;
            }
            out.push(mark);
            out.extend_from_slice(bytes);
            out.push(b'\n');
        }
    }
    out.extend_from_slice(END.as_bytes());
    out.push(b'\n');
    out
}

/// The roots in `bytes`; `None` unless it is exactly what [`render`] writes (one start folder
/// at most; a file without one, as written before start folders, reads as none).
pub fn parse(bytes: &[u8]) -> Option<Roots> {
    let body = bytes.strip_suffix(b"\n")?;
    let mut lines = body.split(|b| *b == b'\n');
    if lines.next()? != HEADER.as_bytes() {
        return None;
    }
    let mut r = Roots::default();
    let mut ended = false;
    for line in lines {
        if ended {
            return None;
        }
        if line == END.as_bytes() {
            ended = true;
            continue;
        }
        let (mark, path) = line.split_first()?;
        let path = PathBuf::from(OsStr::from_bytes(path));
        if !path.is_absolute() {
            return None;
        }
        match mark {
            b'+' => r.current.push(path),
            b'-' => r.revoked.push(path),
            b'=' => r.own.push(path),
            b'%' => r.exempt.push(path),
            b'@' if r.start_dir.is_none() => r.start_dir = Some(path),
            _ => return None,
        }
    }
    ended.then_some(r)
}

/// The roots file at `path`: a regular file of at most [`FILE_MAX`] bytes, opened without
/// following a link or blocking; `None` when it is anything else or does not parse.
pub fn read_roots(path: &Path) -> Option<Roots> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    let st = rustix::fs::fstat(&fd).ok()?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .take(FILE_MAX + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > FILE_MAX {
        return None;
    }
    parse(&bytes)
}

/// The state folder a roots file at `file` lives in (`<state>/ai-usage/<stem>.roots`).
fn state_of_file(file: &Path) -> Option<&Path> {
    let usage = file.parent()?;
    (usage.file_name()? == super::usage::DIR).then_some(usage.parent()?)
}

// ---- the hook -----------------------------------------------------------------------------------

/// Refuses the call: the reason on stderr, exit 2.
fn refuse_now() -> ! {
    let _ = std::io::stderr().write_all(BROKEN.as_bytes());
    std::process::exit(2)
}

/// The hook fails closed by itself (a claude older than 2.1.295 lets a failed hook's call go
/// ahead): a panic refuses the call, and so does no answer within `after`.
pub fn guard(after: Duration) {
    std::panic::set_hook(Box::new(|_| refuse_now()));
    std::thread::spawn(move || {
        std::thread::sleep(after);
        refuse_now()
    });
}

/// `vr-ide hook-roots <file>`: claude's PreToolUse input on stdin, the answer on stdout /
/// stderr, the exit code claude reads.
pub fn run_hook(file: &Path) -> i32 {
    guard(WATCHDOG);
    let mut input = Vec::new();
    let read = std::io::stdin()
        .take(INPUT_MAX + 1)
        .read_to_end(&mut input)
        .is_ok()
        && input.len() as u64 <= INPUT_MAX;
    let decision = if read {
        let roots = read_roots(file).map(|mut r| {
            // The state folder holding the file is vr-ide's own, whatever the file says.
            if let Some(state) = state_of_file(file) {
                let (own, exempt) = own_folders(Some(state), None);
                r.own.extend(own);
                r.exempt.extend(exempt);
            }
            r
        });
        decide(&input, roots.as_ref())
    } else {
        Decision::Deny(BROKEN)
    };
    answer(&decision, &mut std::io::stdout(), &mut std::io::stderr())
}

/// Writes `d` the way claude reads it and returns the exit code: deny = exit 2 with the reason
/// on stderr; ask = claude's JSON on stdout; silent = nothing.
pub fn answer(d: &Decision, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match d {
        Decision::Silent => 0,
        Decision::Ask(reason) => {
            let v = json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "ask",
                    "permissionDecisionReason": reason,
                }
            });
            let _ = out
                .write_all(v.to_string().as_bytes())
                .and_then(|()| out.flush());
            0
        }
        Decision::Deny(reason) => {
            let _ = err.write_all(reason.as_bytes()).and_then(|()| err.flush());
            2
        }
    }
}

/// The folders of a [`Roots`], each as written (with `..` folded) and resolved.
struct Sets {
    current: Vec<PathBuf>,
    revoked: Vec<PathBuf>,
    own: Vec<PathBuf>,
    exempt: Vec<PathBuf>,
    start_dir: Vec<PathBuf>,
}

impl Sets {
    fn of(r: &Roots) -> Sets {
        let start: Vec<PathBuf> = r.start_dir.iter().cloned().collect();
        Sets {
            current: forms_of(&r.current),
            revoked: forms_of(&r.revoked),
            own: forms_of(&r.own),
            exempt: forms_of(&r.exempt),
            start_dir: forms_of(&start),
        }
    }

    /// `f` is in a current root or in the session's start folder: never taken back.
    fn kept(&self, f: &Path) -> bool {
        self.current
            .iter()
            .chain(&self.start_dir)
            .any(|r| f.starts_with(r))
    }

    /// `f` is in a taken-back root, in no current one and outside the start folder.
    fn revoked(&self, f: &Path) -> bool {
        !self.kept(f) && self.revoked.iter().any(|r| f.starts_with(r))
    }

    /// `f` is in vr-ide's own folders, outside their exempt parts.
    fn own(&self, f: &Path) -> bool {
        self.own.iter().any(|o| f.starts_with(o)) && !self.exempt.iter().any(|x| f.starts_with(x))
    }
}

/// The answer for claude's PreToolUse `input` given the session's `roots` (`None`: the roots
/// file could not be read).
pub fn decide(input: &[u8], roots: Option<&Roots>) -> Decision {
    let Ok(v) = serde_json::from_slice::<Value>(input) else {
        return Decision::Deny(BROKEN);
    };
    let Some(tool) = v.get("tool_name").and_then(Value::as_str) else {
        return Decision::Deny(BROKEN);
    };
    if !TOOLS.contains(&tool) {
        return Decision::Silent;
    }
    let Some(roots) = roots else {
        return Decision::Deny(BROKEN);
    };
    let sets = Sets::of(roots);
    if SHELL_TOOLS.contains(&tool) {
        return shell(&v, &sets);
    }
    let Some(paths) = paths_of(tool, &v) else {
        return Decision::Deny(BROKEN);
    };
    let write = EDIT_TOOLS.contains(&tool);
    let mut ask = false;
    for p in paths {
        let Some(forms) = path_forms(&p) else {
            return Decision::Deny(BROKEN);
        };
        for f in &forms {
            if sets.revoked(f) {
                return Decision::Deny(REVOKED);
            }
            if write && sets.own(f) {
                return Decision::Deny(OWN);
            }
            if write {
                ask |= sets
                    .current
                    .iter()
                    .any(|r| f.strip_prefix(r).is_ok_and(protected));
            }
        }
    }
    if ask {
        Decision::Ask(PROTECTED)
    } else {
        Decision::Silent
    }
}

/// A shell command (Bash, PowerShell, Monitor's `command`): denied when its working folder or a
/// word of it names a path in a taken-back root or in vr-ide's own folders; else no opinion
/// (claude's own prompt). A Monitor WebSocket watch has no command and is not checked.
fn shell(v: &Value, sets: &Sets) -> Decision {
    let Some(input) = v.get("tool_input").and_then(Value::as_object) else {
        return Decision::Deny(BROKEN);
    };
    let cmd = match input.get("command") {
        None | Some(Value::Null) => return Decision::Silent,
        Some(c) => match c.as_str() {
            Some(s) => s,
            None => return Decision::Deny(BROKEN),
        },
    };
    let cwd = match v.get("cwd") {
        None | Some(Value::Null) => None,
        Some(c) => match c.as_str().map(PathBuf::from).filter(|c| c.is_absolute()) {
            Some(c) => Some(c),
            None => return Decision::Deny(BROKEN),
        },
    };
    if sets.revoked.is_empty() && sets.own.is_empty() {
        return Decision::Silent;
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute());
    let words = words(cmd);
    // Relative words are read from the working folder and from every folder the command
    // changes to.
    let mut bases: Vec<PathBuf> = cwd.iter().cloned().collect();
    let mut texts: BTreeSet<(String, bool)> = BTreeSet::new();
    let mut dir_next = false;
    for w in &words {
        let ps = pieces(w, home.as_deref(), cwd.as_deref());
        if dir_next && let Some((p, _)) = ps.first().filter(|(p, _)| p.starts_with('/')) {
            bases.push(PathBuf::from(p));
        }
        dir_next = matches!(
            w.as_str(),
            "cd" | "pushd" | "Set-Location" | "Push-Location" | "sl" | "-C" | "--directory"
        );
        texts.extend(ps);
    }
    let mut paths: BTreeSet<(PathBuf, bool)> = cwd.iter().map(|c| (c.clone(), true)).collect();
    for (t, glob) in &texts {
        if t.starts_with('/') {
            paths.insert((PathBuf::from(t), *glob));
        } else {
            paths.extend(bases.iter().map(|b| (b.join(t), *glob)));
        }
        if paths.len() > SHELL_PATHS_MAX {
            return Decision::Deny(BROKEN);
        }
    }
    for (p, glob) in &paths {
        if let Some(d) = shell_path(p, *glob, sets) {
            return d;
        }
    }
    Decision::Silent
}

/// The answer for one path a command names, `None` when it reaches nothing checked. A path
/// with a glob character stands for every path its pattern can match: its fixed folder, and
/// (when `glob`: a pattern something can expand) every taken-back root outside the kept
/// folders below that folder whose next name the pattern's fixed start allows.
fn shell_path(p: &Path, glob: bool, sets: &Sets) -> Option<Decision> {
    let text = p.as_os_str().as_bytes();
    let (fixed, start) = match text.iter().position(|b| b"*?[{".contains(b)) {
        None => (p.to_path_buf(), None),
        Some(i) => {
            let head = &text[..i];
            let cut = head.iter().rposition(|b| *b == b'/').unwrap_or(0);
            let folder = PathBuf::from(OsStr::from_bytes(&head[..=cut]));
            (folder, Some(OsStr::from_bytes(&head[cut + 1..])))
        }
    };
    let forms = loose_forms(&fixed);
    for f in &forms {
        if sets.revoked(f) {
            return Some(Decision::Deny(REVOKED));
        }
        if sets.own(f) {
            return Some(Decision::Deny(OWN));
        }
    }
    let start = start.filter(|_| glob)?;
    for f in &forms {
        for r in sets.revoked.iter().filter(|r| !sets.kept(r)) {
            let Ok(below) = r.strip_prefix(f) else {
                continue;
            };
            let next = below.components().next();
            if next.is_some_and(|n| n.as_os_str().as_bytes().starts_with(start.as_bytes())) {
                return Some(Decision::Deny(REVOKED));
            }
        }
    }
    None
}

/// `cmd` split into shell words: quotes removed (`'…'`, `"…"` with its backslash escapes), a
/// backslash keeps the next character, and blanks and the operators `; | & < > ( )` and the
/// backquote end a word.
fn words(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = cmd.chars().peekable();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                for d in chars.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    cur.push(d);
                }
            }
            '"' => {
                while let Some(d) = chars.next() {
                    match d {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some(&e) if matches!(e, '"' | '\\' | '$' | '`') => {
                                chars.next();
                                cur.push(e);
                            }
                            Some('\n') => {
                                chars.next();
                            }
                            _ => cur.push('\\'),
                        },
                        _ => cur.push(d),
                    }
                }
            }
            '\\' => {
                if let Some(e) = chars.next()
                    && e != '\n'
                {
                    cur.push(e);
                }
            }
            c if c.is_whitespace() || ";|&<>()`".contains(c) => flush(&mut cur, &mut out),
            c => cur.push(c),
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// The texts in shell word `w` that may name a path: the word, what follows each `=` and `:`
/// (`--file=…`, `if=…`, `a:b`), and what follows its first `/` (`-C/x`); `$HOME`, `${HOME}`,
/// `$PWD`, `${PWD}` and a leading `~` expanded. Each comes with whether its glob characters
/// can expand: not for the text after the first `/`, which no shell expands on its own (the
/// shell expands the whole word, checked as such): `docs/*.md` must not stand for `/*.md`.
fn pieces(w: &str, home: Option<&Path>, cwd: Option<&Path>) -> Vec<(String, bool)> {
    let mut w = w.to_string();
    for (var, val) in [("HOME", home), ("PWD", cwd)] {
        let Some(val) = val.and_then(Path::to_str) else {
            continue;
        };
        w = w
            .replace(&format!("${{{var}}}"), val)
            .replace(&format!("${var}"), val);
    }
    let mut out = vec![(w.clone(), true)];
    for (i, _) in w.match_indices(['=', ':']) {
        out.push((w[i + 1..].to_string(), true));
    }
    if let Some(i) = w.find('/')
        && i > 0
    {
        out.push((w[i..].to_string(), false));
    }
    out.into_iter()
        .map(
            |(p, glob)| match (p.strip_prefix('~'), home.and_then(Path::to_str)) {
                (Some(rest), Some(h)) if rest.is_empty() || rest.starts_with('/') => {
                    (format!("{h}{rest}"), glob)
                }
                _ => (p, glob),
            },
        )
        .filter(|(p, _)| !p.is_empty())
        .collect()
}

/// Every path the call reaches, absolute: the file of a file tool; the folder of a search
/// (its `path`, else claude's working folder) and the fixed start of its pattern. `None`: the
/// input does not have the shape claude documents.
fn paths_of(tool: &str, v: &Value) -> Option<Vec<PathBuf>> {
    let input = v.get("tool_input")?.as_object()?;
    let cwd = match v.get("cwd") {
        None | Some(Value::Null) => None,
        Some(c) => Some(PathBuf::from(c.as_str()?)).filter(|c| c.is_absolute()),
    };
    let abs = |s: &str| -> Option<PathBuf> { absolute(s, cwd.as_deref()) };
    let base = |key: &str| -> Option<PathBuf> {
        match input.get(key) {
            None | Some(Value::Null) => cwd.clone(),
            Some(p) => abs(p.as_str()?),
        }
    };
    let field = |key: &str| -> Option<&str> { input.get(key)?.as_str() };
    Some(match tool {
        "Read" | "Write" | "Edit" | "MultiEdit" => vec![abs(field("file_path")?)?],
        "NotebookEdit" => vec![abs(field("notebook_path")?)?],
        "Glob" => {
            let base = base("path")?;
            let start = pattern_start(&base, field("pattern")?)?;
            vec![base, start]
        }
        "Grep" => {
            let base = base("path")?;
            let mut out = vec![base.clone()];
            match input.get("glob") {
                None | Some(Value::Null) => {}
                Some(g) => out.push(pattern_start(&base, g.as_str()?)?),
            }
            out
        }
        _ => return None,
    })
}

/// `s` as an absolute path: as it is, `~` / `~/…` under `$HOME`, else below `cwd`. `None`:
/// `~user`, no usable home or working folder, or a NUL.
fn absolute(s: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if s.contains('\0') {
        return None;
    }
    if let Some(rest) = s.strip_prefix('~') {
        if !(rest.is_empty() || rest.starts_with('/')) {
            return None;
        }
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if !home.is_absolute() {
            return None;
        }
        return Some(home.join(rest.trim_start_matches('/')));
    }
    let p = Path::new(s);
    if p.is_absolute() {
        Some(p.to_path_buf())
    } else {
        Some(cwd?.join(p))
    }
}

/// The fixed start of a glob `pattern` searched from `base`: its folders up to the first one
/// with a pattern character.
fn pattern_start(base: &Path, pattern: &str) -> Option<PathBuf> {
    let mut out = if pattern.starts_with('/') || pattern.starts_with('~') {
        let first = pattern.split('/').next().unwrap_or("");
        let start = if first.is_empty() { "/" } else { first };
        absolute(start, None)?
    } else {
        base.to_path_buf()
    };
    if pattern.contains('\0') {
        return None;
    }
    let skip = usize::from(pattern.starts_with('~'));
    for part in pattern.split('/').skip(skip) {
        if part.is_empty() {
            continue;
        }
        if part.contains(['*', '?', '[', '{']) {
            break;
        }
        out.push(part);
    }
    Some(out)
}

/// A `.claude` folder in `rel` (a path below a root), outside `.claude/worktrees/<name>/`.
fn protected(rel: &Path) -> bool {
    let parts: Vec<&OsStr> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    let mut i = 0;
    while i < parts.len() {
        if parts[i] == ".claude" {
            if parts.get(i + 1).is_some_and(|n| *n == "worktrees") && i + 2 < parts.len() {
                i += 3;
                continue;
            }
            return true;
        }
        i += 1;
    }
    false
}

/// Each root as written (with `..` folded) and resolved, when it resolves.
fn forms_of(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for r in roots {
        if let Some(l) = lexical(r) {
            out.push(l);
        }
        if let Some(real) = resolve(r) {
            out.push(real);
        }
    }
    out
}

/// The forms a path is checked in: `..` folded as text (what claude's own path handling does),
/// and resolved link by link both from the text and from the folded text. `None`: a form
/// cannot be worked out (a link loop, an unreadable folder): the caller refuses.
fn path_forms(p: &Path) -> Option<Vec<PathBuf>> {
    let folded = lexical(p)?;
    Some(vec![resolve(p)?, resolve(&folded)?, folded])
}

/// [`path_forms`] for a word of a command, which may be no path at all: the forms that can be
/// worked out (the shell cannot reach through a link loop or an unreadable folder either).
fn loose_forms(p: &Path) -> Vec<PathBuf> {
    let Some(folded) = lexical(p) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = [resolve(p), resolve(&folded)]
        .into_iter()
        .flatten()
        .collect();
    out.push(folded);
    out
}

/// `p` with `.` dropped and `..` taking off the folder before it, as text.
fn lexical(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            Component::RootDir | Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// `p` with every link followed, also a dangling one (a Write creates its target) and one
/// further down a missing folder's path; `..` after a real folder is its real parent. `None`:
/// more than [`HOPS_MAX`] links, or a folder that cannot be looked into.
pub fn resolve(p: &Path) -> Option<PathBuf> {
    if !p.is_absolute() {
        return None;
    }
    let mut hops = 0;
    walk(PathBuf::from("/"), p, &mut hops).map(|(p, _)| p)
}

/// Walks `rest` from the real folder `at`; returns the path and whether it went past a part
/// that does not exist (from there on it is text).
fn walk(at: PathBuf, rest: &Path, hops: &mut u32) -> Option<(PathBuf, bool)> {
    let mut cur = at;
    let mut missing = false;
    for c in rest.components() {
        match c {
            Component::RootDir => {
                cur = PathBuf::from("/");
                missing = false;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                cur.pop();
            }
            Component::Normal(n) => {
                let next = cur.join(n);
                if missing {
                    cur = next;
                    continue;
                }
                match std::fs::symlink_metadata(&next) {
                    Ok(m) if m.file_type().is_symlink() => {
                        *hops += 1;
                        if *hops > HOPS_MAX {
                            return None;
                        }
                        let target = std::fs::read_link(&next).ok()?;
                        let (to, gone) = walk(cur, &target, hops)?;
                        cur = to;
                        missing = gone;
                    }
                    Ok(_) => cur = next,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) =>
                    {
                        missing = true;
                        cur = next;
                    }
                    Err(_) => return None,
                }
            }
            Component::Prefix(_) => return None,
        }
    }
    Some((cur, missing))
}

#[cfg(test)]
#[path = "roots_tests.rs"]
pub(crate) mod tests;
