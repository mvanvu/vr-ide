//! Request dispatch to the handler modules, and the API handlers use to answer.
//!
//! Each request runs on its own thread with a [`Stream`]: events and data go out through it, the
//! stream ends with exactly one [`Stream::finish`] (dropping it unanswered sends an error), and the
//! client's Data / End / Credit for it arrive on [`Stream::input`]. After a Cancel or a drop the
//! stream is answered by the connection and every later send returns [`SendError::Gone`]; a Write
//! past End is the exception: it answers itself (a client Cancel stops it only before the rename,
//! a drop lets it complete).

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use rustix::io::Errno;
use vr_proto::ProtoError;
use vr_proto::msg::{Event, Request, Response, RpcError, ServerMsg};

use crate::conn::{Out, Reservation};
use crate::inbox;
use crate::limits::MAX_DATA;
use crate::log::Log;
use crate::{fs_read, fs_write, git, procs, pty, search, watch};

/// Connection-wide state shared by every handler. Each handler module keeps its own per-connection
/// state in its `State`.
pub struct Ctx {
    out: Out,
    log: Log,
    fs_prefix: Option<std::path::PathBuf>,
    shell_home: Option<std::path::PathBuf>,
    test_shell: Option<pty::TestShell>,
    pub fs_read: fs_read::State,
    pub fs_write: fs_write::State,
    pub watch: watch::State,
    pub search: search::State,
    pub git: git::State,
    pub pty: pty::State,
    pub procs: procs::State,
}

impl Ctx {
    pub(crate) fn new(out: Out, log: Log, fs_prefix: Option<std::path::PathBuf>) -> Ctx {
        Ctx {
            out,
            log,
            fs_prefix,
            shell_home: None,
            test_shell: None,
            fs_read: fs_read::State::default(),
            fs_write: fs_write::State::default(),
            watch: watch::State::default(),
            search: search::State::default(),
            git: git::State::default(),
            pty: pty::State::default(),
            procs: procs::State::default(),
        }
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    /// Testkit only (`ServeOptions.fs_prefix`): absolute server paths resolve beneath this
    /// directory. Always `None` in a release build.
    pub fn fs_prefix(&self) -> Option<&Path> {
        self.fs_prefix.as_deref()
    }

    /// This context with `home` as the home of its login shells (`ServeOptions.shell_home`).
    pub(crate) fn with_shell_home(mut self, home: Option<std::path::PathBuf>) -> Ctx {
        self.shell_home = home;
        self
    }

    /// Testkit only (`ServeOptions.shell_home`): the home a login shell starts with. Always
    /// `None` in a release build: the shell then has the helper's own `HOME`.
    pub fn shell_home(&self) -> Option<&Path> {
        self.shell_home.as_deref()
    }

    /// This context with `shell` started in place of the account's login shell
    /// (`ServeOptions.shell`).
    pub(crate) fn with_test_shell(mut self, shell: Option<pty::TestShell>) -> Ctx {
        self.test_shell = shell;
        self
    }

    /// Testkit only (`ServeOptions.shell`): the shell a terminal starts in place of the
    /// account's login shell. Always `None` in a release build.
    pub fn test_shell(&self) -> Option<&pty::TestShell> {
        self.test_shell.as_ref()
    }

    /// Whether the connection still accepts frames (false after a drop or shutdown).
    pub fn connected(&self) -> bool {
        self.out.is_open()
    }
}

/// A client frame for an open stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inbound {
    Data(Vec<u8>),
    End,
    Credit(u32),
}

/// Writer queue a frame goes to. Interactive (answers, events, PTY output) is written before bulk
/// (file data, listings, search results). Once a stream sends on bulk, its later frames follow on
/// bulk too, so a stream's frames never overtake each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Interactive,
    Bulk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// The stream was answered (cancel) or the connection is gone; stop working on it.
    #[error("stream or connection is gone")]
    Gone,
    /// The message breaks a wire bound; the sender must split or shorten it.
    #[error("message does not fit the wire bounds: {0}")]
    Encode(ProtoError),
}

