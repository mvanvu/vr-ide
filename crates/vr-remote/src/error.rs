//! Errors of the remote client: [`ConnectError`] (a connection could not start), [`RemoteError`]
//! (a call on a running connection failed) and [`Violation`] (the server broke the protocol).
//!
//! Server-supplied text is untrusted (SEC-R10): it is shown only through [`server_text`] /
//! [`details`], which make control and direction characters visible and cap the length. Text
//! the remote shell printed before the helper started is kept only in a `details` / `tail` field
//! for an explicit "Details" view and never in a `Display` message (SEC-R5, SEC-R26).

use std::path::PathBuf;

use vr_proto::ProtoError;
use vr_proto::msg::RpcError;

/// Longest server string shown in an error message, in characters.
pub const SERVER_TEXT_MAX: usize = 256;
/// Longest sanitized pre-marker tail kept for "Details", in bytes.
pub const DETAILS_MAX: usize = 16 * 1024;

/// vr-git's line filter plus the line and paragraph separators it leaves alone, which the UI's
/// `safe_text::sanitize` also makes visible.
fn sanitize(s: &str) -> String {
    vr_git::sanitize_line(s)
        .replace('\u{2028}', "<U+2028>")
        .replace('\u{2029}', "<U+2029>")
}

/// One server string made safe to show: control and BIDI characters visible, at most
/// [`SERVER_TEXT_MAX`] characters.
pub fn server_text(s: &str) -> String {
    let capped: String = s.chars().take(SERVER_TEXT_MAX).collect();
    let mut out = sanitize(&capped);
    if s.chars().nth(SERVER_TEXT_MAX).is_some() {
        out.push('…');
    }
    out
}

/// Raw bytes the remote side printed (the pre-marker tail) as sanitized lines for "Details".
pub fn details(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&sanitize(line.strip_suffix('\r').unwrap_or(line)));
        if out.len() >= DETAILS_MAX {
            break;
        }
    }
    if out.len() > DETAILS_MAX {
        let mut end = DETAILS_MAX;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

/// Connection steps, for progress and for [`ConnectError::Timeout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Locating,
    Downloading { got: u64, total: u64 },
    Probing,
    Uploading { sent: u64, total: u64 },
    Starting,
    Ready,
}

