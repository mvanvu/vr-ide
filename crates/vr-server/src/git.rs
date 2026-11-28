//! Git handlers (SEC-R22).
//!
//! `GitRun` forwards one vr-git read: the argument vector must be one vr-git itself issues
//! (`vr_git::check_args` over `vr_git::READ_COMMANDS`, checked before anything else), the working
//! directory must be an open root, beneath one, or an ancestor of one (a parent repository), and
//! git runs through `vr_git::LocalRunner`, the same hardened runner a local window uses (cleared
//! environment, forced config list, driver programs blanked, `GIT_ALLOW_PROTOCOL=none`). There is
//! no second copy of any of that here. `GitProbe` reports path metadata and the text of a regular
//! file named `HEAD` of at most [`HEAD_WIRE_MAX`] bytes. No `git` on the server answers `NoGit`.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use vr_git::{GitError, GitExec, Limits, LocalRunner, Options};
use vr_proto::limits::GIT_STDERR_MAX;
use vr_proto::msg::{PathProbe, Request, Response, RpcError};

use crate::dispatch::{Ctx, Lane, Stream, rpc_io};

/// Wall-clock limit when the client sends `timeout_ms: 0`.
pub const TIMEOUT_DEFAULT: Duration = Duration::from_secs(10);
/// Longest a forwarded git may run, whatever the client asks.
pub const TIMEOUT_MAX: Duration = Duration::from_secs(60);
/// Most stdout bytes one call may return (and the value used for `max_output: 0`). At most
/// `max_concurrent` gits of a connection hold their output at once.
pub const OUTPUT_MAX: usize = 64 * 1024 * 1024;
/// Longest `HEAD` text a probe returns; a longer file reports metadata only (D57).
pub const HEAD_WIRE_MAX: usize = 256;

/// The fields of one `GitRun` request.
#[derive(Debug, Clone, Copy)]
pub struct RunArgs<'a> {
    pub cwd: &'a [u8],
    pub args: &'a [Vec<u8>],
    pub stdin: Option<&'a [u8]>,
    pub timeout_ms: u32,
    pub max_output: u64,
}

/// What a finished `GitRun` sends: `stdout` as Data, then `done` (`Response::GitDone`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    pub stdout: Vec<u8>,
    pub done: Response,
}

/// Per-connection state of this module.
#[derive(Debug, Default)]
pub struct State {
    /// Environment git is looked up in; `None` = this process's.
    env: Option<Vec<(OsString, OsString)>>,
    /// Built on first use; a lookup that found no git is tried again on the next request.
    runner: Mutex<Option<LocalRunner>>,
    /// Canonical real paths of the open roots, by root id.
    // R10 consolidation: fs_read owns the root table. Until it lands this module keeps its own
    // list, filled through `root_opened` / `root_closed`; afterwards `roots()` reads fs_read's
    // table and these two go.
    roots: Mutex<Vec<(u32, PathBuf)>>,
}

impl State {
    /// A state whose git is looked up in `env` instead of this process's environment.
    pub fn with_env(env: Vec<(OsString, OsString)>) -> State {
        State {
            env: Some(env),
            ..State::default()
        }
    }

    /// Records an open root by its canonical real path (server namespace, after any prefix).
    pub fn root_opened(&self, root: u32, real: PathBuf) {
        let mut roots = self.roots.lock().unwrap_or_else(PoisonError::into_inner);
        roots.retain(|(id, _)| *id != root);
        roots.push((root, real));
    }

