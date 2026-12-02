//! Connect: probe → (locate, upload) → launch, with progress and cancel.
//!
//! 1. `Probing`: [`scripts::PROBE`] reports the system, the state of the installed helper and the
//!    hasher. A system other than Linux x86_64 / aarch64 stops here, before anything is uploaded
//!    (AC-R4); so do an unsafe install folder and a host without a hasher (fail closed).
//! 2. Only when the helper is missing or does not match: `Locating` / `Downloading` through
//!    [`crate::builds::helper_for`], then `Uploading` of [`HelperFile::read_verified`]'s bytes
//!    (never the path again) through [`scripts::UPLOAD`].
//! 3. `Starting`: [`scripts::LAUNCH`] verifies and `exec`s the helper in one shell call (SEC-R2);
//!    its stdout and stdin become the session transport. A launch that finds the helper missing or
//!    changed reinstalls once.
//!
//! Every remote failure is a fixed message; remote output stays in a `tail` / `details` field for
//! the "Details" view and is never logged (SEC-R26).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use super::argv::{self, SshEndpoint};
use super::control::ControlMaster;
use super::process::{self, CancelWatch, RunFail};
use super::scripts::{self, InstallDir, RemoteCommand};
use crate::builds::{self, CompiledBuild, HelperFile, HelperOptions, TRIPLES};
use crate::error::{self, ConnectError, Step, Violation};
use crate::remote::{HostInfo, Remote};
use crate::session::{Session, SessionOptions};

/// Deadline of one probe.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
/// Deadline of one upload (a 2–3 MiB helper over a slow link).
pub const UPLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// How long a failed launch may take to report its exit code.
const EXIT_WAIT: Duration = Duration::from_secs(3);
/// Longest os / arch word kept from the probe answer.
const SYSTEM_WORD_MAX: usize = 32;

pub struct ConnectOptions {
    /// `remote.install_dir`, already parsed by [`InstallDir::parse`].
    pub install_dir: InstallDir,
    /// Where the local helper comes from.
    pub helper: HelperOptions,
    /// The user confirmed starting the helper as root (D36 Q7).
    pub allow_root: bool,
    /// Handshake options; `expect_server` is this build's version.
    pub session: SessionOptions,
}

impl ConnectOptions {
    pub fn new(install_dir: InstallDir, helper: HelperOptions) -> Self {
        ConnectOptions {
            install_dir,
            helper,
            allow_root: false,
            session: SessionOptions::new(env!("CARGO_PKG_VERSION")),
        }
    }
}

/// Finds a verified local helper for a triple (production: [`builds::helper_for`]).
pub type Locate<'a> =
    &'a dyn Fn(&str, &dyn Fn(u64, u64), &AtomicBool) -> Result<HelperFile, ConnectError>;

/// Connects with the helper builds compiled into this vr-ide.
pub fn connect(
    ep: &SshEndpoint,
    cm: &ControlMaster,
    opts: ConnectOptions,
    progress: Sender<Step>,
    cancel: Arc<AtomicBool>,
) -> Result<Remote, ConnectError> {
    let helper = &opts.helper;
    let locate =
        |t: &str, p: &dyn Fn(u64, u64), c: &AtomicBool| builds::helper_for(t, helper, p, c);
    connect_with(
        ep,
        cm,
        &opts,
        builds::compiled_builds(),
        &locate,
        &progress,
        &cancel,
    )
}

/// [`connect`] with an explicit build table and helper lookup (tests, the e2e suite).
pub fn connect_with(
    ep: &SshEndpoint,
    cm: &ControlMaster,
    opts: &ConnectOptions,
    table: &[CompiledBuild],
    locate: Locate<'_>,
    progress: &Sender<Step>,
    cancel: &Arc<AtomicBool>,
) -> Result<Remote, ConnectError> {
    let mut build = None;
    let started = start_helper(
        ep, cm, opts, table, locate, progress, cancel, &mut build, true, &mut false,
    )?;
    Ok(Remote::new(started.session, started.info))
}

