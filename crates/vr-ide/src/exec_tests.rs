//! Writing a test executable that can be started at once, even while other test threads fork.
#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The `cp` to run: an absolute path, because a test may replace this process's `PATH`.
fn cp() -> &'static str {
    ["/usr/bin/cp", "/bin/cp"]
        .into_iter()
        .find(|p| Path::new(p).exists())
        .unwrap_or("cp")
}

/// Create `path` as an executable (mode 0755) holding `text`, without this process ever opening
/// it for writing.
///
/// Test threads fork programs all the time. A child forked while this process holds a file open
/// for writing keeps a copy of that descriptor until its own exec, and the kernel refuses to exec
/// a file that is open for writing anywhere (ETXTBSY). Close-on-exec cannot close that window and
/// a rename keeps the same inode, so the text goes to a sibling file and a `cp` child process
/// writes the executable: its write descriptor lives only in that child, which has exited when
/// this returns.
pub fn write_executable(path: &Path, text: &str) {
    let mut src = path.as_os_str().to_owned();
    src.push(".src");
    let src = PathBuf::from(src);
    std::fs::write(&src, text).unwrap();
    let status = Command::new(cp())
        .arg("--")
        .arg(&src)
        .arg(path)
        .stdin(Stdio::null())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "cp {} {}: {status}",
        src.display(),
        path.display()
    );
    std::fs::remove_file(&src).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
