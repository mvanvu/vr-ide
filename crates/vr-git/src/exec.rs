//! The seam between vr-git's queries and the machine the repository lives on.
//!
//! [`GitExec`] is everything vr-git needs from that machine: run git, look at a few files
//! (the discovered path, the cache stamp of HEAD, the index and refs) and resolve paths. The
//! default is [`LocalRunner`]; a remote window passes its own exec in [`Options::exec`], and
//! the queries, parsers and worker stay the same.

use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::cmd::{Limits, LocalRunner, Options, Output, cmd_name};
use crate::read_commands::check_os_args;
use crate::{GitError, Result};

/// Where vr-git runs git and reads repository metadata.
pub trait GitExec: Send + Sync {
    /// Run git (subcommand first, no global options) in `cwd`; a non-zero exit is returned in
    /// [`Output::code`], not as an error. vr-git only calls it with argument vectors that pass
    /// [`crate::check_args`].
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> Result<Output>;
    /// Metadata of each path (`None` = missing or not readable), in order. `Err` when the
    /// call itself failed (a link that is down, a call that timed out): what the paths are is
    /// then unknown, which is never the same as missing.
    fn probe(&self, paths: &[&Path]) -> Result<Vec<Option<PathProbe>>>;
    /// The canonical form of an existing path; `Ok(None)` when it does not exist or cannot be
    /// resolved, `Err` when the call itself failed (as for [`GitExec::probe`]).
    fn canonicalize(&self, p: &Path) -> Result<Option<PathBuf>>;
    /// Kill what runs and refuse later runs with [`GitError::ShutDown`].
    fn shutdown(&self);
}

/// What [`GitExec::probe`] reports about one path (symlinks followed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathProbe {
    pub is_dir: bool,
    pub len: u64,
    pub mtime_ns: i128,
    /// The text of a regular file named `HEAD` (at most [`HEAD_MAX`] bytes of UTF-8);
    /// `None` for every other path.
    pub head: Option<String>,
    /// Inode number, so a file replaced with the same size and mtime still changes the
    /// stamp; 0 when the exec cannot tell (the wire probe carries none).
    pub ino: u64,
}

/// Bytes of a `HEAD` file a local probe reads; a longer one reports no text.
pub const HEAD_MAX: usize = 4096;

/// [`GitExec::probe`] of one local path. Only the local place's runner calls it; a server
/// repo probes through its own exec ([`Options::exec`]).
pub(crate) fn probe_local(p: &Path) -> Option<PathProbe> {
    let m = std::fs::metadata(p).ok()?;
    // Only a regular file is opened: a FIFO named HEAD would block the reader.
    let head = (p.file_name() == Some(OsStr::new("HEAD")) && m.is_file())
        .then(|| read_head(p))
        .flatten();
    Some(PathProbe {
        is_dir: m.is_dir(),
        len: m.size(),
        mtime_ns: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
        head,
        ino: m.ino(),
    })
}