    pub fn root_closed(&self, root: u32) {
        self.roots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(id, _)| *id != root);
    }

    fn roots(&self) -> Vec<PathBuf> {
        self.roots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(_, p)| p.clone())
            .collect()
    }

    fn runner(&self) -> Result<LocalRunner, RpcError> {
        let mut slot = self.runner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(r) = slot.as_ref() {
            return Ok(r.clone());
        }
        let r = runner(self.env.clone())?;
        *slot = Some(r.clone());
        Ok(r)
    }

    /// One `GitRun`: arguments, then the working directory, then the runner. `prefix` is the
    /// testkit's `fs_prefix` (always `None` in a release build).
    pub fn run(
        &self,
        prefix: Option<&Path>,
        req: RunArgs<'_>,
        cancel: Arc<AtomicBool>,
    ) -> Result<RunOutput, RpcError> {
        check_args(req.args)?;
        let cwd = check_cwd(req.cwd, prefix, &self.roots())?;
        let runner = self.runner()?;
        let args: Vec<&OsStr> = req.args.iter().map(|a| OsStr::from_bytes(a)).collect();
        let lim = Limits {
            cancel: Some(cancel),
            ..limits(req.timeout_ms, req.max_output)
        };
        match runner.run(&cwd, &args, req.stdin, &lim) {
            Ok(out) => Ok(RunOutput {
                stdout: out.stdout,
                done: done(out.code, out.stderr.as_bytes(), false),
            }),
            Err(e) => map_error(e),
        }
    }

    /// One `GitProbe`: an answer per path, in order; a path that is not absolute reads as missing.
    pub fn probe(
        &self,
        prefix: Option<&Path>,
        paths: &[Vec<u8>],
    ) -> Result<Vec<Option<PathProbe>>, RpcError> {
        let runner = self.runner()?;
        let local: Vec<Option<PathBuf>> = paths.iter().map(|p| server_path(p, prefix)).collect();
        let present: Vec<&Path> = local.iter().flatten().map(PathBuf::as_path).collect();
        let mut found = runner.probe(&present).into_iter();
        Ok(local
            .iter()
            .map(|p| {
                p.as_ref()?;
                let probe = found.next().flatten()?;
                Some(PathProbe {
                    is_dir: probe.is_dir,
                    len: probe.len,
                    mtime_ns: probe.mtime_ns,
                    head: probe.head.filter(|h| h.len() <= HEAD_WIRE_MAX),
                })
            })
            .collect())
    }
}

/// The hardened runner for `env` (`None` = this process's environment); no `git` on an absolute
/// `PATH` entry is `NoGit`.
pub fn runner(env: Option<Vec<(OsString, OsString)>>) -> Result<LocalRunner, RpcError> {
    LocalRunner::new(Options {
        env,
        ..Options::default()
    })
    .map_err(|e| match e {
        GitError::GitNotFound => RpcError::NoGit,
        _ => RpcError::Io {
            kind: 0,
            msg: "git runner".into(),
        },
    })
}

/// `vr_git::check_args` as the wire error.
pub fn check_args(args: &[Vec<u8>]) -> Result<(), RpcError> {
    let v: Vec<&[u8]> = args.iter().map(Vec::as_slice).collect();
    vr_git::check_args(&v).map_err(|_| RpcError::GitRefused)
}

/// The client's limits, clamped to the helper's: `0` picks the default.
pub fn limits(timeout_ms: u32, max_output: u64) -> Limits {
    let timeout = match timeout_ms {
        0 => TIMEOUT_DEFAULT,
        ms => Duration::from_millis(u64::from(ms)).min(TIMEOUT_MAX),
    };
    let max_output = match usize::try_from(max_output) {
        Ok(0) => OUTPUT_MAX,
        Ok(n) => n.min(OUTPUT_MAX),
        Err(_) => OUTPUT_MAX,
    };
    Limits::new(timeout, max_output)
}

/// The working directory of a `GitRun`, canonical: an absolute path that resolves to an open
/// root, a directory beneath one, or an ancestor of one (parent repository). Decided on the
/// resolved path, so `..` and symlinks cannot carry it elsewhere.
pub fn check_cwd(
    cwd: &[u8],
    prefix: Option<&Path>,
    roots: &[PathBuf],
) -> Result<PathBuf, RpcError> {
    let path = server_path(cwd, prefix).ok_or(RpcError::BadPath)?;
    let real = std::fs::canonicalize(&path).map_err(|e| rpc_io(&e))?;
    let meta = std::fs::metadata(&real).map_err(|e| rpc_io(&e))?;
    if !meta.is_dir() {
        return Err(RpcError::NotDir);
    }
    if roots
        .iter()
        .any(|root| real.starts_with(root) || root.starts_with(&real))
    {
        Ok(real)
    } else {
        Err(RpcError::OutsideRoot {
            target: cwd.to_vec(),
        })
    }
}

/// A client path in the server's namespace: absolute and free of NUL, else `None`. With the
/// testkit prefix it is placed beneath the prefix.
fn server_path(p: &[u8], prefix: Option<&Path>) -> Option<PathBuf> {
    if p.first() != Some(&b'/') || p.contains(&0) {
        return None;
    }
    let path = Path::new(OsStr::from_bytes(p));
    Some(match prefix {
        Some(pre) => pre.join(path.strip_prefix("/").ok()?),
        None => path.to_path_buf(),
    })
}

/// `GitDone` with stderr cut to the wire cap (the runner keeps 64 KiB of bytes, and invalid
/// UTF-8 grows when it is made text).
fn done(code: i32, stderr: &[u8], truncated: bool) -> Response {
    Response::GitDone {
        code,
        stderr: stderr[..stderr.len().min(GIT_STDERR_MAX)].to_vec(),
        truncated,
    }
}

