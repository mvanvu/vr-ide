//! Clipboard access: the system clipboard through arboard when a display is reachable,
//! otherwise OSC 52 (the terminal sets its host's clipboard, which also works over SSH).

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub trait Clipboard {
    fn set(&mut self, text: &str) -> Result<(), String>;
    fn get(&mut self) -> Option<String>;
    /// Sets the primary selection, which a middle click pastes on X11 and Wayland. Where the
    /// system has none, nothing happens.
    fn set_primary(&mut self, _text: &str) -> Result<(), String> {
        Ok(())
    }
    /// When [`Clipboard::set`] was last called, so an older text does not replace that one;
    /// `None`: never, or not known.
    fn set_at(&self) -> Option<Instant> {
        None
    }
    /// Short name for notices and logs.
    fn kind(&self) -> &'static str;
}

/// In-memory clipboard with a primary selection; clones share the content (tests keep a
/// handle to inspect it).
#[derive(Debug, Clone, Default)]
pub struct MemoryClipboard {
    text: Arc<Mutex<Option<String>>>,
    primary: Arc<Mutex<Option<String>>>,
    at: Arc<Mutex<Option<Instant>>>,
}

impl MemoryClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contents(&self) -> Option<String> {
        lock(&self.text).clone()
    }

    /// What the primary selection holds.
    pub fn primary(&self) -> Option<String> {
        lock(&self.primary).clone()
    }
}

fn lock<T>(slot: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(|p| p.into_inner())
}

fn set_text(clipboard: &mut arboard::Clipboard, text: &str) -> Result<(), String> {
    clipboard.set_text(text).map_err(|e| e.to_string())
}

/// Sets the primary selection of `clipboard` (X11 and Wayland); other systems have none.
fn set_primary_text(clipboard: &mut arboard::Clipboard, text: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use arboard::{LinuxClipboardKind, SetExtLinux};
        let set = clipboard.set().clipboard(LinuxClipboardKind::Primary);
        match set.text(text) {
            Ok(()) | Err(arboard::Error::ClipboardNotSupported) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (clipboard, text);
        Ok(())
    }
}

/// The text on `clipboard`; `None` when it holds none.
fn read_text(clipboard: &mut arboard::Clipboard) -> Result<Option<String>, String> {
    match clipboard.get_text() {
        Ok(text) => Ok(Some(text)),
        Err(arboard::Error::ContentNotAvailable | arboard::Error::ConversionFailure) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

impl Clipboard for MemoryClipboard {
    fn set(&mut self, text: &str) -> Result<(), String> {
        *lock(&self.at) = Some(Instant::now());
        *lock(&self.text) = Some(text.to_owned());
        Ok(())
    }

    fn set_primary(&mut self, text: &str) -> Result<(), String> {
        *lock(&self.primary) = Some(text.to_owned());
        Ok(())
    }

    fn get(&mut self) -> Option<String> {
        self.contents()
    }

    fn set_at(&self) -> Option<Instant> {
        *lock(&self.at)
    }

    fn kind(&self) -> &'static str {
        "memory"
    }
}

/// Writes OSC 52 sequences to `out`. Terminals rarely allow reading the clipboard back,
/// so paste returns the last text copied from this editor.
pub struct Osc52Clipboard<W: Write> {
    out: W,
    last: Option<String>,
    at: Option<Instant>,
}

impl<W: Write> Osc52Clipboard<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            last: None,
            at: None,
        }
    }

    pub fn into_inner(self) -> W {
        self.out
    }

    fn write(&mut self, sequence: String) -> Result<(), String> {
        self.out
            .write_all(sequence.as_bytes())
            .and_then(|()| self.out.flush())
            .map_err(|e| e.to_string())
    }
}

impl<W: Write> Clipboard for Osc52Clipboard<W> {
    fn set(&mut self, text: &str) -> Result<(), String> {
        self.at = Some(Instant::now());
        self.last = Some(text.to_owned());
        self.write(osc52_sequence('c', text))
    }

    fn get(&mut self) -> Option<String> {
        self.last.clone()
    }

    fn set_primary(&mut self, text: &str) -> Result<(), String> {
        self.write(osc52_sequence('p', text))
    }

    fn set_at(&self) -> Option<Instant> {
        self.at
    }

    fn kind(&self) -> &'static str {
        "osc52"
    }
}

/// System clipboard with OSC 52 as the fallback when arboard fails at runtime.
pub struct SystemClipboard {
    inner: Option<arboard::Clipboard>,
    fallback: Osc52Clipboard<std::io::Stdout>,
    at: Option<Instant>,
}

