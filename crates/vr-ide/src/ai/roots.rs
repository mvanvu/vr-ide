//! The workspace grant (P4-6; spec Track T item 12, AC-T13; D130, D131, D140–D143, D-WS2-35,
//! D-WS2-37 rev, D-WS2-38): a local claude session vr-ide starts may read and edit every open
//! local workspace root of its window without a prompt. It may write only in the folder it was
//! started in, in every root its window's workspace lists at that moment, and in vr-ide's state
//! folder; never in vr-ide's config folder. Reads are never refused. vr-ide code does all of
//! it; nothing is asked of the model:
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
//!    with it): the folders the session may write (its start folder: the working folder vr-ide
//!    gave the process, never one it later changes to; the window's current roots; vr-ide's
//!    state folder), each as written and as it resolved when vr-ide first saw it, and vr-ide's
//!    config folder. vr-ide rewrites it atomically on every root change ([`sync`]). Nothing is
//!    taken back: a root that leaves the workspace is no longer writable (it stays readable)
//!    and the session runs on. A file vr-ide cannot rewrite is removed, which makes the hook
//!    refuse every call it checks (fail closed), and that session is restarted on its
//!    conversation at its next idle point ([`super::restart`]), which gives it a new file.
//! 3. The hook ([`run_hook`], [`decide`]) on every file tool and every shell command (Bash,
//!    PowerShell, Monitor) refuses a write (exit 2, the reason on stderr: claude's docs say
//!    this blocks the call before its permission rules) into vr-ide's config folder, also
//!    inside the start folder or a root, and a write outside every writable folder (the reason
//!    names the state folder). A write under a `.claude` folder (outside
//!    `.claude/worktrees/<name>/`) is put to the user; the rest is left to claude's own rules.
//!    A path is checked as written, with `..` folded, and with every link resolved; every form
//!    must lie in a writable folder. The writable folders are taken as the file records them
//!    and never resolved again: a folder swapped for a link later does not carry the link's
//!    target along. Input or a roots file the hook cannot read, a panic, or no answer within
//!    [`WATCHDOG`] refuses the call.
//! 4. What a shell command writes, for the programs the hook knows only ([`writes_of`]): the
//!    command is split into simple commands, and a write is the target of an output
//!    redirection (`>`, `>>`, `>|`, `&>`, `<>`, `>&file`; `/dev/null`, `/dev/stdout`,
//!    `/dev/stderr`, `/dev/tty` and `/dev/fd/<n>` are no files), every argument of a program in
//!    [`CHANGES_ARGS`], the destination of one in [`COPIES_TO`] (and the sources of a hard
//!    link, `ln` or `cp -l`: the link is the same file), the output of `dd`, `curl`, `wget`,
//!    `sort`, `unzip`, `tar`, `mktemp`, `git clone` / `init` / `worktree add`, `git rm` / `mv`,
//!    the working folder of a git command that changes the working tree and of `patch`, the
//!    files of `sed -i` and `perl -i`, the start folders of a `find` that deletes or runs such
//!    a command, and the same inside `sh -c '…'` (options before the script skipped),
//!    `eval '…'`, `$(…)` or backquotes (also inside double quotes), a subshell glued to a
//!    keyword (`if(…)`), and a here-document or here-string fed to a shell, `bash -` /
//!    `bash /dev/stdin` or `. /dev/stdin`. Quoted characters are literal; braces are expanded
//!    first (`{a,/b}` is `a` and `/b`); a glob is judged by its fixed folder and by what its
//!    pattern can match below it ([`Sets::glob_write`]): vr-ide's config folder refused, a
//!    `.claude` folder asked. The user's shell may set `dotglob`, `extglob` or `globstar`, so
//!    a leading `.` may match the config folder, `**` spans folders and an extglob group
//!    matches anything; for `.claude` a leading `.` counts when written, when the command
//!    mentions `dotglob`, below the first part, or when a `.claude` entry lies right in the
//!    folder. A program in [`REMOVES`] (remove, move, change permissions; `mv` by its sources
//!    only, D-WS2-48), a `find` that deletes or runs such a program (its start folders) and
//!    `rsync --delete` (its destination) are also refused on a folder that holds the config
//!    folder (D-WS2-46); creating in or copying into such a folder (`cp f ~/`, `touch`,
//!    `mkdir`, a recursive copy or an extract) is not. Relative paths are read from the
//!    working folder and from every folder the command changes to; the working folder's own
//!    characters are literal. `~user` is that user's home in the passwd database and `~+` the
//!    working folder; an unknown user, `~-`, or `~` / `$HOME` with no usable home is refused.
//!    The quoted characters are kept as plane-16 private-use stand-ins, so a command, working
//!    folder, home or `TMPDIR` holding one is refused. Stricter than bash: an unquoted
//!    absolute path that runs through a folder whose name holds glob characters is judged as
//!    a glob (by the folder before them, so usually refused as outside), and a relative path
//!    with `..` read from a `cd` target that holds a glob is judged as anywhere (`/`, refused).
//!    Not seen: any other program's writes
//!    (a build, `npm install`, `zip`, `awk -i inplace`, a script file, an interpreter's `-c`
//!    code), the files named inside a patch, paths from variables other than `$HOME` /
//!    `$PWD`, from `xargs`, from command output or piped into a shell, and a link inside a
//!    writable folder that a glob matches. claude's own permission rules still apply to every
//!    shell command. All of it is a guard rail: the state folder sessions may write holds
//!    their own roots and settings files (D-WS2-38).
//!
//! A remote window's sessions run on the server and never get any of it (D131).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::iter::Peekable;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::str::Chars;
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
/// Distinct paths one command may write before the hook gives up on it (refused).
pub const SHELL_PATHS_MAX: usize = 20_000;
/// `sh -c`, `eval`, a here-document fed to a shell and `find -exec` read inside one another
/// this deep at most.
const NEST_MAX: u8 = 4;
/// Links followed while resolving one path, at most (Linux's own limit).
const HOPS_MAX: u32 = 40;
const HEADER: &str = "vr-ide-roots 1";
const END: &str = "end";

/// What claude is told when the hook cannot check a call (fail closed).
pub const BROKEN: &str = "vr-ide: the workspace access check could not read this call or the \
    session's folder list, so the call is refused.";
/// What claude is told when a call would change vr-ide's settings.
pub const OWN: &str = "vr-ide: this path is in vr-ide's own settings folder, which AI sessions \
    may not change.";
/// Why a `.claude` path is put to the user.
pub const PROTECTED: &str = "vr-ide never pre-approves files under .claude/: the user decides.";

/// What claude is told when a call would write outside the folders the session may write in;
/// `state` is vr-ide's state folder, the place for any other file it needs to write.
pub fn outside_text(state: Option<&Path>) -> String {
    let place = match state {
        Some(s) => format!("vr-ide's state folder {}/", s.display()),
        None => "vr-ide's state folder".to_string(),
    };
    format!(
        "vr-ide: this session may write only in the folder it was started in, in the open \
         workspace folders and in {place}; put any other file you need to write there."
    )
}

/// What the hook knows of a session: the folders it may write in (`writable`: its start folder
/// and the window's current roots; `state`: vr-ide's state folder, also named when a write is
/// refused), each as written and as it resolved when vr-ide first saw it, and vr-ide's config
/// folder (`own`: no writes).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Roots {
    pub writable: Vec<PathBuf>,
    pub state: Vec<PathBuf>,
    pub own: Vec<PathBuf>,
}

