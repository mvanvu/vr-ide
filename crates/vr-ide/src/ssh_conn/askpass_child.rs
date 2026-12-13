//! vr-ide run by ssh as `SSH_ASKPASS` (SEC-S2-11, SEC-S2-20). `main` calls [`run_if_asked`]
//! before anything else: no logger, config, panic output, terminal setup or keyring code runs in
//! this mode. The process makes itself non-dumpable with no core file, sends
//! `<WIRE_VERSION>\n<token>\n<prompt>` to the IDE, and prints only the IDE's `Y` reply plus `\n`.
//! Every refusal or error exits 1 with nothing on stdout or stderr.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use zeroize::Zeroizing;

use super::askpass::{ENV_SOCK, ENV_TOKEN, MAX_REQUEST, WIRE_VERSION};

/// The largest reply the child reads (`Y` and the secret).
pub const MAX_REPLY: usize = 16 * 1024;
/// How long the child waits for the IDE's answer (the user may be typing a password or reading
/// the host key dialog).
pub const REPLY_WAIT: Duration = Duration::from_secs(600);
/// How long sending the request may take.
const SEND_WAIT: Duration = Duration::from_secs(5);

/// The exit code when this process is an askpass child ([`ENV_SOCK`] is set), after it has
/// done its whole job; `None` for every other start.
pub fn run_if_asked() -> Option<i32> {
    let sock = std::env::var_os(ENV_SOCK)?;
    std::panic::set_hook(Box::new(|_| {}));
    let answered = std::panic::catch_unwind(|| ask(&sock)).ok().flatten();
    Some(if answered.is_some() { 0 } else { 1 })
}

fn ask(sock: &OsString) -> Option<()> {
    harden()?;
    let token = Zeroizing::new(std::env::var_os(ENV_TOKEN)?.into_vec());
    let mut args = std::env::args_os().skip(1);
    let prompt = args.next()?;
    if args.next().is_some() {
        return None;
    }
    let request = request(&token, prompt.as_bytes())?;
    drop(token);
    let mut stream = UnixStream::connect(sock).ok()?;
    stream.set_write_timeout(Some(SEND_WAIT)).ok()?;
    stream.set_read_timeout(Some(REPLY_WAIT)).ok()?;
    stream.write_all(&request).ok()?;
    stream.shutdown(std::net::Shutdown::Write).ok()?;
    let reply = read_reply(&mut stream)?;
    drop(stream);
    let out = output(&reply)?;
    write_stdout(&out)
}

/// Not dumpable (no ptrace, `/proc/<pid>/` owned by root) and no core file.
fn harden() -> Option<()> {
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable).ok()?;
    let none = rustix::process::Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    rustix::process::setrlimit(rustix::process::Resource::Core, none).ok()
}

/// The request bytes (they hold the token, so zeroized on drop), or `None` when they would pass
/// [`MAX_REQUEST`].
pub(crate) fn request(token: &[u8], prompt: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let len = WIRE_VERSION.len() + 1 + token.len() + 1 + prompt.len();
    if len > MAX_REQUEST || token.contains(&b'\n') {
        return None;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    out.extend_from_slice(WIRE_VERSION.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(token);
    out.push(b'\n');
    out.extend_from_slice(prompt);
    Some(out)
}

/// Reads the whole reply into one zeroized buffer that never grows (no copy left behind), or
/// `None` on an error, a timeout or more than [`MAX_REPLY`] bytes.
fn read_reply(stream: &mut UnixStream) -> Option<Zeroizing<Vec<u8>>> {
    let mut buf = Zeroizing::new(vec![0u8; MAX_REPLY + 1]);
    let mut len = 0;
    loop {
        if len == buf.len() {
            return None;
        }
        match stream.read(&mut buf[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    buf.truncate(len);
    Some(buf)
}

/// What to print for `reply`: the text after `Y` plus `\n`; `None` for anything else.
pub(crate) fn output(reply: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let answer = reply.strip_prefix(b"Y")?;
    let mut out = Zeroizing::new(Vec::with_capacity(answer.len() + 1));
    out.extend_from_slice(answer);
    out.push(b'\n');
    Some(out)
}

/// Writes straight to fd 1 (no std buffer keeps a copy of the secret).
fn write_stdout(mut bytes: &[u8]) -> Option<()> {
    while !bytes.is_empty() {
        match rustix::io::write(rustix::stdio::stdout(), bytes) {
            Ok(0) => return None,
            Ok(n) => bytes = &bytes[n..],
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return None,
        }
    }
    Some(())
}