impl Clipboard for SystemClipboard {
    fn set(&mut self, text: &str) -> Result<(), String> {
        self.at = Some(Instant::now());
        match or_reconnect(&mut self.inner, reconnect, |c| set_text(c, text)) {
            Ok(()) => {
                self.fallback.last = Some(text.to_owned());
                Ok(())
            }
            Err(e) => {
                tracing::warn!(error = %e, "system clipboard failed; using OSC 52");
                self.fallback.set(text)
            }
        }
    }

    fn get(&mut self) -> Option<String> {
        text_or_last(&mut self.inner, reconnect, read_text, &self.fallback.last)
    }

    fn set_primary(&mut self, text: &str) -> Result<(), String> {
        or_reconnect(&mut self.inner, reconnect, |c| set_primary_text(c, text))
            .or_else(|_| self.fallback.set_primary(text))
    }

    fn set_at(&self) -> Option<Instant> {
        self.at
    }

    fn kind(&self) -> &'static str {
        "system"
    }
}

/// The clipboard for a real terminal session.
pub fn system() -> Box<dyn Clipboard> {
    let has_display = ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
    if has_display && let Ok(inner) = arboard::Clipboard::new() {
        return Box::new(SystemClipboard {
            inner: Some(inner),
            fallback: Osc52Clipboard::new(std::io::stdout()),
            at: None,
        });
    }
    Box::new(Osc52Clipboard::new(std::io::stdout()))
}

/// Runs `run` on the connection in `inner`; without one, or when it fails, once more on the one
/// `connect` puts there: a connection whose X server ended never works again.
fn or_reconnect<C, T>(
    inner: &mut Option<C>,
    connect: impl Fn(&mut Option<C>),
    run: impl Fn(&mut C) -> Result<T, String>,
) -> Result<T, String> {
    if let Some(c) = inner
        && let Ok(done) = run(c)
    {
        return Ok(done);
    }
    connect(inner);
    match inner {
        Some(c) => run(c),
        None => Err(UNAVAILABLE.into()),
    }
}

/// What a paste gets: the text on the system clipboard; `last`, the text last copied here, only
/// when that holds no text or cannot be reached on a new connection either.
fn text_or_last<C>(
    inner: &mut Option<C>,
    connect: impl Fn(&mut Option<C>),
    read: impl Fn(&mut C) -> Result<Option<String>, String>,
    last: &Option<String>,
) -> Option<String> {
    let text = or_reconnect(inner, connect, read).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "system clipboard not read; pasting the last copy made here");
        None
    });
    text.or_else(|| last.clone())
}

/// Replaces the connection in `inner` by a new one (`None` when the system has no clipboard).
fn reconnect(inner: &mut Option<arboard::Clipboard>) {
    // On X11 arboard shares one connection and lets go of it only when a drop counts three
    // owners. The worker thread of a dead one is gone, so a second handle counts in its place.
    let second = inner.as_ref().and_then(|_| arboard::Clipboard::new().ok());
    *inner = None;
    drop(second);
    *inner = arboard::Clipboard::new().ok();
}

/// The system clipboard in the native window: no OSC 52 fallback (there is no terminal to
/// read it). When the system clipboard cannot be reached, copies stay inside vr-ide.
pub struct WindowClipboard {
    inner: Option<arboard::Clipboard>,
    last: Option<String>,
    at: Option<Instant>,
}

impl WindowClipboard {
    pub fn new() -> Self {
        Self {
            inner: arboard::Clipboard::new().ok(),
            last: None,
            at: None,
        }
    }
}

impl Default for WindowClipboard {
    fn default() -> Self {
        Self::new()
    }
}

/// The error of a clipboard that cannot reach the system (the window without one).
pub const UNAVAILABLE: &str = "the system clipboard is not available; copied inside vr-ide only";

/// The same for the primary selection, of which vr-ide keeps no copy.
pub const PRIMARY_UNAVAILABLE: &str = "the primary selection is not available";

/// A clipboard error as shown in `lang`; an error the system words itself is shown as it is.
pub fn error_text(lang: crate::i18n::Lang, error: &str) -> String {
    if error == UNAVAILABLE {
        crate::i18n::t(lang, "app.clipboard_unavailable").to_string()
    } else if error == PRIMARY_UNAVAILABLE {
        crate::i18n::t(lang, "app.primary_unavailable").to_string()
    } else {
        error.to_string()
    }
}

impl Clipboard for WindowClipboard {
    fn set(&mut self, text: &str) -> Result<(), String> {
        self.at = Some(Instant::now());
        self.last = Some(text.to_owned());
        or_reconnect(&mut self.inner, reconnect, |c| set_text(c, text))
    }