/// The hook's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// No opinion: claude's own rules decide.
    Silent,
    /// Put the call to the user.
    Ask(&'static str),
    /// Refuse the call.
    Deny(&'static str),
    /// Refuse a write outside the writable folders, naming vr-ide's state folder.
    Outside(Option<PathBuf>),
}

/// What a new session is granted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Grant {
    /// The roots given at start (`--add-dir`, allows).
    pub roots: Vec<PathBuf>,
    /// The folder the session is started in: writable as long as it runs.
    pub start_dir: Option<PathBuf>,
    /// vr-ide's state folder (writable) and config folder (no writes).
    pub state: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

// ---- start --------------------------------------------------------------------------------------

/// vr-ide's own folders (`state`, `config`): no root holding one is granted.
pub fn own_folders(state: Option<&Path>, config: Option<&Path>) -> Vec<PathBuf> {
    [state, config]
        .into_iter()
        .flatten()
        .filter(|p| p.is_absolute())
        .map(Path::to_path_buf)
        .collect()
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
    let own = own_folders(app.ai.state_dir.as_deref(), app.config_dir.as_deref());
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
    // place: guarded (local window only): `--add-dir` of a folder that is gone fails claude.
    let roots = local_roots(app)
        .into_iter()
        .filter(|p| p.is_dir())
        .collect();
    let absolute = |p: Option<&Path>| p.filter(|p| p.is_absolute()).map(Path::to_path_buf);
    Some(Grant {
        roots,
        start_dir: absolute(Some(start_dir)),
        state: absolute(app.ai.state_dir.as_deref()),
        config: absolute(app.config_dir.as_deref()),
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
    /// The start folder's and the state folder's forms, recorded at start.
    start_dir: Vec<PathBuf>,
    state: Vec<PathBuf>,
    own: Vec<PathBuf>,
    /// Every root seen so far with its forms when vr-ide first saw it: a root later swapped for
    /// a link does not carry the link's target into the file.
    seen: BTreeMap<PathBuf, Vec<PathBuf>>,
    /// The file could not be kept current and was removed: it is never made again.
    pub(crate) broken: bool,
}

/// `p` as written (with `..` folded) and as it resolves now, each once.
fn recorded(p: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = lexical(p).into_iter().collect();
    if let Some(real) = lexical(p).and_then(|_| p.canonicalize().ok())
        && !out.contains(&real)
    {
        out.push(real);
    }
    out
}

/// The writable folders for the window's `current` roots: the start folder's forms, then each
/// root's forms as first seen.
fn writable_of(
    start_dir: &[PathBuf],
    seen: &mut BTreeMap<PathBuf, Vec<PathBuf>>,
    current: &[PathBuf],
) -> Vec<PathBuf> {
    let mut out = start_dir.to_vec();
    for r in current {
        for f in seen.entry(r.clone()).or_insert_with(|| recorded(r)).iter() {
            if !out.contains(f) {
                out.push(f.clone());
            }
        }
    }
    out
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
        let start_dir = grant.start_dir.as_deref().map(recorded).unwrap_or_default();
        let state = grant.state.as_deref().map(recorded).unwrap_or_default();
        let own: Vec<PathBuf> = grant.config.iter().cloned().collect();
        let mut seen = BTreeMap::new();
        let body = render(&Roots {
            writable: writable_of(&start_dir, &mut seen, &grant.roots),
            state: state.clone(),
            own: own.clone(),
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
            start_dir,
            state,
            own,
            seen,
            broken: false,
        })
    }

    /// The file now names `current` as the window's roots.
    pub fn update(&mut self, current: &[PathBuf]) -> io::Result<()> {
        let body = render(&Roots {
            writable: writable_of(&self.start_dir, &mut self.seen, current),
            state: self.state.clone(),
            own: self.own.clone(),
        });
        super::usage::rewrite_roots(&self.path, &body)
    }
}

impl Drop for RootsFile {
    fn drop(&mut self) {
        // remove_file never follows a link.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Every running session's roots file follows the workspace (called on every root change). A
/// file that cannot be rewritten is removed (its hook then refuses every call it checks), the
/// user is told once per window, and that session is restarted at its next idle point with a
/// new file.
pub fn sync(app: &mut App) {
    // Only local sessions have a roots file (an SSH place's session gets no grant).
    let current = local_roots(app);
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
            // remove_file never follows a link.
            let _ = std::fs::remove_file(&f.path);
            restart.push(s.serial);
        }
    }
    let failed = !restart.is_empty();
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

/// The file's text: [`HEADER`], `+<path>` per writable folder, `><path>` per form of the state
/// folder, `=<path>` per folder no write may reach, [`END`]. A path that is not absolute or
/// holds a line break is left out (such a root is never granted either).
pub fn render(r: &Roots) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(HEADER.as_bytes());
    out.push(b'\n');
    let lists = [(b'+', &r.writable), (b'>', &r.state), (b'=', &r.own)];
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

/// The roots in `bytes`; `None` unless it is exactly what [`render`] writes. A file an older
/// vr-ide wrote still reads: its start folder (`@`) is writable, its taken-back roots (`-`)
/// mean nothing any more, and the parts of its own folders its sessions could write (`%`, such
/// as the auto-clear hand-off file) stay writable; an own folder holding such a part is then
/// no longer refused as a whole, so the rest of it is outside like any unlisted folder.
pub fn parse(bytes: &[u8]) -> Option<Roots> {
    let body = bytes.strip_suffix(b"\n")?;
    let mut lines = body.split(|b| *b == b'\n');
    if lines.next()? != HEADER.as_bytes() {
        return None;
    }
    let mut r = Roots::default();
    let mut parts: Vec<PathBuf> = Vec::new();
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
            b'+' | b'@' => r.writable.push(path),
            b'>' => r.state.push(path),
            b'=' => r.own.push(path),
            b'%' => parts.push(path),
            b'-' => {}
            _ => return None,
        }
    }
    r.own.retain(|o| !parts.iter().any(|p| p.starts_with(o)));
    r.writable.extend(parts);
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
        decide(&input, read_roots(file).as_ref())
    } else {
        Decision::Deny(BROKEN)
    };
    answer(&decision, &mut std::io::stdout(), &mut std::io::stderr())
}

/// Writes `d` the way claude reads it and returns the exit code: a refusal = exit 2 with the
/// reason on stderr; ask = claude's JSON on stdout; silent = nothing.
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
        Decision::Deny(reason) => refuse(reason, err),
        Decision::Outside(state) => refuse(&outside_text(state.as_deref()), err),
    }
}

/// A refusal: `reason` on `err`, exit 2.
fn refuse(reason: &str, err: &mut dyn Write) -> i32 {
    let _ = err.write_all(reason.as_bytes()).and_then(|()| err.flush());
    2
}

/// The folders of a [`Roots`] as the hook compares them: the writable ones only as recorded
/// (`..` folded, never resolved again), the config folder also resolved.
struct Sets {
    writable: Vec<PathBuf>,
    own: Vec<PathBuf>,
    state: Option<PathBuf>,
}

impl Sets {
    fn of(r: &Roots) -> Sets {
        Sets {
            writable: r
                .writable
                .iter()
                .chain(&r.state)
                .filter_map(|p| lexical(p))
                .collect(),
            own: forms_of(&r.own),
            state: r.state.first().cloned(),
        }
    }

    /// The answer for a write to the path whose forms are `forms`: refused when a form is in
    /// vr-ide's config folder or any form is outside every writable folder; asked under a
    /// `.claude` folder of a writable one.
    fn write(&self, forms: &[PathBuf]) -> Decision {
        let under = |f: &PathBuf| self.writable.iter().any(|w| f.starts_with(w));
        if forms
            .iter()
            .any(|f| self.own.iter().any(|o| f.starts_with(o)))
        {
            Decision::Deny(OWN)
        } else if !forms.iter().all(under) {
            Decision::Outside(self.state.clone())
        } else if forms.iter().any(|f| {
            self.writable
                .iter()
                .any(|w| f.strip_prefix(w).is_ok_and(protected))
        }) {
            Decision::Ask(PROTECTED)
        } else {
            Decision::Silent
        }
    }