pub(crate) struct StreamShared {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) pty: bool,
}

/// The client frames of one stream. A Write's input also holds that Write's share of the
/// connection's input budget: the loop keeps queueing the upload for as long as this receiver
/// lives, so the share is given back only when the input is dropped, however long a handler keeps
/// it after its answer.
pub struct Input {
    rx: InputRx,
    _reservation: Option<Reservation>,
}

/// Where a stream's client frames queue: a Write upload on a channel (its bytes are reserved in
/// the input budget), PTY input in an inbox bounded by bytes.
pub(crate) enum InputRx {
    Channel(Receiver<Inbound>),
    Pty(inbox::Receiver),
}

impl Input {
    /// The next client frame, as `mpsc::Receiver::recv_timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Inbound, RecvTimeoutError> {
        match &self.rx {
            InputRx::Channel(rx) => rx.recv_timeout(timeout),
            InputRx::Pty(rx) => rx.recv_timeout(timeout),
        }
    }
}

/// One request's side of a stream. Owned by the handler thread.
pub struct Stream {
    id: u32,
    shared: Arc<StreamShared>,
    out: Out,
    input: Option<Input>,
    answered: bool,
}

impl Stream {
    pub(crate) fn new(
        id: u32,
        shared: Arc<StreamShared>,
        out: Out,
        input: Option<InputRx>,
        reservation: Option<Reservation>,
    ) -> Stream {
        Stream {
            id,
            shared,
            out,
            input: input.map(|rx| Input {
                rx,
                _reservation: reservation,
            }),
            answered: false,
        }
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// Set by a Cancel from the client, by an input overflow, or by a drop of the connection.
    pub fn is_cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Acquire)
    }

    /// The same flag, for code that takes an `Arc<AtomicBool>` (search, walkers).
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.shared.cancel)
    }

    /// Client frames for this stream; only `Write` and `PtyOpen` streams have them.
    pub fn input(&self) -> Option<&Input> {
        self.input.as_ref()
    }

    pub fn take_input(&mut self) -> Option<Input> {
        self.input.take()
    }

    /// An event on the interactive lane.
    pub fn event(&self, evt: Event) -> Result<(), SendError> {
        self.send(
            Lane::Interactive,
            &ServerMsg::Evt {
                stream: self.id,
                evt,
            },
        )
    }

    /// An event on the bulk lane (listing and search batches); waits while the bulk queue is full.
    pub fn event_bulk(&self, evt: Event) -> Result<(), SendError> {
        self.send(
            Lane::Bulk,
            &ServerMsg::Evt {
                stream: self.id,
                evt,
            },
        )
    }

    /// Raw bytes, split into Data frames of at most 64 KiB.
    pub fn data(&self, lane: Lane, bytes: &[u8]) -> Result<(), SendError> {
        for chunk in bytes.chunks(MAX_DATA) {
            let msg = ServerMsg::Data {
                stream: self.id,
                data: chunk.to_vec(),
            };
            self.send(lane, &msg)?;
        }
        Ok(())
    }

    /// Grants the client `bytes` more PTY input on this stream (interactive lane).
    pub fn input_credit(&self, bytes: u32) -> Result<(), SendError> {
        self.send(
            Lane::Interactive,
            &ServerMsg::InputCredit {
                stream: self.id,
                bytes,
            },
        )
    }

    /// End of this stream's Data.
    pub fn end(&self, lane: Lane) -> Result<(), SendError> {
        self.send(lane, &ServerMsg::End { stream: self.id })
    }

    fn send(&self, lane: Lane, msg: &ServerMsg) -> Result<(), SendError> {
        if self.is_cancelled() {
            return Err(SendError::Gone);
        }
        if lane == Lane::Bulk {
            self.out.wait_bulk_room(&self.shared.cancel)?;
        }
        self.out.push(self.id, lane, msg)
    }

    /// The one answer that closes the stream. Ignored when the connection already answered it.
    pub fn finish(mut self, res: Result<Response, RpcError>) {
        self.answered = true;
        self.out.finish(self.id, res);
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if !self.answered {
            self.out.finish(
                self.id,
                Err(RpcError::Io {
                    kind: 0,
                    msg: "request ended without an answer".into(),
                }),
            );
        }
    }
}