/// Why a connection could not start. R4 / R33 (helper lookup and download) and R6 (session
/// start) produce the variants below; the ssh bootstrap task adds its own.
#[derive(Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectError {
    #[error(
        "this vr-ide build carries no remote helper: build it with scripts/build-server.sh \
         (needs zig and cargo-zigbuild) and rebuild vr-ide, or install a release build"
    )]
    NoHelperBuild,
    /// Only for a file packaged beside the app; cache and dev `dist/` copies are skipped instead.
    #[error(
        "the remote helper packaged with vr-ide (share/vr-ide/server or server/ beside the \
         binary) does not match this build (packaging error): reinstall with scripts/install.sh"
    )]
    HelperFileMismatch,
    /// [`ConnectError::HelperFileMismatch`] for a vr-ide installed as the system package
    /// (`/usr/bin/vr-ide`), where scripts/install.sh would only add a second copy.
    #[error(
        "the remote helper in the vr-ide package (/usr/share/vr-ide/server) does not match this \
         build (packaging error): reinstall the package with sudo apt install --reinstall vr-ide"
    )]
    PackageHelperMismatch,
    /// A packaged helper did not match while the running binary's own file had been replaced
    /// since start (an upgrade under an open window): the new helper belongs to the new binary,
    /// whose hashes this process does not carry.
    #[error(
        "vr-ide was updated on disk after it started: restart vr-ide to connect (/reload \
         reopens your files and terminals)"
    )]
    ExeReplaced,
    /// `read_verified` of a helper file found other bytes than the lookup checked.
    #[error(
        "the remote helper file {} changed after vr-ide checked it: connect again",
        path.display()
    )]
    HelperFileChanged { path: PathBuf },
    #[error(
        "the remote helper is not installed and remote.helper_download is off: turn it on, or \
         build the helper with scripts/build-server.sh"
    )]
    DownloadOff,
    #[error(
        "could not download the remote helper ({why}): try again, or build it with \
         scripts/build-server.sh"
    )]
    DownloadFailed { why: String },
    #[error(
        "the downloaded remote helper does not match the hash built into vr-ide and was deleted"
    )]
    DownloadMismatch,
    #[error(
        "downloading the remote helper needs curl: install curl, or build the helper with \
         scripts/build-server.sh"
    )]
    NoCurl,
    /// More than 64 KiB before the start marker (SEC-R5). `details` is the sanitized tail.
    #[error("the remote shell printed too much before the helper started (see Details)")]
    StartGarbage { details: String },
    /// `Welcome.proto` or `Welcome.server` is not exactly this build's (SEC-R7); `server` is
    /// the protocol number the helper named.
    #[error(
        "the remote helper is not the version this vr-ide expects (it announced protocol {server}; the protocol number or the helper version \
         differs): rebuild or reinstall the helper that matches this build"
    )]
    Proto { server: u16 },
    #[error("timed out while {}", step_text(.0))]
    Timeout(Step),
    /// The remote side ended before the helper started. `code` is the ssh exit code when the
    /// caller knows it; `tail` is the sanitized output for "Details" only.
    #[error("{}", ssh_text(*.code))]
    Ssh { code: Option<i32>, tail: String },
    /// The helper broke the protocol during the handshake.
    #[error("the remote helper broke the protocol: {0}")]
    Protocol(Violation),
    #[error("cancelled")]
    Cancelled,
    /// `remote.install_dir` breaks the install folder rules (SEC-R1); nothing was started.
    #[error(
        "remote.install_dir is not allowed: use ~/<folder> or an absolute path made of letters, \
         digits and . _ / - without a .. part, outside /tmp, /var/tmp, /dev/shm and /run/user"
    )]
    BadInstallDir,
    /// No `ssh` on an absolute PATH entry.
    #[error("ssh was not found on PATH: install the OpenSSH client")]
    NoSsh,
    /// A local control socket folder failed its checks (SEC-R24). `why` is a fixed text.
    #[error("vr-ide's ssh control folder {} {why}", dir.display())]
    LocalDir { dir: PathBuf, why: &'static str },
    /// The state folder makes the control socket path longer than a socket path may be and no
    /// runtime folder offers a shorter one.
    #[error(
        "the state folder {} makes the ssh control socket path too long: set XDG_RUNTIME_DIR or use a shorter state folder",
        dir.display()
    )]
    ControlPathTooLong { dir: PathBuf },
    /// The probe named another system than Linux on x86_64 / aarch64; nothing was uploaded.
    /// `os` and `arch` are the remote's words, sanitized and capped when built.
    #[error(
        "the remote host runs {os} on {arch}; the remote helper supports Linux on x86_64 and \
         aarch64 only"
    )]
    Unsupported { os: String, arch: String },
    /// `dir` is the install folder as configured (`~/…` or absolute), never a server-sent path.
    #[error(
        "the remote folder {dir} does not allow running programs (noexec): set remote.install_dir \
         to a folder on another file system"
    )]
    NoExec { dir: String },
    #[error(
        "the remote folder {dir} or one of its parents up to the home folder is a link, belongs \
         to another user or can be written by group or others; nothing was run"
    )]
    BadDir { dir: String, why: &'static str },
    /// A parent of a nested install folder does not exist; nothing was created or run.
    #[error(
        "a parent folder does not exist for the remote folder {dir}: create it or change \
         remote.install_dir"
    )]
    NoParent { dir: String },
    /// The helper started and refused its install id (`<dir>/install-id` or the folder is a link,
    /// has the wrong size, another owner or a group/other write bit), then stopped.
    #[error(
        "the remote helper stopped because its install id in {dir} is unusable (a link, the \
         wrong size, another owner or writable by group or others): remove {dir}/install-id \
         and connect again"
    )]
    InstallIdRefused { dir: String },
    #[error("the remote folder {dir} cannot be written (read-only or no permission)")]
    NotWritable { dir: String },
    #[error("no space left on the remote host for the helper in {dir}")]
    NoSpace { dir: String },
    #[error(
        "the remote host has no sha256sum, shasum or openssl to check the helper; nothing was run"
    )]
    NoHasher,
    /// The uploaded helper's size or sha256 on the host is not the compiled one; the copy was
    /// removed.
    #[error("the helper copied to the remote host did not match its checksum and was removed")]
    HashMismatch,
    /// A background ssh call asked for a login (BatchMode refused it).
    #[error("ssh asked for a login on a background call to this host")]
    AuthNeeded,
    /// The control master of this window is gone.
    #[error("the ssh connection of this window has ended")]
    MasterGone,
    /// The remote account is root and the helper was started without the root confirmation.
    #[error("the remote account is root: confirm to start the remote helper as root")]
    RootRefused,
    /// The helper refused an identity whose real and effective ids differ.
    #[error("the remote helper refused to start with raised privileges")]
    Elevated,
}