fn map_error(e: GitError) -> Result<RunOutput, RpcError> {
    match e {
        // stdout passed `max_output`: none of it is sent; the client reads `truncated` as
        // vr-git's `TooLarge`.
        GitError::TooLarge { .. } => Ok(RunOutput {
            stdout: Vec::new(),
            done: done(-1, b"", true),
        }),
        // The driver-list read failed: git's own answer, as if the command had failed.
        GitError::Failed { code, stderr, .. } => Ok(RunOutput {
            stdout: Vec::new(),
            done: done(code, stderr.as_bytes(), false),
        }),
        GitError::Refused(_) => Err(RpcError::GitRefused),
        GitError::GitNotFound => Err(RpcError::NoGit),
        GitError::Timeout(_) => Err(RpcError::Timeout),
        GitError::Superseded | GitError::ShutDown => Err(RpcError::Cancelled),
        // The text of an i/o error may name a path; the wire gets a fixed word.
        _ => Err(RpcError::Io {
            kind: 0,
            msg: "git".into(),
        }),
    }
}

fn error_kind(e: &RpcError) -> &'static str {
    match e {
        RpcError::GitRefused => "git_refused",
        RpcError::NoGit => "no_git",
        RpcError::Timeout => "timeout",
        RpcError::Cancelled => "cancelled",
        RpcError::OutsideRoot { .. } => "outside_root",
        RpcError::BadPath => "bad_path",
        RpcError::NotFound => "not_found",
        RpcError::NotDir => "not_dir",
        RpcError::Denied => "denied",
        _ => "io",
    }
}

/// Answers the requests `dispatch` routes here (`GitRun`, `GitProbe`).
pub fn handle(ctx: &Arc<Ctx>, stream: Stream, req: Request) {
    let log = ctx.log();
    match req {
        Request::GitRun {
            cwd,
            args,
            stdin,
            timeout_ms,
            max_output,
        } => {
            let run = RunArgs {
                cwd: &cwd,
                args: &args,
                stdin: stdin.as_deref(),
                timeout_ms,
                max_output,
            };
            match ctx.git.run(ctx.fs_prefix(), run, stream.cancel_flag()) {
                Ok(out) => {
                    log.event("git_run", stream.id(), out.stdout.len() as u64);
                    // Gone = cancelled or dropped: the connection has answered the stream.
                    if stream.data(Lane::Bulk, &out.stdout).is_ok() {
                        stream.finish(Ok(out.done));
                    }
                }
                Err(e) => {
                    log.error("git_run", error_kind(&e));
                    stream.finish(Err(e));
                }
            }
        }
        Request::GitProbe { paths } => match ctx.git.probe(ctx.fs_prefix(), &paths) {
            Ok(v) => {
                log.event("git_probe", stream.id(), v.len() as u64);
                stream.finish(Ok(Response::Probes(v)));
            }
            Err(e) => {
                log.error("git_probe", error_kind(&e));
                stream.finish(Err(e));
            }
        },
        _ => stream.finish(Err(RpcError::BadRequest("not a git request".into()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_roots_are_replaced_and_closed_by_id() {
        let s = State::default();
        s.root_opened(1, PathBuf::from("/a"));
        s.root_opened(2, PathBuf::from("/b"));
        s.root_opened(1, PathBuf::from("/c"));
        let mut r = s.roots();
        r.sort();
        assert_eq!(r, vec![PathBuf::from("/b"), PathBuf::from("/c")]);
        s.root_closed(2);
        assert_eq!(s.roots(), vec![PathBuf::from("/c")]);
    }

    #[test]
    fn git_server_paths_are_absolute_and_go_beneath_the_prefix() {
        assert_eq!(server_path(b"rel", None), None);
        assert_eq!(server_path(b"", None), None);
        assert_eq!(server_path(b"/a\0b", None), None);
        assert_eq!(server_path(b"/a/b", None), Some(PathBuf::from("/a/b")));
        assert_eq!(
            server_path(b"/a/b", Some(Path::new("/pre"))),
            Some(PathBuf::from("/pre/a/b"))
        );
    }

    #[test]
    fn git_stderr_is_cut_to_the_wire_cap() {
        let long = vec![b'x'; GIT_STDERR_MAX + 10];
        match done(1, &long, false) {
            Response::GitDone { stderr, .. } => assert_eq!(stderr.len(), GIT_STDERR_MAX),
            other => panic!("{other:?}"),
        }
    }
}