/// Maps an OS error to the wire error. `msg` names the error kind only, never a path or content.
pub fn rpc_io(e: &io::Error) -> RpcError {
    let errno = e.raw_os_error().map(Errno::from_raw_os_error);
    match errno {
        Some(Errno::NOENT) => RpcError::NotFound,
        Some(Errno::ACCESS) | Some(Errno::PERM) => RpcError::Denied,
        Some(Errno::NOTDIR) => RpcError::NotDir,
        Some(Errno::ISDIR) => RpcError::IsDir,
        Some(Errno::EXIST) => RpcError::Exists,
        _ => RpcError::Io {
            kind: e
                .raw_os_error()
                .and_then(|n| u8::try_from(n).ok())
                .unwrap_or(0),
            msg: format!("{:?}", e.kind()),
        },
    }
}

/// PTY streams outlive a drop until the grace ends; every other stream is cancelled at once.
pub(crate) fn is_pty(req: &Request) -> bool {
    matches!(req, Request::PtyOpen { .. })
}

/// Hands a request to the module that owns it. Runs on the request's own thread.
pub(crate) fn route(ctx: &Arc<Ctx>, stream: Stream, req: Request) {
    match req {
        Request::OpenRoot { .. }
        | Request::CloseRoot { .. }
        | Request::Browse { .. }
        | Request::List { .. }
        | Request::Stat { .. }
        | Request::Hash { .. }
        | Request::Read { .. } => fs_read::handle(ctx, stream, req),
        Request::Write { .. }
        | Request::Create { .. }
        | Request::Rename { .. }
        | Request::Copy { .. }
        | Request::Delete { .. } => fs_write::handle(ctx, stream, req),
        Request::Watch | Request::WatchSet { .. } => watch::handle(ctx, stream, req),
        Request::Search { .. } | Request::FileList { .. } => search::handle(ctx, stream, req),
        Request::GitRun { .. } | Request::GitProbe { .. } => git::handle(ctx, stream, req),
        Request::PtyOpen { .. } | Request::PtyResize { .. } | Request::PtySignal { .. } => {
            pty::handle(ctx, stream, req)
        }
        // The connection answers these itself and never routes them.
        Request::Hello { .. } | Request::Shutdown => {
            stream.finish(Err(RpcError::BadRequest("not routed".into())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_os_errors_map_to_wire_errors_without_text() {
        let e = |n: i32| rpc_io(&io::Error::from_raw_os_error(n));
        assert_eq!(e(Errno::NOENT.raw_os_error()), RpcError::NotFound);
        assert_eq!(e(Errno::ACCESS.raw_os_error()), RpcError::Denied);
        assert_eq!(e(Errno::PERM.raw_os_error()), RpcError::Denied);
        assert_eq!(e(Errno::NOTDIR.raw_os_error()), RpcError::NotDir);
        assert_eq!(e(Errno::ISDIR.raw_os_error()), RpcError::IsDir);
        assert_eq!(e(Errno::EXIST.raw_os_error()), RpcError::Exists);
        match e(Errno::IO.raw_os_error()) {
            RpcError::Io { kind, msg } => {
                assert_eq!(i32::from(kind), Errno::IO.raw_os_error());
                assert!(!msg.contains('/'));
            }
            other => panic!("{other:?}"),
        }
        let custom = io::Error::other("secret /path/file");
        match rpc_io(&custom) {
            RpcError::Io { kind: 0, msg } => assert!(!msg.contains("secret")),
            other => panic!("{other:?}"),
        }
    }
}