    /// The answer for a shell write to `folder` and the glob `pattern` below it
    /// ([`glob_split`]): the folder is judged as a write ([`Sets::write`]). A config folder
    /// the pattern can name (the folder itself, a path in it or one holding it) is refused,
    /// and so is, for a `removing` program, a plain path holding it (D-WS2-46). A pattern that
    /// can match a `.claude` folder is asked. The user's shell may set `dotglob`, so a leading
    /// `.` may match: always for the config folder, and for `.claude` when the command
    /// mentions it (`command_dotglob`), the part is not the first, or a `.claude` entry lies
    /// right below the folder. `None`: a form could not be made.
    fn glob_write(
        &self,
        folder: &Path,
        pattern: &Pattern,
        removing: bool,
        command_dotglob: bool,
    ) -> Option<Decision> {
        let forms = path_forms(folder)?;
        let d = self.write(&forms);
        if matches!(d, Decision::Deny(_) | Decision::Outside(_)) {
            return Some(d);
        }
        let parts: Option<&Vec<Vec<u8>>> = match pattern {
            Pattern::Plain => {
                let holds = |o: &PathBuf| forms.iter().any(|f| o.starts_with(f));
                return Some(if removing && self.own.iter().any(holds) {
                    Decision::Deny(OWN)
                } else {
                    d
                });
            }
            Pattern::Any => None,
            Pattern::Parts(parts) => Some(parts),
        };
        let reaches = |o: &PathBuf| {
            forms.iter().any(|f| {
                let Ok(rel) = o.strip_prefix(f) else {
                    return false;
                };
                let names: Vec<&[u8]> = rel.iter().map(OsStr::as_bytes).collect();
                !names.is_empty() && parts.is_none_or(|ps| reach(ps, &names))
            })
        };
        let claude_below = || {
            forms
                .iter()
                .any(|f| f.join(".claude").symlink_metadata().is_ok())
        };
        let claude = |i: usize, p: &[u8]| {
            glob_match(p, b".claude", command_dotglob)
                || (glob_match(p, b".claude", true) && (i > 0 || p == b"**" || claude_below()))
        };
        if self.own.iter().any(reaches) {
            Some(Decision::Deny(OWN))
        } else if parts.is_none_or(|ps| ps.iter().enumerate().any(|(i, p)| claude(i, p.as_slice())))
        {
            Some(Decision::Ask(PROTECTED))
        } else {
            Some(d)
        }
    }
}

/// The glob parts `ps` below a folder can name a path at, in or holding the path `names` below
/// it. A `**` part spans any number of components (`globstar`); a leading `.` may match (the
/// user's shell may set `dotglob`).
fn reach(ps: &[Vec<u8>], names: &[&[u8]]) -> bool {
    // can[i][j]: the parts from `i` on can name a path at, in or holding `names[j..]`.
    let (p, n) = (ps.len(), names.len());
    let mut can = vec![vec![false; n + 1]; p + 1];
    for i in (0..=p).rev() {
        for j in (0..=n).rev() {
            can[i][j] = if i == p || j == n {
                true
            } else if ps[i] == b"**" {
                can[i + 1][j] || can[i][j + 1]
            } else {
                glob_match(&ps[i], names[j], true) && can[i + 1][j + 1]
            };
        }
    }
    can[0][0]
}

/// The answer for claude's PreToolUse `input` given the session's `roots` (`None`: the roots
/// file could not be read). Reads are never refused (D-WS2-38).
pub fn decide(input: &[u8], roots: Option<&Roots>) -> Decision {
    let Ok(v) = serde_json::from_slice::<Value>(input) else {
        return Decision::Deny(BROKEN);
    };
    let Some(tool) = v.get("tool_name").and_then(Value::as_str) else {
        return Decision::Deny(BROKEN);
    };
    if !EDIT_TOOLS.contains(&tool) && !SHELL_TOOLS.contains(&tool) {
        return Decision::Silent;
    }
    let Some(roots) = roots else {
        return Decision::Deny(BROKEN);
    };
    let sets = Sets::of(roots);
    if SHELL_TOOLS.contains(&tool) {
        return shell(&v, &sets);
    }
    let Some(p) = edited_path(tool, &v) else {
        return Decision::Deny(BROKEN);
    };
    let Some(forms) = path_forms(&p) else {
        return Decision::Deny(BROKEN);
    };
    sets.write(&forms)
}

/// A shell command (Bash, PowerShell, Monitor's `command`): each path it writes, as far as the
/// hook can tell ([`read_command`]), answered as a file tool's write; the strictest answer
/// wins. A Monitor WebSocket watch has no command and is not checked.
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
    // The stand-ins for quoted characters must not come from the command itself: a nested
    // script is unmarked before it is read, so one could turn into a quote there.
    if has_marks(cmd) {
        return Decision::Deny(BROKEN);
    }
    let mut parsed = Parsed::default();
    read_command(cmd, 0, &mut parsed);
    if parsed.writes.is_empty() {
        return Decision::Silent;
    }
    // A folder the paths are built from must not hold a stand-in either: it would be turned
    // back into the character it stands for, and the path checked would not be the real one.
    let env_marked = |k: &str| std::env::var_os(k).is_some_and(|v| has_marks(&v.to_string_lossy()));
    if env_marked("HOME") || env_marked("TMPDIR") {
        return Decision::Deny(BROKEN);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .and_then(|h| literal_path(h.as_path()));
    let cwd = match cwd {
        Some(c) => match literal_path(c.as_path()) {
            Some(c) => Some(c),
            None => return Decision::Deny(BROKEN),
        },
        None => None,
    };
    let exp = |w: &str| expand(w, home.as_deref(), cwd.as_deref());
    // Relative paths are read from the working folder and from every folder the command
    // changes to, in any order (code cannot tell which `cd` ran before which write).
    let mut bases: BTreeSet<PathBuf> = cwd.iter().filter_map(|c| lexical(c)).collect();
    for d in &parsed.dirs {
        let Some(d) = exp(d.as_str()) else {
            return Decision::Deny(BROKEN);
        };
        let more: Vec<PathBuf> = if d.starts_with('/') {
            lexical(Path::new(&d)).into_iter().collect()
        } else if d.is_empty() {
            Vec::new()
        } else {
            bases.iter().filter_map(|b| lexical(&b.join(&d))).collect()
        };
        bases.extend(more);
        if bases.len() > SHELL_PATHS_MAX {
            return Decision::Deny(BROKEN);
        }
    }
    // `shopt -s dotglob` or `GLOBIGNORE` lets a glob match a leading `.`.
    let dotglob = cmd.contains("dotglob") || cmd.contains("GLOBIGNORE");
    let mut ask = false;
    let mut count = 0;
    for (list, removing) in [(&parsed.writes, false), (&parsed.removes, true)] {
        for w in list {
            // Brace expansion comes first in bash, before `~` and before the word is a path.
            let mut words = Vec::new();
            if !braces(w.as_str(), &mut words) {
                return Decision::Deny(BROKEN);
            }
            for t in &words {
                let Some(t) = exp(t.as_str()) else {
                    return Decision::Deny(BROKEN);
                };
                if t.is_empty() || t == "-" || device(&unmark(&t, false)) {
                    continue;
                }
                // Joined as text, then split at the first glob character: the stand-ins of the
                // working folder keep its own characters literal.
                let texts: Vec<String> = if t.starts_with('/') {
                    vec![t.clone()]
                } else if bases.is_empty() {
                    return Decision::Deny(BROKEN);
                } else {
                    bases
                        .iter()
                        .map(|b| b.join(&t).to_string_lossy().into_owned())
                        .collect()
                };
                for text in texts {
                    count += 1;
                    if count > SHELL_PATHS_MAX {
                        return Decision::Deny(BROKEN);
                    }
                    let (folder, pattern) = glob_split(&text);
                    match sets.glob_write(&folder, &pattern, removing, dotglob) {
                        None => return Decision::Deny(BROKEN),
                        Some(Decision::Silent) => {}
                        Some(Decision::Ask(_)) => ask = true,
                        Some(refused) => return refused,
                    }
                }
            }
        }
    }
    if ask {
        Decision::Ask(PROTECTED)
    } else {
        Decision::Silent
    }
}

/// `p` as literal text in a shell path ([`mark`]ed: the shell never expands the glob or brace
/// characters of the home or working folder); `None` when it is not UTF-8 or holds a
/// stand-in.
fn literal_path(p: &Path) -> Option<PathBuf> {
    p.to_str()
        .filter(|s| !has_marks(s))
        .map(|s| PathBuf::from(mark(s)))
}

