//! Integrated terminal backend: a PTY child, an emulator fed by a reader thread, and the
//! key / paste / mouse encodings. The UI only sees this crate's own types.

mod alt;
mod attention;
mod hyperlink;
mod input;
mod link;
mod marker;
mod snapshot;
mod terminal;
mod types;

pub use attention::Attention;
pub use hyperlink::{LinkHit, LinkSpan, LinkTarget, MAX_LINK_LEN, find_links, link_at};
pub use input::{
    KeyCode, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseKind, encode_key, encode_mouse,
    encode_paste,
};
pub use link::{AttachOptions, Foreground, PtyControl, PtyLink, PtySignal};
pub use terminal::{KILL_GRACE, MAX_PENDING_INPUT, Terminal};
pub use types::{
    Cell, CellFlags, Color, Cursor, CursorShape, Grid, HyperlinkRun, Modes, Notify, SpawnExtras,
    SpawnOptions, TermError, TermStatus,
};
