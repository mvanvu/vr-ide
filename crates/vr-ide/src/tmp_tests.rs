//! Temp folders for tests whose result depends on where the folder is.
//!
//! [`short_dir`] makes its folder directly under `/tmp`, whatever `TMPDIR` says. A long `TMPDIR`
//! puts a socket made in the folder past the 108-byte `sun_path` limit (the askpass socket, the
//! ssh control socket, fake docker and D-Bus sockets), cuts or wraps a path shown in a fixed-width
//! screen, and a `TMPDIR` inside a git work tree or under a group-writable folder changes what
//! repo lookups and trust checks see. `/tmp` is short, outside any repo, and its sticky mode is
//! accepted by the trust checks.

use std::fs;
use std::os::unix::fs::PermissionsExt;

/// A new folder `/tmp/<prefix><random>`, mode 0700, removed when the handle drops.
pub(crate) fn short_dir(prefix: &str) -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in("/tmp")
        .unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    dir
}