/// The text of `p` when it is still a regular file once open. The name was checked before, but
/// the entry can be swapped since: the open is non-blocking (a FIFO cannot hang it) and the type
/// is checked again on the descriptor, so only a regular file is ever read.
fn read_head(p: &Path) -> Option<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(i32::try_from(flags.bits()).ok()?)
        .open(p)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    file.take(HEAD_MAX as u64 + 1).read_to_end(&mut buf).ok()?;
    if buf.len() > HEAD_MAX {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// [`GitExec::canonicalize`] of one local path (the local place's runner only).
pub(crate) fn canonicalize_local(p: &Path) -> Option<PathBuf> {
    p.canonicalize().ok()
}

/// Probe through `opts.exec`, or locally when there is none (before a runner exists, so a
/// missing local git still reads as "no repo here" for a missing path).
pub(crate) fn probe_with(opts: &Options, paths: &[&Path]) -> Result<Vec<Option<PathProbe>>> {
    match &opts.exec {
        Some(exec) => exec.probe(paths),
        None => Ok(paths.iter().map(|p| probe_local(p)).collect()),
    }
}

pub(crate) fn canonicalize_with(opts: &Options, p: &Path) -> Result<Option<PathBuf>> {
    match &opts.exec {
        Some(exec) => exec.canonicalize(p),
        None => Ok(canonicalize_local(p)),
    }
}

/// The git handle of one repo (cheap to clone): the exec plus the limits of [`Options`].
#[derive(Clone)]
pub(crate) struct Git {
    exec: Arc<dyn GitExec>,
    /// Set when the exec is the local runner, for its config-file watch.
    local: Option<LocalRunner>,
    opts: Arc<Options>,
}

impl Git {
    pub fn new(opts: Options) -> Result<Git> {
        let (exec, local): (Arc<dyn GitExec>, _) = match &opts.exec {
            Some(exec) => (exec.clone(), None),
            None => {
                let local = LocalRunner::new(opts.clone())?;
                (Arc::new(local.clone()), Some(local))
            }
        };
        Ok(Git {
            exec,
            local,
            opts: Arc::new(opts),
        })
    }

    pub fn opts(&self) -> &Options {
        &self.opts
    }

    pub fn auto(&self) -> Limits {
        Limits::new(self.opts.timeout, self.opts.max_output)
    }

    pub fn user(&self) -> Limits {
        Limits::new(self.opts.user_timeout, self.opts.max_output)
    }

    /// [`Git::auto`] limits, stopped once `cancel` is set.
    pub fn auto_cancellable(&self, cancel: Arc<AtomicBool>) -> Limits {
        Limits {
            cancel: Some(cancel),
            ..self.auto()
        }
    }

    /// [`Git::user`] limits, stopped once `cancel` is set.
    pub fn user_cancellable(&self, cancel: Arc<AtomicBool>) -> Limits {
        Limits {
            cancel: Some(cancel),
            ..self.user()
        }
    }

    pub fn shutdown(&self) {
        self.exec.shutdown();
    }

    pub fn watch_config(&self, git_dir: &Path, common_dir: &Path) {
        if let Some(local) = &self.local {
            local.watch_config(git_dir, common_dir);
        }
    }

    /// The probes of the worker's cache stamps. A failed call reads as every path missing: the
    /// stamp then differs from the one of a real answer, so the cache is asked again, never
    /// hit with a stale entry.
    pub fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>> {
        let mut v = self.exec.probe(paths).unwrap_or_default();
        // A short answer from a remote exec reads as missing, never as a panic.
        v.resize(paths.len(), None);
        v
    }

    pub fn canonicalize(&self, p: &Path) -> Result<Option<PathBuf>> {
        self.exec.canonicalize(p)
    }

    /// Run git in `cwd` through the exec; every call is checked against the allow-list first,
    /// whatever the exec, so no vr-git call can leave it unnoticed.
    pub fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: Limits,
    ) -> Result<Output> {
        check_os_args(args)?;
        self.exec.run(cwd, args, stdin, &lim)
    }

    /// Like [`Git::run`] but a non-zero exit becomes [`GitError::Failed`].
    pub fn run_ok(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: Limits,
    ) -> Result<Vec<u8>> {
        let out = self.run(cwd, args, stdin, lim)?;
        if out.code != 0 {
            return Err(GitError::Failed {
                cmd: cmd_name(args),
                code: out.code,
                stderr: out.stderr,
            });
        }
        Ok(out.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records calls; never runs anything.
    #[derive(Default)]
    struct Spy {
        runs: Mutex<Vec<Vec<String>>>,
        probes: Mutex<Vec<PathBuf>>,
        shut: Mutex<bool>,
    }

    impl GitExec for Spy {
        fn run(&self, _: &Path, args: &[&OsStr], _: Option<&[u8]>, _: &Limits) -> Result<Output> {
            self.runs.lock().unwrap().push(
                args.iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect(),
            );
            Ok(Output {
                code: 0,
                stdout: b"ok".to_vec(),
                stderr: String::new(),
            })
        }
        fn probe(&self, paths: &[&Path]) -> Result<Vec<Option<PathProbe>>> {
            self.probes
                .lock()
                .unwrap()
                .extend(paths.iter().map(|p| p.to_path_buf()));
            Ok(Vec::new())
        }
        fn canonicalize(&self, _: &Path) -> Result<Option<PathBuf>> {
            Ok(None)
        }
        fn shutdown(&self) {
            *self.shut.lock().unwrap() = true;
        }
    }

    /// Every call fails, as a remote exec's calls do while its link is down.
    struct Down;

    impl GitExec for Down {
        fn run(&self, _: &Path, _: &[&OsStr], _: Option<&[u8]>, _: &Limits) -> Result<Output> {
            Err(GitError::Io("not connected".into()))
        }
        fn probe(&self, _: &[&Path]) -> Result<Vec<Option<PathProbe>>> {
            Err(GitError::Io("not connected".into()))
        }
        fn canonicalize(&self, _: &Path) -> Result<Option<PathBuf>> {
            Err(GitError::Io("not connected".into()))
        }
        fn shutdown(&self) {}
    }

    fn git_with(spy: &Arc<Spy>) -> Git {
        Git::new(Options {
            // No local git is looked up when an exec is given.
            env: Some(vec![("PATH".into(), "/nonexistent".into())]),
            exec: Some(spy.clone()),
            ..Options::default()
        })
        .expect("no local git needed")
    }

    #[test]
    fn calls_off_the_allow_list_never_reach_the_exec() {
        let spy = Arc::new(Spy::default());
        let git = git_with(&spy);
        let dir = Path::new("/r");
        for bad in [
            &["config", "core.autocrlf", "core.autocrlf"][..],
            &["-c", "core.sshCommand=x", "rev-parse", "HEAD"],
            &["rev-parse", "--output=/x"],
            &["status"],
        ] {
            let args: Vec<&OsStr> = bad.iter().map(OsStr::new).collect();
            let e = git.run(dir, &args, None, git.auto()).unwrap_err();
            assert!(matches!(e, GitError::Refused(_)), "{bad:?}: {e:?}");
        }
        assert!(spy.runs.lock().unwrap().is_empty());
        let ok: Vec<&OsStr> = ["symbolic-ref", "-q", "HEAD"].map(OsStr::new).to_vec();
        assert_eq!(git.run_ok(dir, &ok, None, git.auto()).unwrap(), b"ok");
        assert_eq!(spy.runs.lock().unwrap().len(), 1);
    }

    #[test]
    fn probe_canonicalize_and_shutdown_go_to_the_exec() {
        let spy = Arc::new(Spy::default());
        let git = git_with(&spy);
        let a = Path::new("/remote/a");
        // The spy answers nothing: each path still gets an answer, missing.
        assert_eq!(git.probe(&[a, a]), vec![None, None]);
        assert_eq!(spy.probes.lock().unwrap().len(), 2);
        assert_eq!(git.canonicalize(a), Ok(None));
        git.shutdown();
        assert!(*spy.shut.lock().unwrap());
    }

    #[test]
    fn a_failed_lookup_stays_an_error_and_a_failed_stamp_probe_reads_missing() {
        let git = Git::new(Options {
            env: Some(vec![("PATH".into(), "/nonexistent".into())]),
            exec: Some(Arc::new(Down)),
            ..Options::default()
        })
        .expect("no local git needed");
        let a = Path::new("/remote/a");
        assert_eq!(
            git.canonicalize(a),
            Err(GitError::Io("not connected".into()))
        );
        // A stamp of a failed probe is all missing: it differs from a real answer's.
        assert_eq!(git.probe(&[a, a]), vec![None, None]);
    }

    #[test]
    fn local_probe_reads_head_text_only_from_a_regular_head_file() {
        let dir = tempfile::tempdir().unwrap();
        let head = dir.path().join("HEAD");
        let other = dir.path().join("ORIG_HEAD");
        std::fs::write(&head, "ref: refs/heads/main\n").unwrap();
        std::fs::write(&other, "ref: refs/heads/x\n").unwrap();
        let p = probe_local(&head).unwrap();
        assert_eq!(p.head.as_deref(), Some("ref: refs/heads/main\n"));
        assert_eq!(p.len, 21);
        assert!(!p.is_dir);
        assert_ne!(p.ino, 0);
        assert_eq!(probe_local(&other).unwrap().head, None);
        let d = probe_local(dir.path()).unwrap();
        assert!(d.is_dir && d.head.is_none());
        assert_eq!(probe_local(&dir.path().join("missing")), None);
        std::fs::write(&head, vec![b'a'; HEAD_MAX + 1]).unwrap();
        assert_eq!(probe_local(&head).unwrap().head, None);
        // A FIFO named HEAD is never opened (the read would block).
        let fifo_dir = dir.path().join("f");
        std::fs::create_dir(&fifo_dir).unwrap();
        let fifo = fifo_dir.join("HEAD");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let p = probe_local(&fifo).unwrap();
        assert_eq!(p.head, None);
    }

    #[test]
    fn head_read_never_blocks_on_a_fifo_swapped_in_after_the_type_check() {
        // R13 review: `probe_local` checks the type by name, then opens by name; a FIFO swapped
        // in between must not block the open or the read.
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("HEAD");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_head(&fifo));
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(30));
        assert_eq!(got, Ok(None), "the HEAD read blocked on a FIFO");
    }

    #[test]
    fn local_probe_mtime_is_in_nanoseconds() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("x");
        std::fs::write(&f, "1").unwrap();
        let m = std::fs::metadata(&f).unwrap();
        let p = probe_local(&f).unwrap();
        assert_eq!(
            p.mtime_ns,
            i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec())
        );
    }
}