/// Shell word `w` with `$HOME`, `${HOME}`, `$PWD`, `${PWD}` and a leading unquoted tilde
/// expanded: `~` / `~/…` to `home`, `~+` to `cwd`, `~user` to that user's home. A quoted `~` is
/// a stand-in and stays. `None`: a variable or tilde that cannot be expanded (no usable home,
/// an unknown user, `~-`).
fn expand(w: &str, home: Option<&Path>, cwd: Option<&Path>) -> Option<String> {
    let mut w = w.to_string();
    for (var, val) in [("HOME", home), ("PWD", cwd)] {
        let (long, short) = (format!("${{{var}}}"), format!("${var}"));
        if !w.contains(&short) && !w.contains(&long) {
            continue;
        }
        let val = val.and_then(Path::to_str)?;
        w = w.replace(&long, val).replace(&short, val);
    }
    let Some(rest) = w.strip_prefix('~') else {
        return Some(w);
    };
    let (name, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let dir = match name {
        "" => home.and_then(Path::to_str)?.to_string(),
        "+" => cwd.and_then(Path::to_str)?.to_string(),
        "-" => return None,
        user => literal_path(&user_home(user)?)?.to_str()?.to_string(),
    };
    Some(format!("{dir}{tail}"))
}

/// The home folder of the user `name` in the passwd database; `None` when there is no such
/// user or its entry has no absolute home.
fn user_home(name: &str) -> Option<PathBuf> {
    let c_name = std::ffi::CString::new(name).ok()?;
    let mut buf: Vec<libc::c_char> = vec![0; 16 * 1024];
    loop {
        // SAFETY: an all-zero `passwd` is valid (null pointers, zero ids); getpwnam_r fills it.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call and `buf.len()` is the buffer's size.
        let rc = unsafe {
            libc::getpwnam_r(
                c_name.as_ptr(),
                &mut pwd,
                buf.as_mut_ptr(),
                buf.len(),
                &mut found,
            )
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 4, 0);
            continue;
        }
        if rc != 0 || found.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        // SAFETY: `pw_dir` points to a NUL-terminated string inside `buf`, still alive here.
        let dir = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) };
        let dir = PathBuf::from(OsStr::from_bytes(dir.to_bytes()));
        return dir.is_absolute().then_some(dir);
    }
}

