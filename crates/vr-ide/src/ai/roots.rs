//! The workspace grant (P4-6; spec Track T item 12, AC-T13, AC-T14; D130–D132): a local claude
//! session vr-ide starts may read and edit every open local workspace root without a prompt,
//! and loses a root the moment it leaves the workspace. vr-ide code does all of it; nothing is
//! asked of the model:
//!
//! 1. Start ([`for_session`], [`start_args`], [`allow_rules`], [`hook_entry`]): after
//!    `--settings <file>` claude gets `--add-dir <root>` per local root and `--permission-mode
//!    acceptEdits` (away mode's `dontAsk` when the session starts away, so the argv never
//!    overrides it); the one code-written settings file (P4-2c) gets `Read(//<root>/**)` and
//!    `Edit(//<root>/**)` allows (claude's docs: Read rules cover Glob and Grep, Edit rules
//!    every tool that edits files) and a PreToolUse hook, `vr-ide hook-roots <roots file>`.
//!    Bash keeps its prompts; nothing under `.claude/` is ever allowed.
//! 2. The roots file `<state>/ai-usage/<stem>.roots` (0600, next to the settings file, gone
//!    with it): the current local roots and the ones taken back from this session. vr-ide
//!    rewrites it atomically on every root change ([`sync`]); one it cannot rewrite is removed,
//!    which makes the hook refuse every file tool (fail closed).
//! 3. The hook ([`run_hook`], [`decide`]), on every Read/Glob/Grep/Edit/Write/MultiEdit/
//!    NotebookEdit call: a path in a taken-back root and in no current root is denied (exit 2,
//!    the reason on stderr: claude's docs say this blocks the call before its permission rules,
//!    allows and `--add-dir` included); a `.claude` path inside a current root is "ask"; the
//!    rest is left to claude's own rules (a file outside every root still prompts). A path is
//!    checked as written, with `..` folded, and with every link resolved; input or a roots
//!    file it cannot read refuses the call. claude does not re-read a `--settings` file
//!    (ai/away.rs), so the roots file is what changes while a session runs; a root added then
//!    is current (no deny) and claude's own prompt applies to it.
//!
//! A remote window's sessions run on the server and never get any of it (D131).

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use rustix::fs::{FileType, Mode, OFlags};
use serde_json::{Value, json};
use vr_config::AiTool;

use crate::app::App;

/// The tools the hook checks; claude runs it for these only.
pub const TOOLS: [&str; 7] = [
    "Read",
    "Glob",
    "Grep",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
];
/// The PreToolUse matcher naming [`TOOLS`] (claude: a `|` list of exact names).
pub const MATCHER: &str = "Read|Glob|Grep|Edit|Write|MultiEdit|NotebookEdit";
/// Seconds claude gives the hook; a timeout blocks the call (`onFailure: "block"`).
pub const HOOK_TIMEOUT: u64 = 10;
/// The permission mode of a granted session.
pub const ACCEPT_EDITS: &str = "acceptEdits";
/// The roots file's name ends so (the stem is the settings file's).
pub const ROOTS_EXT: &str = ".roots";
/// Bytes of the hook's input read at most.
pub const INPUT_MAX: u64 = 1024 * 1024;
/// Bytes of a roots file read at most.
pub const FILE_MAX: u64 = 1024 * 1024;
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
/// Why a `.claude` path is put to the user.
pub const PROTECTED: &str = "vr-ide never pre-approves files under .claude/: the user decides.";

/// The current roots of a session and the ones taken back from it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Roots {
    pub current: Vec<PathBuf>,
    pub revoked: Vec<PathBuf>,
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

// ---- start --------------------------------------------------------------------------------------

/// The local roots of the window's workspace (none in a remote window).
pub fn local_roots(app: &App) -> Vec<PathBuf> {
    if app.is_remote() {
        return Vec::new();
    }
    app.workspace
        .roots()
        .iter()
        .filter_map(|r| r.local())
        .map(|l| l.as_path().to_path_buf())
        .collect()
}

/// The roots a new session of `tool` is granted, or `None` when it gets no grant: the setting
/// is off, the window is remote, or the tool is not claude.
pub fn for_session(app: &App, tool: &AiTool) -> Option<Vec<PathBuf>> {
    if !app.settings.ai_edit_all_workspaces
        || app.is_remote()
        || tool.name != super::spawn::TEAM_TOOL
    {
        return None;
    }
    // place: guarded (local window only): `--add-dir` of a folder that is gone fails claude.
    Some(
        local_roots(app)
            .into_iter()
            .filter(|p| p.is_dir())
            .collect(),
    )
}

