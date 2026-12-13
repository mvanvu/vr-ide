//! Remote git: vr-git's [`GitExec`] seam over `GitRun` / `GitProbe`, so the git views of a
//! remote window run vr-git's own queries and parsers against the server's repository.
//!
//! `canonicalize` has no request of its own: it opens the folder as a root, which answers with
//! the server's resolved path, and closes it again. vr-git asks it only for folders (the start
//! of discovery, the work tree, the parents of a path), and the answers are cached per handle
//! (D57).
//!
//! A probe or canonicalize call that could not be made (a link that is down, a call that timed
//! out, a shut handle) is an error, never "missing": discovery then fails and is asked again
//! instead of ending as "no repo".

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use vr_git::{GitError, GitExec, GitRefused, Limits, Output, PathProbe};
use vr_proto::limits::{GIT_PROBE_MAX, PATH_MAX};
use vr_proto::msg::{Request, Response, RpcError};

use crate::error::{RemoteError, server_text};
use crate::remote::Remote;
use crate::search::{CALL_DEADLINE, CancelWatch, close_root, open_root};
use crate::session::{Canceller, Item};

/// How long past the run's own timeout the client waits: the helper's timeout answers first.
const RUN_GRACE: Duration = Duration::from_secs(5);
/// Canonical folders one handle remembers; the cache starts over when full.
const CANON_CACHE_MAX: usize = 1024;

impl Remote {
    /// A git runner for vr-git's `Options.exec`. Each call returns a fresh handle whose
    /// `shutdown` ends only that handle's calls (D57), so closing one repository's views leaves
    /// the others running.
    pub fn git_exec(&self) -> Arc<dyn GitExec> {
        Arc::new(RemoteGit {
            remote: self.clone(),
            shut: AtomicBool::new(false),
            running: Mutex::new(Vec::new()),
            next: AtomicU64::new(0),
            canon: Mutex::new(HashMap::new()),
        })
    }
}

struct RemoteGit {
    remote: Remote,
    shut: AtomicBool,
    /// Streams of the runs in flight, so `shutdown` can cancel them.
    running: Mutex<Vec<(u64, Canceller)>>,
    next: AtomicU64,
    canon: Mutex<HashMap<PathBuf, PathBuf>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Removes a run from `running` when it ends, however it ends.
struct Registered<'a> {
    git: &'a RemoteGit,
    n: u64,
}

impl Drop for Registered<'_> {
    fn drop(&mut self) {
        lock(&self.git.running).retain(|(n, _)| *n != self.n);
    }
}