/// `t` (absolute) names a terminal, a null device or a standard stream, not a file.
fn device(t: &str) -> bool {
    let Some(p) = lexical(Path::new(t)) else {
        return false;
    };
    let text = p.to_string_lossy();
    matches!(
        &*text,
        "/dev/null"
            | "/dev/zero"
            | "/dev/full"
            | "/dev/stdin"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/tty"
    ) || text
        .strip_prefix("/dev/fd/")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// What follows the fixed folder of a shell path ([`glob_split`]).
#[derive(Debug, PartialEq, Eq)]
enum Pattern {
    /// No glob character: the path is the folder.
    Plain,
    /// The pattern can climb out of the folder (`..` after a glob character): anything.
    Any,
    /// The path components below the folder, the first of them a glob.
    Parts(Vec<Vec<u8>>),
}

/// The folder a shell path `text` ([`mark`]ed where literal) can match in and the pattern
/// below it: its fixed folder (up to the first glob character that is not literal), or `/`
/// when the pattern can climb out of it. The folder comes back plain, the pattern with its
/// literal characters escaped for [`glob_match`].
fn glob_split(text: &str) -> (PathBuf, Pattern) {
    let b = text.as_bytes();
    let Some(i) = b.iter().position(|c| b"*?[{(".contains(c)) else {
        return (PathBuf::from(unmark(text, false)), Pattern::Plain);
    };
    if b[i..].windows(2).any(|w| w == b"..") {
        return (PathBuf::from("/"), Pattern::Any);
    }
    let (fixed, rest) = match b[..i].iter().rposition(|c| *c == b'/') {
        Some(cut) => (&text[..=cut], &text[cut + 1..]),
        None => ("", text),
    };
    let parts = rest
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .map(|c| unmark(c, true).into_bytes())
        .collect();
    (PathBuf::from(unmark(fixed, false)), Pattern::Parts(parts))
}

/// Bash's brace expansion of `w` into `out` (`a{b,c}d`, nested groups; a sequence such as
/// `{1..9}` becomes `*`, which can match every name it gives). `false` past
/// [`SHELL_PATHS_MAX`] words.
fn braces(w: &str, out: &mut Vec<String>) -> bool {
    if out.len() > SHELL_PATHS_MAX {
        return false;
    }
    let b = w.as_bytes();
    for (i, _) in w.match_indices('{') {
        if i > 0 && matches!(b[i - 1], b'$' | b'\\') {
            continue;
        }
        let Some((end, commas)) = group(&b[i + 1..]) else {
            continue;
        };
        let close = i + 1 + end;
        let inner = &w[i + 1..close];
        let (pre, post) = (&w[..i], &w[close + 1..]);
        if commas.is_empty() {
            if sequence(inner) {
                return braces(&format!("{pre}*{post}"), out);
            }
            continue;
        }
        let mut start = 0;
        for c in commas.into_iter().chain([inner.len()]) {
            if !braces(&format!("{pre}{}{post}", &inner[start..c]), out) {
                return false;
            }
            start = c + 1;
        }
        return true;
    }
    out.push(w.to_string());
    out.len() <= SHELL_PATHS_MAX
}

/// The group after a `{`: the index of its closing `}` and of its top-level commas; `None`
/// when it is not closed.
fn group(b: &[u8]) -> Option<(usize, Vec<usize>)> {
    let (mut depth, mut commas) = (0usize, Vec::new());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'{' => depth += 1,
            b'}' if depth == 0 => return Some((i, commas)),
            b'}' => depth -= 1,
            b',' if depth == 0 => commas.push(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// `inner` is a brace sequence: `1..9`, `-3..3..2`, `a..z`.
fn sequence(inner: &str) -> bool {
    let parts: Vec<&str> = inner.split("..").collect();
    let num = |s: &str| {
        let d = s.strip_prefix('-').unwrap_or(s);
        !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
    };
    let letter = |s: &str| s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic();
    matches!(parts.len(), 2 | 3)
        && ((num(parts[0]) && num(parts[1])) || (letter(parts[0]) && letter(parts[1])))
        && parts.get(2).is_none_or(|s| num(*s))
}

/// Bash's match of one path component `name` against the glob `pat` (`*`, `?`, `[…]`, `\`);
/// a leading `.` of `name` is matched only by a literal `.` unless `dotglob`. A character
/// class (`[[:alpha:]]`) matches any character and a pattern with an extglob or zsh group
/// (`@(…)`, `!(…)`) matches any name, so the hook errs towards matching.
fn glob_match(pat: &[u8], name: &[u8], dotglob: bool) -> bool {
    // An escaped `\(` is a literal parenthesis, no group.
    let mut i = 0;
    while i < pat.len() {
        match pat[i] {
            b'\\' => i += 1,
            b'(' => return true,
            _ => {}
        }
        i += 1;
    }
    if !dotglob && name.first() == Some(&b'.') && !matches!(pat, [b'.', ..] | [b'\\', b'.', ..]) {
        return false;
    }
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if pat.get(p) == Some(&b'*') {
            p += 1;
            star = Some((p, n));
        } else if let Some(len) = one(&pat[p..], name[n]) {
            p += len;
            n += 1;
        } else if let Some((sp, sn)) = star {
            p = sp;
            n = sn + 1;
            star = Some((sp, n));
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|b| *b == b'*')
}

/// The length of the pattern item at the start of `pat` when it matches the byte `c`.
fn one(pat: &[u8], c: u8) -> Option<usize> {
    match *pat.first()? {
        b'*' => None,
        b'?' => Some(1),
        b'[' => match class(&pat[1..], c) {
            Some((hit, len)) => hit.then_some(len + 1),
            None => (c == b'[').then_some(1),
        },
        b'\\' if pat.len() > 1 => (pat[1] == c).then_some(2),
        b => (b == c).then_some(1),
    }
}

/// A bracket expression after its `[`: whether `c` is in it and its length with the closing
/// `]`; `None` when it is not closed.
fn class(pat: &[u8], c: u8) -> Option<(bool, usize)> {
    let negate = matches!(pat.first(), Some(b'!' | b'^'));
    let mut i = usize::from(negate);
    let (mut hit, mut named, mut first) = (false, false, true);
    loop {
        let b = *pat.get(i)?;
        if b == b']' && !first {
            return Some((named || hit != negate, i + 1));
        }
        first = false;
        if b == b'[' && matches!(pat.get(i + 1), Some(b':' | b'=' | b'.')) {
            let kind = pat[i + 1];
            let end = pat
                .get(i + 2..)?
                .windows(2)
                .position(|w| w[0] == kind && w[1] == b']')?;
            named = true;
            i += 2 + end + 2;
            continue;
        }
        let lo = if b == b'\\' {
            i += 1;
            *pat.get(i)?
        } else {
            b
        };
        if pat.get(i + 1) == Some(&b'-') && pat.get(i + 2).is_some_and(|e| *e != b']') {
            hit |= lo <= c && c <= pat[i + 2];
            i += 3;
        } else {
            hit |= lo == c;
            i += 1;
        }
    }
}

// ---- what a shell command writes ----------------------------------------------------------------

/// What the hook reads from a shell command: the words it writes to and the folders it changes
/// to, both as written ([`mark`]ed where quoted).
#[derive(Debug, Default)]
struct Parsed {
    writes: Vec<String>,
    /// The words of the writes that remove, move or change the permissions of what they name:
    /// a folder holding vr-ide's config folder is refused for them (D-WS2-46).
    removes: Vec<String>,
    dirs: Vec<String>,
}

/// Characters that mean something to brace expansion, a glob or tilde expansion; quoted, they
/// are kept as a private-use stand-in ([`mark`]) so they stay literal.
const SPECIAL: &str = "*?[]{},\\()|~";
/// The first of the stand-ins: `MARK + c` stands for the quoted ASCII `c`. Plane 16's private
/// use area, which no icon font uses (Nerd Fonts' icons lie in the BMP's area and plane 15), so
/// a command that holds one is refused without refusing icons.
const MARK: u32 = 0x10_0000;

/// `c` as a literal: its stand-in when it is one of [`SPECIAL`].
fn literal(c: char) -> char {
    if SPECIAL.contains(c) {
        char::from_u32(MARK + c as u32).unwrap_or(c)
    } else {
        c
    }
}

/// Every [`SPECIAL`] character of `s` made literal (a path the shell does not expand).
fn mark(s: &str) -> String {
    s.chars().map(literal).collect()
}

/// `s` with its stand-ins turned back: into the plain character, or with `escape` into a
/// backslash and the character (literal in a glob pattern).
fn unmark(s: &str, escape: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match u32::from(c).checked_sub(MARK).filter(|d| *d < 0x80) {
            Some(d) => {
                if escape {
                    out.push('\\');
                }
                out.push(char::from(d as u8));
            }
            None => out.push(c),
        }
    }
    out
}

/// `s` holds a stand-in character itself (from the command text, not from [`mark`]).
fn has_marks(s: &str) -> bool {
    s.chars()
        .any(|c| (MARK..MARK + 0x80).contains(&u32::from(c)))
}

/// A piece of a command.
#[derive(Debug)]
enum Tok {
    Word(String),
    /// Ends a simple command: `;`, `|`, `&`, `(`, `)`, a backquote, a line break.
    Sep,
    Redir(Redir),
}

/// A redirection; the word after it is its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Redir {
    /// `>`, `>>`, `>|`, `&>`, `&>>`, `<>`: a file written.
    Out,
    /// `>&`: a file descriptor, or a file written when the word is none.
    OutDup,
    /// `<`, `<&`: read.
    In,
    /// `<<<`: the word is the command's input.
    Str,
    /// `<<`, `<<-`: a here-document's delimiter.
    Here,
}

/// The word being read and what follows from it.
#[derive(Default)]
struct Lexer {
    toks: Vec<Tok>,
    cur: String,
    /// A word has begun (an empty quoted word counts).
    started: bool,
    /// The word holds a quote or a backslash.
    quoted: bool,
    /// The next word is a here-document's delimiter (with leading tabs stripped: `<<-`).
    delim_next: Option<bool>,
    /// Here-documents whose text starts on the next line.
    heres: Vec<(String, bool)>,
    /// The commands of a `$(…)` or backquote pair inside double quotes, read as scripts.
    scripts: Vec<String>,
}

impl Lexer {
    /// A `(` here opens an extglob or zsh group glued to the word's text (`.cl@(aude)`,
    /// `!(x)`): the text ends in a character such a group follows, and the word is a program's
    /// argument or a redirection's target. In a command word's place (`if(…)`, `then(…)`,
    /// `!(…)`, `f() {…}`) it starts a subshell or a function, as in bash.
    fn group_here(&self) -> bool {
        let glued = self
            .cur
            .chars()
            .last()
            .is_some_and(|l| l.is_alphanumeric() || "@!+?*._-/~]".contains(l));
        if !glued {
            return false;
        }
        let from = self
            .toks
            .iter()
            .rposition(|t| matches!(t, Tok::Sep))
            .map_or(0, |i| i + 1);
        let (mut program, mut target) = (false, false);
        for t in &self.toks[from..] {
            match t {
                Tok::Redir(_) => target = true,
                Tok::Word(w) => {
                    program |= !target && !assignment(w) && !KEYWORDS.contains(&w.as_str());
                    target = false;
                }
                Tok::Sep => {}
            }
        }
        program || target
    }

    fn flush(&mut self) {
        if !self.started {
            return;
        }
        let w = std::mem::take(&mut self.cur);
        (self.started, self.quoted) = (false, false);
        if let Some(strip) = self.delim_next.take() {
            self.heres.push((unmark(&w, false), strip));
        }
        self.toks.push(Tok::Word(w));
    }

    /// A redirection: unquoted digits just before it are its file descriptor, not a word.
    fn redir(&mut self, r: Redir) {
        if !self.quoted && !self.cur.is_empty() && self.cur.bytes().all(|b| b.is_ascii_digit()) {
            self.cur.clear();
            (self.started, self.quoted) = (false, false);
        } else {
            self.flush();
        }
        self.toks.push(Tok::Redir(r));
    }
}

/// `cmd` split into words, separators and redirections (quotes removed: `'…'`, `"…"` with its
/// backslash escapes; a backslash keeps the next character; `#` at a word's start ends the
/// line), the text of each here-document, and the commands substituted inside double quotes.
fn tokens(cmd: &str) -> (Vec<Tok>, Vec<String>, Vec<String>) {
    let mut lx = Lexer::default();
    let mut bodies = Vec::new();
    let mut chars = cmd.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                (lx.started, lx.quoted) = (true, true);
                for d in chars.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    lx.cur.push(literal(d));
                }
            }
            '"' => {
                (lx.started, lx.quoted) = (true, true);
                while let Some(d) = chars.next() {
                    match d {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some(&e) if matches!(e, '"' | '\\' | '$' | '`') => {
                                chars.next();
                                lx.cur.push(literal(e));
                            }
                            Some('\n') => {
                                chars.next();
                            }
                            _ => lx.cur.push(literal('\\')),
                        },
                        // Command substitution still runs inside double quotes.
                        '$' if chars.peek() == Some(&'(') => {
                            chars.next();
                            let inner = substitution(&mut chars);
                            lx.cur.push_str(&mark(&format!("$({inner})")));
                            lx.scripts.push(inner);
                        }
                        '`' => {
                            let mut inner = String::new();
                            while let Some(e) = chars.next() {
                                match e {
                                    '`' => break,
                                    '\\' => match chars.next() {
                                        Some(f) if matches!(f, '$' | '`' | '\\') => inner.push(f),
                                        Some(f) => {
                                            inner.push('\\');
                                            inner.push(f);
                                        }
                                        None => {}
                                    },
                                    _ => inner.push(e),
                                }
                            }
                            lx.cur.push_str(&mark(&format!("`{inner}`")));
                            lx.scripts.push(inner);
                        }
                        _ => lx.cur.push(literal(d)),
                    }
                }
            }
            '\\' => {
                if let Some(e) = chars.next()
                    && e != '\n'
                {
                    (lx.started, lx.quoted) = (true, true);
                    lx.cur.push(literal(e));
                }
            }
            // An extglob or zsh group right after an argument's text (`.cl@(aude)`, `!(x)`):
            // part of the word, a glob that can match anything ([`glob_match`]). Not after `$`
            // (`$(…)`) or `=` (an array), nor glued to a command word ([`Lexer::group_here`]).
            '(' if lx.group_here() => {
                lx.cur.push('(');
                let mut depth = 1u32;
                for d in chars.by_ref() {
                    lx.cur.push(d);
                    match d {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                }
            }
            '#' if !lx.started => while chars.next_if(|d| *d != '\n').is_some() {},
            '\n' => {
                lx.flush();
                lx.toks.push(Tok::Sep);
                for (delim, strip) in std::mem::take(&mut lx.heres) {
                    bodies.push(here_body(&mut chars, &delim, strip));
                }
            }
            '>' => {
                let r = if chars.next_if_eq(&'&').is_some() {
                    Redir::OutDup
                } else {
                    let _ = chars.next_if(|d| matches!(d, '>' | '|'));
                    Redir::Out
                };
                lx.redir(r);
            }
            '<' => {
                let r = if chars.next_if_eq(&'<').is_some() {
                    if chars.next_if_eq(&'<').is_some() {
                        Redir::Str
                    } else {
                        let strip = chars.next_if_eq(&'-').is_some();
                        lx.redir(Redir::Here);
                        lx.delim_next = Some(strip);
                        continue;
                    }
                } else if chars.next_if_eq(&'>').is_some() {
                    Redir::Out
                } else {
                    let _ = chars.next_if_eq(&'&');
                    Redir::In
                };
                lx.redir(r);
            }
            '&' if chars.peek() == Some(&'>') => {
                chars.next();
                let _ = chars.next_if_eq(&'>');
                lx.redir(Redir::Out);
            }
            c if c.is_whitespace() => lx.flush(),
            ';' | '|' | '&' | '(' | ')' | '`' => {
                lx.flush();
                lx.toks.push(Tok::Sep);
            }
            c => {
                lx.started = true;
                lx.cur.push(c);
            }
        }
    }
    lx.flush();
    (lx.toks, bodies, lx.scripts)
}