fn step_text(s: &Step) -> &'static str {
    match s {
        Step::Locating => "looking for the helper",
        Step::Downloading { .. } => "downloading the helper",
        Step::Probing => "checking the host",
        Step::Uploading { .. } => "uploading the helper",
        Step::Starting => "starting the helper",
        Step::Ready => "connecting",
    }
}

fn ssh_text(code: Option<i32>) -> String {
    match code {
        Some(c) => format!("ssh ended (exit code {c}) before the helper started (see Details)"),
        None => "the connection ended before the helper started (see Details)".into(),
    }
}

/// A protocol violation by the server. Holds stream ids and kinds only, never peer bytes, so it
/// is safe to show and log (SEC-R26).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Violation {
    #[error("bad frame: {0}")]
    Frame(ProtoError),
    #[error("frame for stream {stream}, which is not open")]
    UnknownStream { stream: u32 },
    #[error("unexpected event on stream {stream}")]
    UnexpectedEvent { stream: u32 },
    #[error("unexpected data on stream {stream}")]
    UnexpectedData { stream: u32 },
    #[error("data after the end on stream {stream}")]
    DataAfterEnd { stream: u32 },
    #[error("more data than allowed on stream {stream}")]
    OverDataLimit { stream: u32 },
    #[error("output beyond the granted credit on stream {stream}")]
    OverCredit { stream: u32 },
    #[error("input credit on stream {stream}, which takes no input credit")]
    UnexpectedInputCredit { stream: u32 },
    #[error("input credit beyond what was sent on stream {stream}")]
    OverInputCredit { stream: u32 },
    #[error("answer that does not fit the request on stream {stream}")]
    WrongResponse { stream: u32 },
    #[error("heartbeat answer that was not asked for")]
    UnsolicitedPong,
    #[error("the helper refused the hello")]
    HelloRefused,
    /// The helper refused the hello because its install id is unusable (R5 `hello::install_id`).
    #[error("the helper could not use its install id")]
    InstallIdRefused,
}

/// Why a call on a running connection failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RemoteError {
    /// The link is not `Connected` (stalled, dropped, reconnecting, closed); calls fail at once.
    #[error("not connected")]
    Disconnected,
    /// The helper answered with an error. Its text is sanitized when shown.
    #[error("{}", rpc_text(.0))]
    Rpc(RpcError),
    /// A client-side cap is reached (64 open streams, 16 PTYs — SEC-R29).
    #[error("too many open remote operations")]
    Busy,
    /// The request's deadline passed; the stream was cancelled.
    #[error("the remote host did not answer in time")]
    Timeout,
    #[error("cancelled")]
    Cancelled,
    /// The server sent more than the client buffers for one stream; the stream was cancelled.
    #[error("the remote host sent more than vr-ide buffers for one operation")]
    Overflow,
    /// The request was refused before sending (a field over its bound, or an operation the
    /// stream does not take).
    #[error("invalid request: {0}")]
    Invalid(ProtoError),
}