fn cmd_name(args: &[&OsStr]) -> String {
    args.first()
        .map(|a| a.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl RemoteGit {
    fn register(&self, c: Canceller) -> Registered<'_> {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        lock(&self.running).push((n, c));
        Registered { git: self, n }
    }

    fn is_shut(&self) -> bool {
        self.shut.load(Ordering::Acquire)
    }

    /// A failed run as the error vr-git's local runner gives for the same cause.
    fn run_error(&self, e: RemoteError, cmd: &str, lim: &Limits) -> GitError {
        match e {
            RemoteError::Rpc(RpcError::NoGit) => GitError::GitNotFound,
            RemoteError::Rpc(RpcError::Timeout) | RemoteError::Timeout => {
                GitError::Timeout(cmd.to_owned())
            }
            RemoteError::Rpc(RpcError::GitRefused) => GitError::Refused(GitRefused {
                index: 0,
                reason: "refused by the remote helper",
            }),
            RemoteError::Rpc(RpcError::Cancelled) | RemoteError::Cancelled if self.is_shut() => {
                GitError::ShutDown
            }
            RemoteError::Rpc(RpcError::Cancelled) | RemoteError::Cancelled => GitError::Superseded,
            RemoteError::Rpc(RpcError::TooLarge { .. }) | RemoteError::Overflow => {
                GitError::TooLarge {
                    cmd: cmd.to_owned(),
                    limit: lim.max_output,
                }
            }
            // The message of a helper error is sanitized by `RemoteError`'s Display.
            other => GitError::Io(other.to_string()),
        }
    }

    /// A probe or canonicalize call that could not be made (`what` names it): never "missing",
    /// so a discovery that needed it is an error its caller asks again.
    fn lookup_error(&self, e: RemoteError, what: &str) -> GitError {
        match e {
            _ if self.is_shut() => GitError::ShutDown,
            RemoteError::Rpc(RpcError::Timeout) | RemoteError::Timeout => {
                GitError::Timeout(what.to_owned())
            }
            // The message of a helper error is sanitized by `RemoteError`'s Display.
            other => GitError::Io(other.to_string()),
        }
    }
}

/// The helper's answers to `OpenRoot` that say the folder cannot be resolved, as a local
/// `canonicalize` failing on the same path: a missing, non-folder, denied or invalid path, a
/// link out of bounds, or a server file system error that lasts for that path (a link loop, a
/// name too long). Every other error is a call that could not be made, a server i/o error that
/// may pass (EIO, out of descriptors or memory, no errno) included.
fn unresolvable(e: &RemoteError) -> bool {
    match e {
        RemoteError::Rpc(
            RpcError::NotFound
            | RpcError::NotDir
            | RpcError::Denied
            | RpcError::BadPath
            | RpcError::OutsideRoot { .. },
        ) => true,
        RemoteError::Rpc(RpcError::Io { kind, .. }) => {
            // The server runs on Linux: its errno values are Linux ones, whatever the client is.
            const LINUX_ELOOP: u8 = 40;
            const LINUX_ENAMETOOLONG: u8 = 36;
            matches!(*kind, LINUX_ELOOP | LINUX_ENAMETOOLONG)
        }
        _ => false,
    }
}

impl GitExec for RemoteGit {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        let cmd = cmd_name(args);
        if self.is_shut() {
            return Err(GitError::ShutDown);
        }
        let raw: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
        // vr-git checks too; checked here so nothing it never issues is ever sent.
        vr_git::check_args(&raw).map_err(GitError::Refused)?;
        let cancel = lim.cancel.clone();
        if cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire)) {
            return Err(GitError::Superseded);
        }
        let req = Request::GitRun {
            cwd: cwd.as_os_str().as_bytes().to_vec(),
            args: raw.iter().map(|a| a.to_vec()).collect(),
            stdin: stdin.map(<[u8]>::to_vec),
            timeout_ms: u32::try_from(lim.timeout.as_millis()).unwrap_or(u32::MAX),
            max_output: u64::try_from(lim.max_output).unwrap_or(u64::MAX),
        };
        let mut stream = self
            .remote
            .open(req)
            .map_err(|e| self.run_error(e, &cmd, lim))?;
        stream.set_deadline(Instant::now() + lim.timeout + RUN_GRACE);
        let _registered = self.register(stream.canceller());
        // A shutdown between the first check and the registration did not see this stream.
        if self.is_shut() {
            stream.cancel();
        }
        let mut watch = CancelWatch::new();
        let mut stdout = Vec::new();
        loop {
            let item = watch.recv(
                &mut stream,
                || self.is_shut() || cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire)),
                || true,
            );
            match item {
                Ok(Item::Data(bytes)) => {
                    if stdout.len() + bytes.len() > lim.max_output {
                        watch.cancel(&stream);
                        return Err(GitError::TooLarge {
                            cmd,
                            limit: lim.max_output,
                        });
                    }
                    stdout.extend_from_slice(&bytes);
                }
                // The helper keeps no partial output past `max_output`: `truncated` with no data
                // is the local runner's `TooLarge`.
                Ok(Item::Done(Response::GitDone {
                    truncated: true, ..
                })) => {
                    return Err(GitError::TooLarge {
                        cmd,
                        limit: lim.max_output,
                    });
                }
                Ok(Item::Done(Response::GitDone { code, stderr, .. })) => {
                    return Ok(Output {
                        code,
                        stdout,
                        stderr: sanitized_stderr(&stderr),
                    });
                }
                // The session lets nothing else answer a `GitRun`.
                Ok(Item::Done(_)) => {
                    return Err(GitError::Io("unexpected answer from the host".into()));
                }
                Ok(Item::Event(_) | Item::End) => {}
                Err(e) => return Err(self.run_error(e, &cmd, lim)),
            }
        }
    }

    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        let mut out: Vec<Option<PathProbe>> = vec![None; paths.len()];
        if self.is_shut() {
            return Err(GitError::ShutDown);
        }
        // The helper reads a path that is not absolute as missing; such a path, or one over
        // the wire bound, is not sent at all.
        let sendable: Vec<(usize, Vec<u8>)> = paths
            .iter()
            .enumerate()
            .filter(|(_, p)| p.is_absolute())
            .map(|(i, p)| (i, p.as_os_str().as_bytes().to_vec()))
            .filter(|(_, b)| b.len() <= PATH_MAX && !b.contains(&0))
            .collect();
        for chunk in sendable.chunks(GIT_PROBE_MAX) {
            let req = Request::GitProbe {
                paths: chunk.iter().map(|(_, b)| b.clone()).collect(),
            };
            let found = match self.remote.call(req, CALL_DEADLINE) {
                Ok(Response::Probes(found)) => found,
                // No git on the server is an answer: its paths read as missing (the run says
                // `GitNotFound`).
                Err(RemoteError::Rpc(RpcError::NoGit)) => continue,
                // The session lets nothing else answer a `GitProbe`.
                Ok(_) => return Err(GitError::Io("unexpected answer from the host".into())),
                Err(e) => return Err(self.lookup_error(e, "probe")),
            };
            for ((i, _), p) in chunk.iter().zip(found) {
                if let Some(slot) = out.get_mut(*i) {
                    *slot = p.map(|p| PathProbe {
                        is_dir: p.is_dir,
                        len: p.len,
                        mtime_ns: p.mtime_ns,
                        head: p.head,
                        // The wire probe carries no inode (R9 contract note).
                        ino: 0,
                    });
                }
            }
        }
        Ok(out)
    }

    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        if self.is_shut() {
            return Err(GitError::ShutDown);
        }
        if let Some(hit) = lock(&self.canon).get(p) {
            return Ok(Some(hit.clone()));
        }
        // One session for both: the id is only a number of the helper that answered.
        let session = self
            .remote
            .session()
            .map_err(|e| self.lookup_error(e, "canonicalize"))?;
        let (id, real) = match open_root(&session, p) {
            Ok(found) => found,
            Err(e) if unresolvable(&e) => return Ok(None),
            Err(e) => return Err(self.lookup_error(e, "canonicalize")),
        };
        close_root(&session, id);
        let mut cache = lock(&self.canon);
        if cache.len() >= CANON_CACHE_MAX {
            cache.clear();
        }
        cache.insert(p.to_path_buf(), real.clone());
        Ok(Some(real))
    }

    fn shutdown(&self) {
        self.shut.store(true, Ordering::Release);
        for (_, c) in lock(&self.running).iter() {
            c.cancel();
        }
    }
}

/// The helper's stderr as text safe to show, line by line so the line breaks stay.
fn sanitized_stderr(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw)
        .trim_end()
        .split('\n')
        .map(server_text)
        .collect::<Vec<_>>()
        .join("\n")
}