/// The text of a `$(…)` after its `(`, up to its closing `)` (taken off `chars`), across nested
/// parentheses, quotes and backslashes.
fn substitution(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut out = String::new();
    let mut depth = 1u32;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(c);
                out.extend(chars.next());
                continue;
            }
            '\'' | '"' => {
                out.push(c);
                while let Some(e) = chars.next() {
                    out.push(e);
                    if e == c {
                        break;
                    }
                    if e == '\\'
                        && c == '"'
                        && let Some(f) = chars.next()
                    {
                        out.push(f);
                    }
                }
                continue;
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// The lines of a here-document up to its `delim` line (all that is left when there is none).
fn here_body(chars: &mut Peekable<Chars<'_>>, delim: &str, strip: bool) -> String {
    let mut body = String::new();
    while chars.peek().is_some() {
        let mut line = String::new();
        while let Some(c) = chars.next_if(|c| *c != '\n') {
            line.push(c);
        }
        chars.next();
        let key = if strip {
            line.trim_start_matches('\t')
        } else {
            &line
        };
        if key == delim {
            break;
        }
        body.push_str(&line);
        body.push('\n');
    }
    body
}

/// Adds what `cmd` writes and changes to into `out`; `depth` counts the commands it is nested in.
fn read_command(cmd: &str, depth: u8, out: &mut Parsed) {
    let (toks, bodies, scripts) = tokens(cmd);
    if depth < NEST_MAX {
        for s in &scripts {
            read_command(s, depth + 1, out);
        }
    }
    let mut words: Vec<String> = Vec::new();
    let mut stdin_shell = false;
    let mut strings: Vec<String> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Word(w) => words.push(w.clone()),
            Tok::Sep => {
                stdin_shell |= simple(&words, depth, out);
                words.clear();
            }
            Tok::Redir(r) => {
                if let Some(Tok::Word(w)) = toks.get(i + 1) {
                    let fd = w == "-" || (!w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()));
                    if *r == Redir::Out || (*r == Redir::OutDup && !fd) {
                        out.writes.push(w.clone());
                    } else if *r == Redir::Str {
                        strings.push(unmark(w, false));
                    }
                    i += 1;
                }
            }
        }
        i += 1;
    }
    stdin_shell |= simple(&words, depth, out);
    // A here-document or a here-string fed to a shell is a script.
    if stdin_shell && depth < NEST_MAX {
        for b in bodies.iter().chain(&strings) {
            read_command(b, depth + 1, out);
        }
    }
}

/// Words before a command that are no program: shell keywords.
const KEYWORDS: [&str; 11] = [
    "!", "{", "}", "if", "then", "else", "elif", "do", "while", "until", "time",
];
/// Programs that run the command after their own options.
const WRAPPERS: [&str; 12] = [
    "sudo", "doas", "env", "command", "builtin", "exec", "nice", "nohup", "timeout", "stdbuf",
    "ionice", "xargs",
];
/// Options of [`WRAPPERS`] that take the next word as their value.
const WRAPPER_VALUES: [&str; 20] = [
    "-u", "-g", "-n", "-C", "-D", "-p", "-U", "-s", "-k", "-I", "-P", "-d", "-a", "-L", "-o", "-e",
    "-E", "-h", "-t", "-S",
];
/// Of [`CHANGES_ARGS`], those that remove, move or change the permissions of a path: a folder
/// holding vr-ide's config folder is refused for them (D-WS2-46).
const REMOVES: [&str; 21] = [
    "rm",
    "rmdir",
    "shred",
    "rename",
    "mv",
    "chmod",
    "chown",
    "chgrp",
    "chattr",
    "setfacl",
    "remove-item",
    "ri",
    "del",
    "erase",
    "rd",
    "move-item",
    "mi",
    "move",
    "rename-item",
    "ren",
    "rni",
];
/// Programs that change every path they are given (PowerShell's cmdlets and aliases too).
const CHANGES_ARGS: [&str; 44] = [
    "rm",
    "gzip",
    "gunzip",
    "bzip2",
    "bunzip2",
    "xz",
    "unxz",
    "zstd",
    "rename",
    "rmdir",
    "unlink",
    "shred",
    "truncate",
    "touch",
    "mkdir",
    "mkfifo",
    "mknod",
    "chmod",
    "chown",
    "chgrp",
    "chattr",
    "setfacl",
    "mv",
    "tee",
    "remove-item",
    "ri",
    "del",
    "erase",
    "rd",
    "move-item",
    "mi",
    "move",
    "rename-item",
    "ren",
    "rni",
    "set-content",
    "sc",
    "add-content",
    "ac",
    "out-file",
    "new-item",
    "ni",
    "clear-content",
    "clc",
];
/// Programs that write to their last path or their target folder.
const COPIES_TO: [&str; 9] = [
    "cp",
    "ln",
    "link",
    "install",
    "rsync",
    "scp",
    "copy-item",
    "cpi",
    "copy",
];
/// Shells: `-c` takes a script; with no script they read one from stdin.
const SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "fish"];

/// One simple command's `words`: skips assignments, keywords and wrappers, then adds what its
/// program writes ([`writes_of`]). True when it is a shell reading its script from stdin.
fn simple(words: &[String], depth: u8, out: &mut Parsed) -> bool {
    let mut rest = words;
    while let Some(first) = rest.first() {
        let name = program(first);
        if assignment(first) || KEYWORDS.contains(&name.as_str()) {
            rest = &rest[1..];
        } else if WRAPPERS.contains(&name.as_str()) {
            rest = &rest[1..];
            while let Some(w) = rest.first() {
                if WRAPPER_VALUES.contains(&w.as_str()) {
                    rest = rest.get(2..).unwrap_or_default();
                } else if w.starts_with('-') || assignment(w) || duration(w) {
                    rest = &rest[1..];
                } else {
                    break;
                }
            }
        } else {
            return writes_of(&name, &rest[1..], depth, out);
        }
    }
    false
}