fn rpc_text(e: &RpcError) -> String {
    match e {
        RpcError::NotFound => "not found".into(),
        RpcError::Denied => "permission denied".into(),
        RpcError::NotDir => "not a folder".into(),
        RpcError::IsDir => "is a folder".into(),
        RpcError::Exists => "already exists".into(),
        RpcError::NotRegular => "not a regular file".into(),
        RpcError::TooLarge { size, max } => format!("too large ({size} bytes, limit {max})"),
        RpcError::OutsideRoot { .. } => "the link leaves the workspace folder".into(),
        RpcError::BadPath => "invalid path".into(),
        RpcError::Conflict { .. } => "the file changed on the host".into(),
        RpcError::ChangedWhileReading => "the file changed while it was read".into(),
        RpcError::Busy(m) => format!("busy: {}", server_text(m)),
        RpcError::Unsupported => "not supported by the remote helper".into(),
        RpcError::Cancelled => "cancelled".into(),
        RpcError::Timeout => "timed out on the host".into(),
        RpcError::NoGit => "git not found on host".into(),
        RpcError::GitRefused => "git command refused".into(),
        RpcError::Reserved => "reserved error".into(),
        RpcError::Proto { server } => format!("protocol mismatch (helper speaks {server})"),
        RpcError::Io { msg, .. } => format!("i/o error on the host: {}", server_text(msg)),
        RpcError::BadRequest(m) => format!("the helper refused the request: {}", server_text(m)),
    }
}

/// Debug prints variant names and sizes only: `details`, `tail` and `why` hold remote text that
/// must not reach logs through `{:?}` (SEC-R26).
impl std::fmt::Debug for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoHelperBuild => f.write_str("NoHelperBuild"),
            Self::HelperFileMismatch => f.write_str("HelperFileMismatch"),
            Self::PackageHelperMismatch => f.write_str("PackageHelperMismatch"),
            Self::ExeReplaced => f.write_str("ExeReplaced"),
            Self::HelperFileChanged { .. } => f.write_str("HelperFileChanged"),
            Self::DownloadOff => f.write_str("DownloadOff"),
            Self::DownloadFailed { why } => f
                .debug_struct("DownloadFailed")
                .field("why_len", &why.len())
                .finish(),
            Self::DownloadMismatch => f.write_str("DownloadMismatch"),
            Self::NoCurl => f.write_str("NoCurl"),
            Self::StartGarbage { details } => f
                .debug_struct("StartGarbage")
                .field("details_len", &details.len())
                .finish(),
            Self::Proto { server } => f.debug_struct("Proto").field("server", server).finish(),
            Self::Timeout(step) => f.debug_tuple("Timeout").field(step).finish(),
            Self::Ssh { code, tail } => f
                .debug_struct("Ssh")
                .field("code", code)
                .field("tail_len", &tail.len())
                .finish(),
            Self::Protocol(v) => f.debug_tuple("Protocol").field(v).finish(),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::BadInstallDir => f.write_str("BadInstallDir"),
            Self::NoSsh => f.write_str("NoSsh"),
            Self::LocalDir { why, .. } => f.debug_struct("LocalDir").field("why", why).finish(),
            Self::ControlPathTooLong { .. } => f.write_str("ControlPathTooLong"),
            Self::Unsupported { os, arch } => f
                .debug_struct("Unsupported")
                .field("os_len", &os.len())
                .field("arch_len", &arch.len())
                .finish(),
            Self::NoExec { .. } => f.write_str("NoExec"),
            Self::BadDir { why, .. } => f.debug_struct("BadDir").field("why", why).finish(),
            Self::NoParent { .. } => f.write_str("NoParent"),
            Self::InstallIdRefused { .. } => f.write_str("InstallIdRefused"),
            Self::NotWritable { .. } => f.write_str("NotWritable"),
            Self::NoSpace { .. } => f.write_str("NoSpace"),
            Self::NoHasher => f.write_str("NoHasher"),
            Self::HashMismatch => f.write_str("HashMismatch"),
            Self::AuthNeeded => f.write_str("AuthNeeded"),
            Self::MasterGone => f.write_str("MasterGone"),
            Self::RootRefused => f.write_str("RootRefused"),
            Self::Elevated => f.write_str("Elevated"),
        }
    }
}
