//! Which machine a path belongs to (SEC-S1).
//!
//! One window holds folders of this machine and of SSH servers side by side, and the same
//! path can name a file on each. A path that crosses from one place to another is a write to
//! the wrong machine, so a path that is not proven local is an [`At`]: a place and a path,
//! with no way to read it as a [`Path`]. A [`LocalPath`] is made only by [`At::local`], and the
//! local disk functions take it; a server path reaches its own file system only through
//! [`At::on`], which vr-fs's `PlaceFs` calls with its own place.
//!
//! What the compiler refuses. The error codes are documentation: stable rustdoc does not
//! check them, so a snippet that fails for another reason (a typo) would still pass. Each
//! snippet was proven to fail for its own reason by adding back the impl it lacks (S1 notes,
//! mutation (a)); redo that when a snippet changes.
//!
//! An `&At` is not a `&Path`:
//! ```compile_fail,E0308
//! use std::path::Path;
//! use vr_core::place::{At, PlaceId};
//! fn read(_: &Path) {}
//! let at = At::new(PlaceId::LOCAL, "/etc/hosts");
//! read(&at);
//! ```
//! ```compile_fail,E0599
//! use std::path::Path;
//! use vr_core::place::{At, PlaceId};
//! let at = At::new(PlaceId::LOCAL, "/etc/hosts");
//! let p: &Path = at.as_ref();
//! ```
//! ```compile_fail,E0277
//! use std::path::PathBuf;
//! use vr_core::place::{At, PlaceId};
//! let at = At::new(PlaceId::LOCAL, "/etc/hosts");
//! let p: PathBuf = at.into();
//! ```
//!
//! A `LocalPath` is not made from a path outside this module:
//! ```compile_fail,E0603
//! use std::path::PathBuf;
//! use vr_core::place::LocalPath;
//! let lp = LocalPath(PathBuf::from("/etc/hosts"));
//! ```
//! ```compile_fail,E0277
//! use std::path::PathBuf;
//! use vr_core::place::LocalPath;
//! let lp: LocalPath = PathBuf::from("/etc/hosts").into();
//! ```
//!
//! The typed local `Document` I/O does not take a `&Path`:
//! ```compile_fail,E0308
//! use std::path::Path;
//! use vr_core::Document;
//! let _ = Document::open_local(Path::new("/etc/hosts"), 1 << 20);
//! ```
//!
//! What it allows (the same calls through `At::local`):
//! ```
//! use std::path::Path;
//! use vr_core::Document;
//! use vr_core::place::{At, PlaceId};
//! fn read(_: &Path) {}
//! let at = At::new(PlaceId::LOCAL, "/no/such/file");
//! let lp = at.local().unwrap();
//! read(lp.as_ref());
//! assert!(Document::open_local(&lp, 1 << 20).is_err());
//! assert!(At::new(PlaceId(1), "/no/such/file").local().is_none());
//! ```

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

/// A machine whose files a window shows: [`PlaceId::LOCAL`] is this one, every other id an
/// SSH workspace (ids come from a counter and are never reused while vr-ide runs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlaceId(pub u32);

impl PlaceId {
    pub const LOCAL: PlaceId = PlaceId(0);

    pub fn is_local(self) -> bool {
        self == PlaceId::LOCAL
    }
}

/// A path on a place. Deliberately not `AsRef<Path>`, `Deref` or `Into<PathBuf>`: the path
/// is reached through [`At::local`] (this machine) or [`At::on`] (its own place's file system).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct At {
    place: PlaceId,
    path: PathBuf,
}

impl At {
    pub fn new(place: PlaceId, path: impl Into<PathBuf>) -> At {
        At {
            place,
            path: path.into(),
        }
    }

    pub fn place(&self) -> PlaceId {
        self.place
    }

    pub fn is_local(&self) -> bool {
        self.place.is_local()
    }

