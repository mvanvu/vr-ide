//! The helper's library entry; `main`, tests and the testkit run [`serve`] in-process.
//!
//! The helper faces an untrusted peer on the far side of its stdin: every client frame is
//! decoded with the bounded `vr-proto` decoder, every stream is capped, and nothing here opens a
//! socket or a FIFO (SEC-R4). Its only channel is stdin/stdout.

#![deny(clippy::print_stdout, clippy::dbg_macro)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use std::ffi::OsString;

pub mod conn;
pub mod dispatch;
pub mod fs_read;
pub mod fs_write;
pub mod git;
pub mod hello;
mod inbox;
pub mod limits;
pub mod log;
pub mod procs;
pub mod pty;
pub mod resolve;
pub mod search;
pub mod token;
pub mod watch;

pub use conn::{DropReason, End, ServeOptions, serve};

/// Real and effective ids of the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ids {
    pub uid: u32,
    pub euid: u32,
    pub gid: u32,
    pub egid: u32,
}

impl Ids {
    pub fn current() -> Ids {
        use rustix::process::{getegid, geteuid, getgid, getuid};
        Ids {
            uid: getuid().as_raw(),
            euid: geteuid().as_raw(),
            gid: getgid().as_raw(),
            egid: getegid().as_raw(),
        }
    }
}

/// Why the helper refuses to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Real and effective ids differ (setuid / setgid): never run elevated (SEC-R28).
    #[error("real and effective ids differ")]
    Elevated,
    /// uid 0 without `--allow-root` (the client asks the user first, D36 Q7).
    #[error("refusing to run as root without --allow-root")]
    Root,
}

/// The start-up id rule of `main`.
pub fn check_ids(ids: Ids, allow_root: bool) -> Result<(), Refusal> {
    if ids.uid != ids.euid || ids.gid != ids.egid {
        return Err(Refusal::Elevated);
    }
    if ids.uid == 0 && !allow_root {
        return Err(Refusal::Root);
    }
    Ok(())
}

/// Command line of the helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Version,
    Stdio { allow_root: bool },
}

/// Exactly `--version`, `--stdio` or `--stdio --allow-root`; anything else is refused.
pub fn parse_args(args: &[OsString]) -> Option<Mode> {
    let words: Vec<&str> = args.iter().map(|a| a.to_str()).collect::<Option<_>>()?;
    match words.as_slice() {
        ["--version"] => Some(Mode::Version),
        ["--stdio"] => Some(Mode::Stdio { allow_root: false }),
        ["--stdio", "--allow-root"] => Some(Mode::Stdio { allow_root: true }),
        _ => None,
    }
}