/// Deadline of one uninstall (a few `rm` over the existing master).
pub const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(15);

/// What [`uninstall`] did on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uninstalled {
    /// Every helper file is gone.
    Removed,
    /// A helper of that install folder still runs (another vr-ide uses it): nothing removed.
    InUse,
}

/// Removes the helper from `dir` on the host ([`scripts::UNINSTALL`]) over the master of `cm`
/// (`ControlMaster=no`, `BatchMode=yes`: never a new login). Forget SSH target (AC-S7) runs it
/// once the place's helper has ended; a remote failure (also a file left behind) is a fixed error.
pub fn uninstall(
    ep: &SshEndpoint,
    cm: &ControlMaster,
    dir: &InstallDir,
) -> Result<Uninstalled, ConnectError> {
    if !ep.ssh.is_absolute() {
        return Err(ConnectError::NoSsh);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let run = Runner {
        ep,
        cm,
        dir,
        cancel: &cancel,
    };
    let cmd = scripts::uninstall(dir)?;
    let out = run.run(&cmd, None, UNINSTALL_TIMEOUT, Step::Probing, &|_| {})?;
    let said = |answer: &str| {
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.trim_end_matches('\r').strip_prefix(scripts::TAG) == Some(answer))
    };
    match out.code {
        Some(0) if said(" ok") => Ok(Uninstalled::Removed),
        Some(scripts::EXIT_IN_USE) if said(" in-use") => Ok(Uninstalled::InUse),
        code => Err(run.exit_error(code, &out.stderr)),
    }
}

/// A helper [`start_helper`] started.
pub(crate) struct Started {
    pub(crate) session: Session,
    pub(crate) info: HostInfo,
}