    fn get(&mut self) -> Option<String> {
        text_or_last(&mut self.inner, reconnect, read_text, &self.last)
    }

    fn set_primary(&mut self, text: &str) -> Result<(), String> {
        or_reconnect(&mut self.inner, reconnect, |c| set_primary_text(c, text)).map_err(|e| {
            if e == UNAVAILABLE {
                PRIMARY_UNAVAILABLE.into()
            } else {
                e
            }
        })
    }

    fn set_at(&self) -> Option<Instant> {
        self.at
    }

    fn kind(&self) -> &'static str {
        "system"
    }
}

/// `ESC ] 52 ; <target> ; <base64> BEL`: `c` is the clipboard, `p` the primary selection.
pub fn osc52_sequence(target: char, text: &str) -> String {
    format!("\x1b]52;{target};{}\x07", base64(text.as_bytes()))
}

/// Standard base64 with padding (RFC 4648).
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (input, want) in cases {
            assert_eq!(base64(input.as_bytes()), want, "{input:?}");
        }
    }

    #[test]
    fn osc52_fallback_writes_sequence_and_pastes_last_copy() {
        let mut c = Osc52Clipboard::new(Vec::new());
        c.set("Xin chào").unwrap();
        assert_eq!(c.get().as_deref(), Some("Xin chào"));
        let out = String::from_utf8(c.into_inner()).unwrap();
        assert_eq!(
            out,
            format!("\x1b]52;c;{}\x07", base64("Xin chào".as_bytes()))
        );
    }

    /// A connection that is `true` while it works.
    fn alive(c: &mut bool) -> Result<(), String> {
        c.then_some(()).ok_or_else(|| "dead".to_string())
    }

    #[test]
    fn a_copy_connects_again_when_the_connection_died_or_was_never_there() {
        for start in [Some(false), None] {
            let mut inner = start;
            assert_eq!(or_reconnect(&mut inner, |i| *i = Some(true), alive), Ok(()));
            assert_eq!(inner, Some(true), "the new connection is kept");
        }
        let mut inner = Some(true);
        let same = |_: &mut Option<bool>| panic!("a working connection is kept");
        assert_eq!(or_reconnect(&mut inner, same, alive), Ok(()));
    }

    #[test]
    fn a_copy_that_fails_on_a_new_connection_too_is_an_error() {
        let mut inner = Some(false);
        assert_eq!(
            or_reconnect(&mut inner, |i| *i = None, alive),
            Err(UNAVAILABLE.to_string())
        );
        assert_eq!(
            or_reconnect(&mut inner, |i| *i = Some(false), alive),
            Err("dead".to_string())
        );
    }

    /// The text on a connection that is `Some` while it works.
    fn read(c: &mut Option<&str>) -> Result<Option<String>, String> {
        c.map(|t| Some(t.to_string()))
            .ok_or_else(|| "dead".to_string())
    }

    #[test]
    fn a_paste_connects_again_and_reads_the_clipboard_not_the_last_copy_made_here() {
        let last = Some("old".to_string());
        for start in [Some(None), None] {
            let mut inner = start;
            let text = text_or_last(&mut inner, |i| *i = Some(Some("new")), read, &last);
            assert_eq!(text.as_deref(), Some("new"));
            assert_eq!(inner, Some(Some("new")), "the new connection is kept");
        }
        // Nothing to connect to: what was copied in vr-ide is all there is.
        let mut inner = Some(None);
        assert_eq!(text_or_last(&mut inner, |i| *i = None, read, &last), last);
    }

    #[test]
    fn a_paste_of_a_clipboard_without_text_keeps_the_working_connection() {
        let last = Some("old".to_string());
        let same = |_: &mut Option<()>| panic!("a working connection is kept");
        let mut inner = Some(());
        assert_eq!(text_or_last(&mut inner, same, |()| Ok(None), &last), last);
    }

    #[test]
    fn osc52_sets_the_primary_selection_and_pastes_the_clipboard() {
        let mut c = Osc52Clipboard::new(Vec::new());
        assert_eq!(c.set_at(), None);
        c.set("foo").unwrap();
        assert!(c.set_at().is_some());
        c.set_primary("bar").unwrap();
        assert_eq!(c.get().as_deref(), Some("foo"));
        let out = String::from_utf8(c.into_inner()).unwrap();
        assert_eq!(out, "\x1b]52;c;Zm9v\x07\x1b]52;p;YmFy\x07");
    }
}