/// The argv after `--settings <file>`: `--add-dir <root>` each, then `--permission-mode
/// <mode>`, a flag, so whatever follows is never taken as one more folder.
pub fn start_args(roots: &[PathBuf], mode: &str) -> Vec<OsString> {
    let mut out = Vec::with_capacity(roots.len() * 2 + 2);
    for r in roots {
        out.push(OsString::from("--add-dir"));
        out.push(r.clone().into_os_string());
    }
    out.push(OsString::from("--permission-mode"));
    out.push(OsString::from(mode));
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

/// The settings' PreToolUse entry running `command` for every file tool.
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
    /// The roots given at start (`--add-dir`).
    pub start: Vec<PathBuf>,
    /// Every root that was current for this session at some point.
    granted: BTreeSet<PathBuf>,
    /// The file could not be kept current and was removed: it is never made again.
    pub(crate) broken: bool,
}

impl RootsFile {
    /// Makes the file `name` in the usage folder `dir` (new, 0600, no link followed) holding
    /// `roots` as current.
    pub(crate) fn create(
        dir: &std::os::fd::OwnedFd,
        dir_path: &Path,
        name: &str,
        roots: &[PathBuf],
    ) -> io::Result<RootsFile> {
        #[cfg(test)]
        if FAIL_NEXT_CREATE.with(|f| f.replace(false)) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let body = render(&Roots {
            current: roots.to_vec(),
            revoked: Vec::new(),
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
            start: roots.to_vec(),
            granted: roots.iter().cloned().collect(),
            broken: false,
        })
    }

    /// The file now holds `current`; every root granted before and not in `current` is
    /// revoked.
    fn write(&mut self, current: &[PathBuf]) -> io::Result<()> {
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
/// file that cannot be rewritten is removed (its hook then refuses every file tool) and the
/// user is told once per window.
pub fn sync(app: &mut App) {
    if app.is_remote() {
        return;
    }
    let current = local_roots(app);
    let mut failed = false;
    for s in &mut app.ai.sessions {
        let Some(f) = s.usage_files.as_mut().and_then(|u| u.roots.as_mut()) else {
            continue;
        };
        if f.broken {
            continue;
        }
        if f.write(&current).is_err() {
            f.broken = true;
            failed = true;
            // remove_file never follows a link.
            let _ = std::fs::remove_file(&f.path);
        }
    }
    if failed && !app.ai.roots_warned {
        app.ai.roots_warned = true;
        let text = app.t("ai_roots.sync_failed");
        app.warn(text);
    }
}

// ---- the roots file -----------------------------------------------------------------------------

/// The file's text: [`HEADER`], `+<path>` per current root, `-<path>` per revoked one, [`END`].
/// A path that is not absolute or holds a line break is left out (it is never granted either).
pub fn render(r: &Roots) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(HEADER.as_bytes());
    out.push(b'\n');
    for (mark, list) in [(b'+', &r.current), (b'-', &r.revoked)] {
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

/// The roots in `bytes`; `None` unless it is exactly what [`render`] writes.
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

// ---- the hook -----------------------------------------------------------------------------------

/// `vr-ide hook-roots <file>`: claude's PreToolUse input on stdin, the answer on stdout /
/// stderr, the exit code claude reads.
pub fn run_hook(file: &Path) -> i32 {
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
    let (Some(roots), Some(paths)) = (roots, paths_of(tool, &v)) else {
        return Decision::Deny(BROKEN);
    };
    let current = forms_of(&roots.current);
    let revoked = forms_of(&roots.revoked);
    let mut ask = false;
    for p in paths {
        let Some(forms) = path_forms(&p) else {
            return Decision::Deny(BROKEN);
        };
        for f in &forms {
            let under: Vec<&PathBuf> = current.iter().filter(|r| f.starts_with(r)).collect();
            if under.is_empty() {
                if revoked.iter().any(|r| f.starts_with(r)) {
                    return Decision::Deny(REVOKED);
                }
                continue;
            }
            ask |= under.iter().any(|r| f.strip_prefix(r).is_ok_and(protected));
        }
    }
    if ask {
        Decision::Ask(PROTECTED)
    } else {
        Decision::Silent
    }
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
mod tests;