/// Starts a fresh helper: probe (only while `build` is unknown; it is then set) → install when
/// missing → launch, reinstalling once when the launch finds the helper missing or changed.
/// Without `may_install` nothing is uploaded: a missing helper fails with `HashMismatch` (the
/// supervisor's one reinstall per reconnect cycle, SEC-R17). `installed` is set once an upload
/// went through, also when a later step fails.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_helper(
    ep: &SshEndpoint,
    cm: &ControlMaster,
    opts: &ConnectOptions,
    table: &[CompiledBuild],
    locate: Locate<'_>,
    progress: &Sender<Step>,
    cancel: &Arc<AtomicBool>,
    build: &mut Option<CompiledBuild>,
    may_install: bool,
    installed: &mut bool,
) -> Result<Started, ConnectError> {
    let first = *table.first().ok_or(ConnectError::NoHelperBuild)?;
    if !ep.ssh.is_absolute() {
        return Err(ConnectError::NoSsh);
    }
    let run = Runner {
        ep,
        cm,
        dir: &opts.install_dir,
        cancel,
    };
    let step = |s: Step| {
        let _ = progress.send(s);
    };

    let known = match *build {
        Some(b) => b,
        None => {
            step(Step::Probing);
            let mut answer = run.probe(&first)?;
            let triple = answer.triple()?;
            let found = *table
                .iter()
                .find(|b| b.triple == triple)
                .ok_or(ConnectError::NoHelperBuild)?;
            if found != first {
                answer = run.probe(&found)?;
            }
            match answer.state {
                State::BadPerm => return Err(run.bad_dir()),
                State::NoParent => return Err(run.no_parent()),
                _ if answer.hasher == "none" => return Err(ConnectError::NoHasher),
                _ => {}
            }
            *build = Some(found);
            if answer.state != State::Ok {
                if !may_install {
                    return Err(ConnectError::HashMismatch);
                }
                run.install(&found, locate, &step)?;
                *installed = true;
            }
            found
        }
    };
    loop {
        step(Step::Starting);
        match run.launch(&known, opts) {
            Ok((session, info)) => {
                step(Step::Ready);
                return Ok(Started { session, info });
            }
            Err(Launch::Reinstall) if may_install && !*installed => {
                run.install(&known, locate, &step)?;
                *installed = true;
            }
            Err(Launch::Reinstall) => return Err(ConnectError::HashMismatch),
            Err(Launch::Fail(e)) => return Err(e),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ok,
    Missing,
    Mismatch,
    BadPerm,
    /// A parent of the install folder does not exist.
    NoParent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Probe {
    os: String,
    arch: String,
    state: State,
    hasher: String,
}

impl Probe {
    fn triple(&self) -> Result<&'static str, ConnectError> {
        let unsupported = || ConnectError::Unsupported {
            os: self.os.clone(),
            arch: self.arch.clone(),
        };
        if self.os != "Linux" {
            return Err(unsupported());
        }
        match self.arch.as_str() {
            "x86_64" | "amd64" => Ok(TRIPLES[0]),
            "aarch64" | "arm64" => Ok(TRIPLES[1]),
            _ => Err(unsupported()),
        }
    }
}

/// The first `vride1:` line of the probe output; other lines (a banner) are ignored.
fn parse_probe(out: &[u8]) -> Option<Probe> {
    let text = String::from_utf8_lossy(out);
    let line = text
        .lines()
        .find_map(|l| l.trim_end_matches('\r').strip_prefix(scripts::TAG))?;
    let (mut os, mut arch, mut state, mut hasher) = (None, None, None, None);
    for word in line.split_whitespace() {
        match word.split_once('=') {
            Some(("os", v)) => os = Some(system_word(v)),
            Some(("arch", v)) => arch = Some(system_word(v)),
            Some(("state", v)) => {
                state = Some(match v {
                    "ok" => State::Ok,
                    "missing" => State::Missing,
                    "mismatch" => State::Mismatch,
                    "badperm" => State::BadPerm,
                    "noparent" => State::NoParent,
                    _ => return None,
                });
            }
            Some(("hasher", v)) if ["sha256sum", "shasum", "openssl", "none"].contains(&v) => {
                hasher = Some(v.to_string());
            }
            _ => {}
        }
    }
    Some(Probe {
        // `uname` may print nothing: still a named (empty-looking) system, never a guess.
        os: os.unwrap_or_default(),
        arch: arch.unwrap_or_default(),
        state: state?,
        hasher: hasher?,
    })
}

/// A remote `uname` word, made safe to show and short.
fn system_word(v: &str) -> String {
    let capped: String = v.chars().take(SYSTEM_WORD_MAX).collect();
    error::server_text(&capped)
}

enum Launch {
    /// The helper was missing or did not match at launch time.
    Reinstall,
    Fail(ConnectError),
}

struct Runner<'a> {
    ep: &'a SshEndpoint,
    cm: &'a ControlMaster,
    dir: &'a InstallDir,
    cancel: &'a Arc<AtomicBool>,
}

impl Runner<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn bad_dir(&self) -> ConnectError {
        ConnectError::BadDir {
            dir: self.dir.display(),
            why: "link, owner or mode check failed",
        }
    }

    fn no_parent(&self) -> ConnectError {
        ConnectError::NoParent {
            dir: self.dir.display(),
        }
    }

    fn run(
        &self,
        cmd: &RemoteCommand,
        input: Option<Arc<Vec<u8>>>,
        timeout: Duration,
        step: Step,
        sent: &dyn Fn(u64),
    ) -> Result<process::Output, ConnectError> {
        if self.cancelled() {
            return Err(ConnectError::Cancelled);
        }
        let argv = argv::channel(self.cm, self.ep, cmd);
        process::run(self.ep.command(&argv), input, timeout, self.cancel, sent).map_err(|f| match f
        {
            RunFail::Spawn => ConnectError::NoSsh,
            RunFail::Cancelled => ConnectError::Cancelled,
            RunFail::Timeout => ConnectError::Timeout(step),
        })
    }

    fn probe(&self, build: &CompiledBuild) -> Result<Probe, ConnectError> {
        let cmd = scripts::probe(self.dir, build)?;
        let out = self.run(&cmd, None, PROBE_TIMEOUT, Step::Probing, &|_| {})?;
        if out.code == Some(0)
            && let Some(p) = parse_probe(&out.stdout)
        {
            return Ok(p);
        }
        Err(self.exit_error(out.code, &out.stderr))
    }

    fn install(
        &self,
        build: &CompiledBuild,
        locate: Locate<'_>,
        step: &dyn Fn(Step),
    ) -> Result<(), ConnectError> {
        step(Step::Locating);
        let file = locate(
            build.triple,
            &|got, total| step(Step::Downloading { got, total }),
            self.cancel,
        )?;
        if file.sha256 != build.sha256 || file.size != build.size {
            return Err(ConnectError::HelperFileMismatch);
        }
        let bytes = file.read_verified()?;
        if self.cancelled() {
            return Err(ConnectError::Cancelled);
        }
        let total = bytes.len() as u64;
        step(Step::Uploading { sent: 0, total });
        let cmd = scripts::upload(self.dir, build, &temp_id()?)?;
        let out = self.run(
            &cmd,
            Some(Arc::new(bytes)),
            UPLOAD_TIMEOUT,
            Step::Uploading { sent: 0, total },
            &|sent| step(Step::Uploading { sent, total }),
        )?;
        let tagged = String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.trim_end_matches('\r') == concat!("vride1:", " ok"));
        match out.code {
            Some(0) if tagged => Ok(()),
            code => Err(self.exit_error(code, &out.stderr)),
        }
    }

    fn launch(
        &self,
        build: &CompiledBuild,
        opts: &ConnectOptions,
    ) -> Result<(Session, HostInfo), Launch> {
        let fail = Launch::Fail;
        if self.cancelled() {
            return Err(fail(ConnectError::Cancelled));
        }
        let cmd = scripts::launch(self.dir, build, opts.allow_root).map_err(fail)?;
        let argv = argv::channel(self.cm, self.ep, &cmd);
        let proc = process::spawn(self.ep.command(&argv)).map_err(|_| fail(ConnectError::NoSsh))?;
        let (transport, handle) = proc
            .into_transport()
            .map_err(|_| fail(ConnectError::NoSsh))?;
        let watch = CancelWatch::new(self.cancel.clone(), transport.killer());
        let started = Session::start(transport, opts.session.clone());
        drop(watch);
        let err = match started {
            Ok(started) => return Ok(started),
            Err(e) => e,
        };
        // The shell or the helper ended before the marker: its exit code says why, so it gets a
        // bounded wait to exit by itself before the kill.
        let code = match &err {
            ConnectError::Ssh { .. } if !self.cancelled() => handle.wait_timeout(EXIT_WAIT),
            _ => None,
        };
        handle.kill();
        if self.cancelled() {
            return Err(fail(ConnectError::Cancelled));
        }
        match err {
            ConnectError::Ssh { tail, .. } => {
                let code = code.or_else(|| handle.wait_timeout(EXIT_WAIT)).flatten();
                match code {
                    Some(scripts::EXIT_MISSING | scripts::EXIT_MISMATCH) => Err(Launch::Reinstall),
                    _ => {
                        let mapped = self.exit_error(code, &handle.stderr_tail());
                        Err(fail(match mapped {
                            // Keep the pre-marker stdout when stderr had nothing to show.
                            ConnectError::Ssh { code, tail: t } if t.is_empty() => {
                                ConnectError::Ssh { code, tail }
                            }
                            other => other,
                        }))
                    }
                }
            }
            other => Err(fail(self.start_error(other))),
        }
    }

    /// A handshake failure other than an early end. Only the helper's install id refusal names the
    /// folder; any other refused hello stays a protocol error (the helper ran, so no message may
    /// claim nothing was run).
    fn start_error(&self, e: ConnectError) -> ConnectError {
        match e {
            ConnectError::Protocol(Violation::InstallIdRefused) => ConnectError::InstallIdRefused {
                dir: self.dir.display(),
            },
            other => other,
        }
    }

    /// The fixed error for a script or helper exit code; `stderr` only reaches a `tail`.
    fn exit_error(&self, code: Option<i32>, stderr: &[u8]) -> ConnectError {
        let dir = self.dir.display();
        match code {
            Some(scripts::EXIT_MISSING | scripts::EXIT_MISMATCH) => ConnectError::HashMismatch,
            Some(scripts::EXIT_BAD_DIR) => self.bad_dir(),
            Some(scripts::EXIT_NO_PARENT) => self.no_parent(),
            Some(scripts::EXIT_NO_HASHER) => ConnectError::NoHasher,
            Some(scripts::EXIT_NO_SPACE) => ConnectError::NoSpace { dir },
            Some(scripts::EXIT_NOT_WRITABLE) => ConnectError::NotWritable { dir },
            Some(scripts::EXIT_NOEXEC) => ConnectError::NoExec { dir },
            Some(HELPER_EXIT_ROOT) => ConnectError::RootRefused,
            Some(HELPER_EXIT_ELEVATED) => ConnectError::Elevated,
            Some(SSH_FAILED) => self.ssh_failed(stderr),
            code => ConnectError::Ssh {
                code,
                tail: error::details(stderr),
            },
        }
    }

    /// ssh's own failure (255): a login prompt BatchMode refused, a master that is gone, or
    /// another ssh error with its text kept for "Details".
    fn ssh_failed(&self, stderr: &[u8]) -> ConnectError {
        let asked_login = contains(stderr, b"Permission denied")
            || contains(stderr, b"password:")
            || contains(stderr, b"passphrase");
        if asked_login {
            ConnectError::AuthNeeded
        } else if !self.cm.check(self.ep) {
            ConnectError::MasterGone
        } else {
            ConnectError::Ssh {
                code: Some(SSH_FAILED),
                tail: error::details(stderr),
            }
        }
    }
}