/// The program a command word names: its last path part, lower case (PowerShell's cmdlets).
fn program(w: &str) -> String {
    w.rsplit('/').next().unwrap_or(w).to_ascii_lowercase()
}

/// `NAME=value` before a command.
fn assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(n, _)| {
        n.bytes().next().is_some_and(|b| !b.is_ascii_digit())
            && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// A number or a duration (`timeout 10s`, `nice 5`).
fn duration(w: &str) -> bool {
    !w.is_empty()
        && w.bytes()
            .all(|b| b.is_ascii_digit() || b".smhd".contains(&b))
}

/// The words of `args` that are no option (all after `--`), leaving out the value after each
/// option in `valued`.
fn plain<'a>(args: &'a [String], valued: &[&str]) -> Vec<&'a String> {
    let mut out = Vec::new();
    let mut options = true;
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if options && a == "--" {
            options = false;
        } else if options && a.starts_with('-') && a != "-" {
            skip = valued.contains(&a.as_str());
        } else {
            out.push(a);
        }
    }
    out
}

/// The values `args` gives the options `names`: the next word; the text after `=`
/// (`--name=value`); for a short option (`-o`, compared exactly) the text glued to it
/// (`-ovalue`) or the next word after a cluster it ends (`-so file`). A longer name is compared
/// in any case (PowerShell's `-Destination`).
fn values(args: &[String], names: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        for n in names {
            let short = n.len() == 2;
            let same = |x: &str| {
                if short {
                    x == *n
                } else {
                    x.eq_ignore_ascii_case(n)
                }
            };
            let next = || args.get(i + 1).cloned();
            if same(a.as_str()) {
                out.extend(next());
            } else if a.get(..n.len()).is_some_and(same) {
                let rest = &a[n.len()..];
                if n.starts_with("--") {
                    out.extend(rest.strip_prefix('=').map(str::to_string));
                } else if short {
                    out.push(rest.to_string());
                }
            } else if short
                && cluster(a, false).is_some_and(|c| c.len() > 1 && c.ends_with(&n[1..]))
            {
                out.extend(next());
            }
        }
    }
    out
}

/// A single-dash cluster of letters (`-xzf`), or `tar`'s old-style first word (`xzf`).
fn cluster(a: &str, first: bool) -> Option<&str> {
    let letters = match a.strip_prefix('-') {
        Some(r) if !r.starts_with('-') => r,
        Some(_) => return None,
        None if first => a,
        None => return None,
    };
    (!letters.is_empty() && letters.bytes().all(|b| b.is_ascii_alphabetic())).then_some(letters)
}

/// Adds what `prog` run with `args` writes, and the folders it works in, to `out`. True when it
/// is a shell reading its script from stdin.
fn writes_of(prog: &str, args: &[String], depth: u8, out: &mut Parsed) -> bool {
    let w = &mut out.writes;
    match prog {
        "cd" | "pushd" | "chdir" | "set-location" | "sl" | "push-location" => {
            let to = plain(args, &[]).first().map(|d| d.to_string());
            out.dirs.push(to.unwrap_or_else(|| "~".into()));
            return false;
        }
        p if CHANGES_ARGS.contains(&p) => {
            w.extend(plain(args, &[]).into_iter().cloned());
            w.extend(values(args, &["--target-directory"]));
            if matches!(p, "mv" | "move-item" | "mi" | "move") {
                out.removes.extend(move_sources(args).into_iter().cloned());
            } else if REMOVES.contains(&p) {
                out.removes.extend(plain(args, &[]).into_iter().cloned());
                out.removes.extend(values(args, &["--target-directory"]));
            }
        }
        p if COPIES_TO.contains(&p) => {
            let all = plain(args, &[]);
            // rsync's and scp's `-t` is no target folder (`rsync -at`: keep times).
            let to = if matches!(p, "rsync" | "scp") {
                Vec::new()
            } else {
                values(args, &["-t", "--target-directory", "-destination"])
            };
            // A hard link is the same file under a second name: a later write to the link is a
            // write to its source, so the source counts as written now.
            let symbolic = args.iter().any(|a| {
                a.eq_ignore_ascii_case("--symbolic")
                    || cluster(a, false).is_some_and(|c| c.contains('s'))
            });
            // `cp -l` / `--link` makes hard links too.
            let cp_link = p == "cp"
                && args.iter().any(|a| {
                    a.eq_ignore_ascii_case("--link")
                        || cluster(a, false).is_some_and(|c| c.contains('l'))
                });
            if (matches!(p, "ln" | "link") && !symbolic) || cp_link {
                w.extend(all.iter().map(|a| a.to_string()));
            }
            let dest: Vec<String> =
                if p == "install" && args.iter().any(|a| a == "-d" || a == "--directory") {
                    all.into_iter().cloned().collect()
                } else if !to.is_empty() {
                    to
                } else if let Some(last) = all.last().filter(|_| all.len() >= 2) {
                    // rsync / scp to `host:path` writes on another machine.
                    let remote = matches!(p, "rsync" | "scp")
                        && last
                            .find(':')
                            .is_some_and(|c| last.find('/').is_none_or(|s| c < s));
                    if remote {
                        Vec::new()
                    } else {
                        vec![last.to_string()]
                    }
                } else if matches!(p, "ln" | "link") {
                    vec![".".into()]
                } else {
                    Vec::new()
                };
            // `rsync --delete…` / `--del` removes what the destination holds beyond the source.
            if p == "rsync"
                && args
                    .iter()
                    .any(|a| a == "--del" || a.starts_with("--delete"))
            {
                out.removes.extend(dest.iter().cloned());
            }
            w.extend(dest);
        }
        "dd" => w.extend(
            args.iter()
                .filter_map(|a| a.strip_prefix("of=").map(str::to_string)),
        ),
        "curl" => {
            w.extend(values(args, &["-o", "--output", "--output-dir"]));
            if args
                .iter()
                .any(|a| a == "-O" || a.starts_with("--remote-name"))
            {
                w.push(".".into());
            }
        }
        "wget" => {
            let to = values(
                args,
                &["-O", "--output-document", "-P", "--directory-prefix"],
            );
            if to.is_empty() {
                w.push(".".into());
            }
            w.extend(to);
            w.extend(values(
                args,
                &["-o", "--output-file", "-a", "--append-output"],
            ));
        }
        "sort" => w.extend(values(args, &["-o", "--output"])),
        "unzip" => {
            let to = values(args, &["-d"]);
            if to.is_empty() {
                w.push(".".into());
            }
            w.extend(to);
        }
        "tar" => {
            let modes: String = args
                .iter()
                .enumerate()
                .filter_map(|(i, a)| cluster(a, i == 0))
                .collect();
            let long = |names: &[&str]| args.iter().any(|a| names.contains(&a.as_str()));
            if modes.contains('x') || long(&["--extract", "--get"]) {
                // Into the working folder or `-C`'s (a folder it changes to).
                w.push(".".into());
            }
            if modes.contains(['c', 'r', 'u', 'A'])
                || long(&["--create", "--append", "--update", "--concatenate"])
            {
                for (i, a) in args.iter().enumerate() {
                    if cluster(a, i == 0).is_some_and(|c| c.ends_with('f')) {
                        w.extend(args.get(i + 1).cloned());
                    }
                }
                w.extend(values(args, &["--file"]));
            }
        }
        "git" => {
            let mut i = 0;
            while let Some(a) = args.get(i) {
                if matches!(a.as_str(), "-C" | "-c") {
                    i += 2;
                } else if a.starts_with('-') {
                    i += 1;
                } else {
                    break;
                }
            }
            let sub = args.get(i).map(String::as_str);
            let rest = plain(args.get(i + 1..).unwrap_or_default(), &[]);
            match sub {
                Some("clone") => w.push(rest.get(1).map_or(".".into(), |d| d.to_string())),
                Some("init") => w.push(rest.first().map_or(".".into(), |d| d.to_string())),
                Some("worktree") if rest.first().is_some_and(|a| *a == "add") => {
                    w.extend(rest.get(1).map(|d| d.to_string()));
                }
                Some("rm" | "mv") => {
                    w.push(".".into());
                    w.extend(rest.iter().map(|d| d.to_string()));
                }
                // These change the working tree of the repository the command runs in.
                Some(
                    "checkout" | "switch" | "restore" | "reset" | "apply" | "am" | "stash"
                    | "clean" | "pull" | "merge" | "rebase" | "cherry-pick" | "revert" | "commit",
                ) => w.push(".".into()),
                _ => {}
            }
        }
        "patch" => {
            // The files a patch changes are named inside it; the working folder (or `-d`'s)
            // and the files given stand for them.
            w.push(".".into());
            w.extend(
                plain(
                    args,
                    &["-p", "-i", "-o", "-r", "-d", "-D", "-B", "-F", "-z"],
                )
                .into_iter()
                .cloned(),
            );
            w.extend(values(
                args,
                &["-o", "--output", "-d", "--directory", "-r", "--reject-file"],
            ));
        }
        "sed" | "perl" => {
            let in_place = args.iter().any(|a| {
                a.starts_with("--in-place")
                    || (a.starts_with('-') && !a.starts_with("--") && a[1..].contains('i'))
            });
            if in_place {
                let valued: &[&str] = if prog == "sed" {
                    &["-e", "-f", "-l", "--expression", "--file", "--line-length"]
                } else {
                    &["-e", "-E"]
                };
                let given = args.iter().any(|a| {
                    valued.contains(&a.as_str())
                        || a.starts_with("--expression=")
                        || a.starts_with("--file=")
                });
                let files = plain(args, valued);
                // Without `-e` the first word is the script.
                let skip = usize::from(!given);
                w.extend(files.into_iter().skip(skip).cloned());
            }
        }
        "find" => {
            let starts: Vec<String> = args
                .iter()
                .skip_while(|a| matches!(a.as_str(), "-H" | "-L" | "-P"))
                .take_while(|a| !a.starts_with('-') && !matches!(a.as_str(), "(" | "!"))
                .cloned()
                .collect();
            // `changes`: it deletes or runs a writing program on what it finds; `removes`: one
            // that removes, moves or changes permissions (D-WS2-46 for its start folders).
            let (mut changes, mut removes) = (false, false);
            let mut i = 0;
            while let Some(a) = args.get(i) {
                match a.as_str() {
                    "-delete" => (changes, removes) = (true, true),
                    "-exec" | "-execdir" | "-ok" | "-okdir" => {
                        let from = i + 1;
                        let end = args[from..]
                            .iter()
                            .position(|a| a == ";" || a == "+")
                            .map_or(args.len(), |n| from + n);
                        if depth < NEST_MAX {
                            let mut inner = Parsed::default();
                            simple(&args[from..end], depth + 1, &mut inner);
                            changes |= !inner.writes.is_empty();
                            removes |= !inner.removes.is_empty();
                            w.extend(inner.writes.into_iter().filter(|t| !t.contains("{}")));
                            out.removes
                                .extend(inner.removes.into_iter().filter(|t| !t.contains("{}")));
                        }
                        i = end;
                    }
                    "-fprint" | "-fprint0" | "-fprintf" | "-fls" => {
                        w.extend(args.get(i + 1).cloned());
                    }
                    _ => {}
                }
                i += 1;
            }
            if changes {
                let starts = if starts.is_empty() {
                    vec![".".to_string()]
                } else {
                    starts
                };
                if removes {
                    out.removes.extend(starts.iter().cloned());
                }
                w.extend(starts);
            }
        }
        "mktemp" => {
            let tmp = std::env::var_os("TMPDIR")
                .map(PathBuf::from)
                .filter(|t| t.is_absolute())
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            let tmp = tmp.to_string_lossy().into_owned();
            // `--tmpdir` takes its folder only as `--tmpdir=<dir>`.
            let mut dir = values(args, &["-p"]);
            dir.extend(
                args.iter()
                    .filter_map(|a| a.strip_prefix("--tmpdir=").map(str::to_string)),
            );
            let template = plain(args, &["-p", "--suffix"]);
            let in_tmp = args.iter().any(|a| a == "-t" || a == "--tmpdir");
            if !dir.is_empty() {
                w.extend(dir);
            } else if template.is_empty() || in_tmp {
                w.push(mark(&tmp));
            } else {
                w.extend(template.into_iter().cloned());
            }
        }
        p if SHELLS.contains(&p) => {
            // With `-c` the script is the first word after it that is no option.
            let script = args
                .iter()
                .position(|a| cluster(a, false).is_some_and(|c| c.contains('c')))
                .and_then(|i| shell_operand(&args[i + 1..]));
            return match script {
                Some(s) => {
                    if depth < NEST_MAX {
                        read_command(&unmark(s, false), depth + 1, out);
                    }
                    false
                }
                None => {
                    args.iter()
                        .any(|a| cluster(a, false).is_some_and(|c| c.contains('s')))
                        || shell_operand(args).is_none_or(|f| reads_stdin(f))
                }
            };
        }
        // `. /dev/stdin <<< '…'` runs its input as a script.
        "." | "source" => {
            return plain(args, &[]).first().is_some_and(|f| reads_stdin(f));
        }
        "eval" if depth < NEST_MAX => {
            let text: Vec<&str> = plain(args, &[]).into_iter().map(String::as_str).collect();
            read_command(&unmark(&text.join(" "), false), depth + 1, out);
        }
        _ => {}
    }
    // `-C <dir>` / `--directory=<dir>` (git, make, tar) works in that folder.
    out.dirs.extend(values(args, &["-C", "--directory"]));
    false
}