    /// The path as a local disk path, when it is on this machine; `None` for a server path.
    pub fn local(&self) -> Option<LocalPath> {
        self.place.is_local().then(|| LocalPath(self.path.clone()))
    }

    /// The path when it is on `place`. Only a place's own file system calls it, with its own
    /// id (vr-fs `PlaceFs`). In vr-ide each call is a reviewed exception that hands the path
    /// back to that same place only (its server shell start, its own git's lookups, its own
    /// section's tree), marked `own-place` and counted by vr-ide's place audit
    /// (`place_audit_tests.rs`); a path of another place gives `None`. Everything else goes
    /// through [`At::local`] or that file system.
    #[doc(hidden)]
    pub fn on(&self, place: PlaceId) -> Option<&Path> {
        (self.place == place).then_some(self.path.as_path())
    }

    /// `rel` below this path, on the same place.
    pub fn join(&self, rel: impl AsRef<Path>) -> At {
        At::new(self.place, self.path.join(rel))
    }

    /// The folder holding this path, on the same place.
    pub fn parent(&self) -> Option<At> {
        self.path.parent().map(|p| At::new(self.place, p))
    }

    pub fn file_name(&self) -> Option<&OsStr> {
        self.path.file_name()
    }

    /// Same place, and `base` is this path or one of its folders.
    pub fn starts_with(&self, base: &At) -> bool {
        self.place == base.place && self.path.starts_with(&base.path)
    }

    /// The path for the screen: control and bidi-override characters escaped, so a server's
    /// file name cannot move the cursor or reorder what is drawn around it.
    pub fn display(&self) -> String {
        sanitize(&self.path.to_string_lossy())
    }
}

impl fmt::Debug for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "At({}, {:?})", self.place.0, self.path)
    }
}

/// A path on this machine's disk. Made only by [`At::local`] (the constructor is private to
/// this module), so a function that takes it cannot be handed a server path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalPath(PathBuf);

impl LocalPath {
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// `rel` below this path; still on this machine.
    pub fn join(&self, rel: impl AsRef<Path>) -> LocalPath {
        LocalPath(self.0.join(rel))
    }

    pub fn to_at(&self) -> At {
        At::new(PlaceId::LOCAL, self.0.clone())
    }
}

impl AsRef<Path> for LocalPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() || is_bidi_control(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_path_only_for_the_local_place() {
        let at = At::new(PlaceId::LOCAL, "/w/a.txt");
        assert_eq!(at.local().unwrap().as_path(), Path::new("/w/a.txt"));
        assert_eq!(at.local().unwrap().to_at(), at);
        assert!(At::new(PlaceId(2), "/w/a.txt").local().is_none());
    }

    #[test]
    fn on_answers_only_for_its_own_place() {
        let at = At::new(PlaceId(3), "/srv/x");
        assert_eq!(at.on(PlaceId(3)), Some(Path::new("/srv/x")));
        assert_eq!(at.on(PlaceId(4)), None);
        assert_eq!(at.on(PlaceId::LOCAL), None);
    }

    #[test]
    fn same_path_on_two_places_differs() {
        let a = At::new(PlaceId::LOCAL, "/w");
        let b = At::new(PlaceId(1), "/w");
        assert_ne!(a, b);
        assert!(!b.join("x").starts_with(&a));
        assert!(b.join("x").starts_with(&b));
        assert_eq!(b.join("x").parent(), Some(b.clone()));
        assert_eq!(b.join("x").file_name(), Some(OsStr::new("x")));
    }

    #[test]
    fn display_escapes_control_and_bidi_characters() {
        let at = At::new(PlaceId(1), "/srv/a\u{1b}[2Jb\u{202E}c\nd");
        let shown = at.display();
        assert_eq!(shown, "/srv/a\\u{1b}[2Jb\\u{202e}c\\u{a}d");
        assert!(!shown.chars().any(|c| c.is_control() || is_bidi_control(c)));
        assert_eq!(At::new(PlaceId(1), "/srv/tệp.rs").display(), "/srv/tệp.rs");
    }
}