/// vr-server's exit codes before the start marker (R5 `main.rs`).
const HELPER_EXIT_ROOT: i32 = 3;
const HELPER_EXIT_ELEVATED: i32 = 4;
/// ssh's exit code for its own errors.
const SSH_FAILED: i32 = 255;

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// 16 random hex digits; not a secret, only keeps concurrent installers' temp files apart.
fn temp_id() -> Result<String, ConnectError> {
    let mut b = [0u8; 8];
    let mut got = 0;
    while got < b.len() {
        let rest = b.get_mut(got..).unwrap_or_default();
        got += rustix::rand::getrandom(rest, rustix::rand::GetRandomFlags::empty())
            .map_err(|_| ConnectError::Cancelled)?;
    }
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner_parts() -> (SshEndpoint, ControlMaster, InstallDir, Arc<AtomicBool>) {
        let ep = SshEndpoint {
            // `false` exits 1 at once: `-O check` reports the master as gone.
            ssh: "/bin/false".into(),
            target: vec!["h".into()],
            path_env: "/usr/bin:/bin".into(),
            env_remove: vec![],
            cwd: "/".into(),
        };
        let cm = ControlMaster::plan(Path::new("/nonexistent"), None, true).unwrap();
        (
            ep,
            cm,
            InstallDir::default(),
            Arc::new(AtomicBool::new(false)),
        )
    }

    use std::path::Path;

    #[test]
    fn ssh_exit_codes_map_to_fixed_errors() {
        let (ep, cm, dir, cancel) = runner_parts();
        let r = Runner {
            ep: &ep,
            cm: &cm,
            dir: &dir,
            cancel: &cancel,
        };
        let d = "~/.vr-ide-server".to_string();
        let cases: Vec<(Option<i32>, &[u8], ConnectError)> = vec![
            (Some(41), b"", ConnectError::HashMismatch),
            (
                Some(42),
                b"",
                ConnectError::BadDir {
                    dir: d.clone(),
                    why: "link, owner or mode check failed",
                },
            ),
            (Some(43), b"", ConnectError::NoParent { dir: d.clone() }),
            (Some(44), b"", ConnectError::NoHasher),
            (Some(45), b"", ConnectError::NoSpace { dir: d.clone() }),
            (Some(46), b"", ConnectError::NotWritable { dir: d.clone() }),
            (
                Some(126),
                b"sh: 1: exec: Permission denied",
                ConnectError::NoExec { dir: d },
            ),
            (
                Some(3),
                b"vr-server: refusing root",
                ConnectError::RootRefused,
            ),
            (Some(4), b"", ConnectError::Elevated),
            (
                Some(255),
                b"Permission denied (publickey,password).",
                ConnectError::AuthNeeded,
            ),
            (
                Some(255),
                b"Control socket connect: gone",
                ConnectError::MasterGone,
            ),
            (
                Some(7),
                b"weird\x1b[31m",
                ConnectError::Ssh {
                    code: Some(7),
                    tail: error::details(b"weird\x1b[31m"),
                },
            ),
            (
                None,
                b"",
                ConnectError::Ssh {
                    code: None,
                    tail: String::new(),
                },
            ),
        ];
        for (code, stderr, want) in cases {
            assert_eq!(r.exit_error(code, stderr), want, "{code:?}");
        }
    }

    #[test]
    fn ssh_only_an_install_id_refusal_names_the_folder() {
        let (ep, cm, dir, cancel) = runner_parts();
        let r = Runner {
            ep: &ep,
            cm: &cm,
            dir: &dir,
            cancel: &cancel,
        };
        assert_eq!(
            r.start_error(ConnectError::Protocol(Violation::InstallIdRefused)),
            ConnectError::InstallIdRefused {
                dir: "~/.vr-ide-server".into()
            }
        );
        // Any other refused hello is the helper breaking the protocol, not a folder problem.
        let other = ConnectError::Protocol(Violation::HelloRefused);
        assert_eq!(r.start_error(other.clone()), other);
        assert!(!other.to_string().contains("nothing was run"));
        assert_eq!(
            r.start_error(ConnectError::Timeout(Step::Starting)),
            ConnectError::Timeout(Step::Starting)
        );
    }

    #[test]
    fn ssh_probe_answer_parsing() {
        let p = parse_probe(
            b"Welcome to the host\nvride1: os=Linux arch=aarch64 state=missing hasher=shasum\n",
        )
        .unwrap();
        assert_eq!(p.triple().unwrap(), TRIPLES[1]);
        assert_eq!(p.state, State::Missing);
        assert_eq!(p.hasher, "shasum");
        let p = parse_probe(b"vride1: os=FreeBSD arch=amd64 state=missing hasher=none").unwrap();
        assert_eq!(
            p.triple(),
            Err(ConnectError::Unsupported {
                os: "FreeBSD".into(),
                arch: "amd64".into()
            })
        );
        let p =
            parse_probe(b"vride1: os=Linux arch=x86_64 state=noparent hasher=sha256sum").unwrap();
        assert_eq!(p.state, State::NoParent);
        let p = parse_probe(b"vride1: os=Linux arch=riscv64 state=ok hasher=sha256sum").unwrap();
        assert!(matches!(p.triple(), Err(ConnectError::Unsupported { .. })));
        // Remote words are sanitized and capped.
        let p = parse_probe(
            format!(
                "vride1: os=Li\x1bnux{} arch=x86_64 state=ok hasher=openssl",
                "x".repeat(99)
            )
            .as_bytes(),
        )
        .unwrap();
        assert!(!p.os.contains('\x1b') && p.os.chars().count() < 60);
        // No answer line, a bad state or hasher: no answer.
        assert_eq!(parse_probe(b"just a banner\n"), None);
        assert_eq!(
            parse_probe(b"vride1: os=Linux arch=x86_64 state=fine hasher=none"),
            None
        );
        assert_eq!(
            parse_probe(b"vride1: os=Linux arch=x86_64 state=ok hasher=md5"),
            None
        );
    }

    #[test]
    fn ssh_temp_id_is_16_hex() {
        let a = temp_id().unwrap();
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, temp_id().unwrap());
    }
}
