//! Byte transports to the helper.
//!
//! A [`Transport`] is a reader (the helper's stdout), a writer (its stdin) and a [`Killer`] that
//! ends the link both ways from any thread, so a read blocked on a silent or hostile helper
//! returns. The ssh process transport (R14) builds one from the child's pipes and kills the ssh
//! process group; [`pipe`] gives an in-process pair for tests and the testkit.

use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::Arc;

/// Ends a transport. Idempotent; called from any thread.
#[derive(Clone)]
pub struct Killer(Arc<dyn Fn() + Send + Sync>);

impl Killer {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Killer(Arc::new(f))
    }

    pub fn kill(&self) {
        (self.0)()
    }
}

impl std::fmt::Debug for Killer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Killer")
    }
}

/// The two byte streams of one helper launch plus the way to end them.
pub struct Transport {
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    killer: Killer,
}

impl Transport {
    /// `killer` must make a blocked `reader.read` return (end of stream or error).
    pub fn new(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        killer: Killer,
    ) -> Self {
        Transport {
            reader: Box::new(reader),
            writer: Box::new(writer),
            killer,
        }
    }

    pub fn killer(&self) -> Killer {
        self.killer.clone()
    }

    pub fn into_parts(self) -> (Box<dyn Read + Send>, Box<dyn Write + Send>, Killer) {
        (self.reader, self.writer, self.killer)
    }
}

/// The helper's side of [`pipe`]: read what the client writes, write what the client reads.
/// Both are handles of one stream; dropping both ends the link for the client.
pub struct PipePeer {
    pub reader: UnixStream,
    pub writer: UnixStream,
}

/// An in-process byte pipe pair: an anonymous, unnamed socket pair (never bound, never
/// listening), chosen over two OS pipes because a shutdown from any thread wakes a blocked read
/// on either side, which is what [`Killer`] needs.
pub fn pipe() -> io::Result<(Transport, PipePeer)> {
    let (client, server) = UnixStream::pair()?;
    let reader = client.try_clone()?;
    let writer = client.try_clone()?;
    let killer = Killer::new(move || {
        // NotConnected after an earlier shutdown is the idempotent case.
        let _ = client.shutdown(Shutdown::Both);
    });
    let peer = PipePeer {
        reader: server.try_clone()?,
        writer: server,
    };
    Ok((Transport::new(reader, writer, killer), peer))
}