/// The first word of a shell's `args` that is no option: options start with `-` or `+`
/// (`-e`, `+x`); `-o` / `+o` / `-O` / `+O` / `--rcfile` / `--init-file` take the next word;
/// after `--` the next word is it.
fn shell_operand(args: &[String]) -> Option<&String> {
    let mut j = 0;
    while let Some(a) = args.get(j) {
        if a == "--" {
            return args.get(j + 1);
        } else if matches!(
            a.as_str(),
            "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file"
        ) {
            j += 2;
        } else if a.len() > 1 && (a.starts_with('-') || a.starts_with('+')) {
            j += 1;
        } else {
            return Some(a);
        }
    }
    None
}

/// What `mv` (or PowerShell's `Move-Item`) moves away: its words that are no option, without
/// the destination (the last one, or the value of `-t`, `--target-directory`, `-Destination`).
/// `mv` cannot replace a non-empty folder, so only the sources can remove one (D-WS2-48).
fn move_sources(args: &[String]) -> Vec<&String> {
    let mut out = Vec::new();
    let (mut options, mut skip) = (true, false);
    for a in args {
        if skip {
            skip = false;
        } else if options && a == "--" {
            options = false;
        } else if options && a.starts_with('-') && a != "-" {
            // As [`values`] reads them: `-t dir`, `-ft dir`, `-tdir` (no value after it).
            let short_t = a == "-t"
                || (!a.starts_with("-t") && cluster(a, false).is_some_and(|c| c.ends_with('t')));
            skip = short_t || a == "--target-directory" || a.eq_ignore_ascii_case("-destination");
        } else {
            out.push(a);
        }
    }
    if values(args, &["-t", "--target-directory", "-destination"]).is_empty() {
        out.pop();
    }
    out
}

/// `f` names the standard input: a shell given it runs what it reads there.
fn reads_stdin(f: &str) -> bool {
    matches!(f, "-" | "/dev/stdin" | "/dev/fd/0" | "/proc/self/fd/0")
}

/// The file an edit tool changes, absolute. `None`: the input does not have the shape claude
/// documents.
fn edited_path(tool: &str, v: &Value) -> Option<PathBuf> {
    let input = v.get("tool_input")?.as_object()?;
    let cwd = match v.get("cwd") {
        None | Some(Value::Null) => None,
        Some(c) => Some(PathBuf::from(c.as_str()?)).filter(|c| c.is_absolute()),
    };
    let key = if tool == "NotebookEdit" {
        "notebook_path"
    } else {
        "file_path"
    };
    absolute(input.get(key)?.as_str()?, cwd.as_deref())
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

/// Each folder as written (with `..` folded) and resolved, when it resolves.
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
