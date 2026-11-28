//! The seam for a PTY that lives elsewhere (a remote host): its output and input arrive as two
//! pipe fds, everything else goes through [`PtyControl`]. `Terminal::attach` runs the same
//! emulator, reader and writer over them as a local spawn.

use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Duration;

use crate::types::{TermError, TermStatus};

/// The signals a terminal sends to its program's process group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PtySignal {
    Hup,
    Kill,
}

/// Who holds the PTY's keyboard, as last known by the side that owns the PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Foreground {
    /// The PTY's root program (the shell) is the foreground process group.
    pub shell: bool,
    /// The foreground process group id on the side that owns the PTY.
    pub pgid: u32,
}

/// What a terminal asks of a PTY it does not own.
pub trait PtyControl: Send + Sync {
    /// Resizes the PTY; `px_w` / `px_h` are the whole window in pixels (0: not known).
    fn resize(&self, cols: u16, rows: u16, px_w: u16, px_h: u16) -> Result<(), TermError>;
    /// Signals the program's process group; false once it has exited (or the link is gone).
    /// Called without any terminal lock held, but it still runs on the caller's thread: keep it short.
    fn signal(&self, sig: PtySignal) -> bool;
    /// The last known foreground group.
    fn foreground(&self) -> Option<Foreground>;
    /// The program's pid on the side that owns the PTY.
    fn pid(&self) -> Option<u32>;
    /// Blocks up to `timeout` for the end of the program: `Some(Exited(code))`, or
    /// `Some(ConnectionLost)` when the link dropped; `None` while it still runs.
    fn wait(&self, timeout: Duration) -> Option<TermStatus>;
}

/// A PTY reached through two pipes: the program's output to read, its input to write.
pub struct PtyLink {
    pub output: OwnedFd,
    pub input: OwnedFd,
    pub control: Arc<dyn PtyControl>,
}

impl std::fmt::Debug for PtyLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyLink")
            .field("output", &self.output)
            .field("input", &self.input)
            .finish_non_exhaustive()
    }
}

/// Size and history of an attached terminal (the PTY itself was sized by whoever created it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachOptions {
    pub cols: u16,
    pub rows: u16,
    /// Lines of history kept above the screen.
    pub scrollback: usize,
}
