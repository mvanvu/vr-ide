//! Conformance suite for [`WorkspaceFs`] and [`WatchSet`] (feature `test-util`): the same
//! operations must give the same results on every place. vr-fs runs it on [`LocalFs`]
//! (`place::tests`), vr-remote on `RemoteFs` over the in-process testkit.
//!
//! The suite prepares and inspects files with `std::fs` at [`Fixture::disk`], the folder that
//! holds the place's bytes on this machine, and drives the place through [`Fixture::root`],
//! the same folder as the place names it (equal for a local place; a remote testkit may serve
//! it under another prefix). Each case works in a subfolder of its own, so cases may share a
//! fixture. A case panics with a message naming what differed.
//!
//! Use [`conformance_tests!`](crate::conformance_tests) to get one `#[test]` per case.
//!
//! [`LocalFs`]: crate::place::LocalFs

use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use vr_core::{DiskState, DocError, Document, Encoding, FsEvent, LineEnding, motion};

use crate::ops::FsOpError;
use crate::place::{SaveHow, WatchSet, WorkspaceFs};
use crate::tree::{Node, NodeKind, SymlinkTarget};

/// AC-R6: a change made by another program shows within 2 s. The bound gives a loaded test
/// host 5 times that; an event that never comes still fails.
pub const PATIENCE: Duration = Duration::from_secs(10);

/// One place under test.
pub struct Fixture<'a> {
    pub fs: &'a dyn WorkspaceFs,
    /// The workspace folder as `fs` names it; also the `root` of `children`.
    pub root: PathBuf,
    /// The same folder on this machine's disk.
    pub disk: PathBuf,
}

/// One case's subfolder, by both names.
struct Case<'a> {
    fx: &'a Fixture<'a>,
    /// As the place names it.
    at: PathBuf,
    /// On the disk.
    disk: PathBuf,
}

impl Fixture<'_> {
    fn case(&self, name: &str) -> Case<'_> {
        let disk = self.disk.join(name);
        // A case run twice on one fixture starts clean.
        let _ = fs::remove_dir_all(&disk);
        fs::create_dir_all(&disk).unwrap();
        Case {
            fx: self,
            at: self.root.join(name),
            disk,
        }
    }
}

impl Case<'_> {
    fn fs(&self) -> &dyn WorkspaceFs {
        self.fx.fs
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.at.join(rel)
    }

    fn disk(&self, rel: &str) -> PathBuf {
        self.disk.join(rel)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let p = self.disk(rel);
        if let Some(d) = p.parent() {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(p, bytes).unwrap();
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        fs::read(self.disk(rel)).unwrap_or_else(|e| panic!("reading {rel}: {e}"))
    }

    fn exists(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.disk(rel)).is_ok()
    }

    fn open(&self, rel: &str) -> Document {
        self.fs()
            .open_doc(&self.at(rel), 1 << 20, false)
            .unwrap_or_else(|e| panic!("open_doc {rel}: {e:?}"))
    }

    /// `children`, waiting while the place answers "reading…" (`WouldBlock`).
    fn list(&self, rel: &str, hidden: bool, ignored: bool) -> io::Result<Vec<Node>> {
        let dir = if rel.is_empty() {
            self.at.clone()
        } else {
            self.at(rel)
        };
        let until = Instant::now() + PATIENCE;
        loop {
            match self.fs().children(&self.fx.root, &dir, hidden, ignored) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < until => {
                    // The place sends a listing event when the answer is in; a short wait
                    // between asks is enough for a test.
                    std::thread::park_timeout(Duration::from_millis(20));
                }
                r => return r,
            }
        }
    }

    fn names(&self, rel: &str, hidden: bool, ignored: bool) -> Vec<String> {
        self.list(rel, hidden, ignored)
            .unwrap_or_else(|e| panic!("children {rel}: {e}"))
            .iter()
            .map(Node::name)
            .collect()
    }
}

fn type_at_end(doc: &mut Document, s: &str) {
    motion::doc_end(&mut doc.buffer, false);
    doc.buffer.insert_text(s);
}

fn changed_on_disk<T: std::fmt::Debug>(r: Result<T, DocError>, what: &str) {
    assert!(
        matches!(r, Err(DocError::ChangedOnDisk)),
        "{what}: expected ChangedOnDisk, got {r:?}"
    );
}

fn already_exists<T: std::fmt::Debug>(r: Result<T, FsOpError>, what: &str) {
    assert!(
        matches!(r, Err(FsOpError::AlreadyExists(_))),
        "{what}: expected AlreadyExists, got {r:?}"
    );
}

fn not_found<T: std::fmt::Debug>(r: Result<T, FsOpError>, what: &str) {
    assert!(
        matches!(r, Err(FsOpError::NotFound(_))),
        "{what}: expected NotFound, got {r:?}"
    );
}

/// Waits up to [`PATIENCE`] for an event about `path` that `want` accepts.
fn expect_event(rx: &Receiver<FsEvent>, path: &Path, want: fn(&FsEvent) -> bool) {
    let until = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(ev) if want(&ev) && event_path(&ev) == Some(path) => return,
            Ok(ev) => seen.push(ev),
            Err(_) => break,
        }
    }
    panic!("no event for {path:?} within {PATIENCE:?}; got {seen:?}");
}

fn event_path(ev: &FsEvent) -> Option<&Path> {
    match ev {
        FsEvent::Modified(p) | FsEvent::Removed(p) | FsEvent::Created(p) => Some(p),
        FsEvent::Renamed(_, to) => Some(to),
        FsEvent::Rescan(_) | FsEvent::Error(_) => None,
    }
}

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// One `#[test]` per conformance case. `$with` is a `fn(fn(&Fixture))` that builds a fresh
/// place and fixture, runs the case on it and cleans up.
#[macro_export]
macro_rules! conformance_tests {
    ($with:path) => {
        $crate::conformance_tests!(@cases $with;
            open_doc_decodes_bom_and_line_endings,
            open_doc_refuses_binary_and_missing_files,
            open_doc_keeps_non_utf8_read_only,
            read_media_gives_the_bytes_and_their_version,
            read_media_holds_to_its_limit,
            read_media_refuses_what_is_not_a_file,
            save_checked_writes_the_new_bytes,
            save_checked_keeps_the_file_mode,
            save_checked_refuses_a_change_made_elsewhere,
            overwrite_seen_replaces_only_the_version_shown,
            save_as_writes_another_file_and_moves_the_document,
            save_as_seen_refuses_a_target_changed_after_it_was_shown,
            reload_and_check_follow_the_disk,
            children_lists_folders_first_and_honours_hidden_and_ignored,
            children_shows_links_without_following_them,
            children_refuses_paths_outside_the_folder,
            is_dir_tells_folders_from_files,
            create_makes_parents_and_never_replaces,
            rename_never_replaces,
            copy_copies_files_and_trees_and_never_replaces,
            copy_keeps_a_link_a_link,
            move_to_moves_into_a_folder,
            delete_reports_each_path,
            watch_dir_reports_an_entry_made_elsewhere,
            watch_reports_a_file_changed_elsewhere,
            own_save_is_not_reported,
            watch_dirs_and_unwatch_follow_the_set,
        );
    };
    (@cases $with:path; $($case:ident),* $(,)?) => {
        $(
            #[test]
            fn $case() {
                $with($crate::conformance::$case)
            }
        )*
    };
}

pub fn open_doc_decodes_bom_and_line_endings(fx: &Fixture) {
    let c = fx.case("open_bom");
    let bytes = [BOM, b"one\r\ntwo\r\n".as_slice()].concat();
    c.write("a.txt", &bytes);
    let doc = c.open("a.txt");
    assert_eq!(doc.path.as_deref(), Some(c.at("a.txt").as_path()));
    assert_eq!(doc.encoding, Encoding::Utf8Bom);
    assert_eq!(doc.line_ending, LineEnding::CrLf);
    assert!(!doc.read_only && !doc.is_modified());
    assert_eq!(doc.disk_state, DiskState::InSync);
    assert_eq!(doc.to_bytes().unwrap(), bytes, "BOM and line breaks kept");
}

pub fn open_doc_refuses_binary_and_missing_files(fx: &Fixture) {
    let c = fx.case("open_refuse");
    c.write("bin", b"ab\0cd");
    let r = c.fs().open_doc(&c.at("bin"), 1 << 20, false);
    assert!(matches!(r, Err(DocError::Binary)), "binary: {r:?}");
    let r = c.fs().open_doc(&c.at("missing.txt"), 1 << 20, false);
    assert!(
        matches!(&r, Err(DocError::Io(e)) if e.kind() == io::ErrorKind::NotFound),
        "missing: {r:?}"
    );
}

pub fn open_doc_keeps_non_utf8_read_only(fx: &Fixture) {
    let c = fx.case("open_latin1");
    c.write("l.txt", b"caf\xE9\n");
    let mut doc = c.open("l.txt");
    assert!(doc.read_only);
    assert!(
        matches!(doc.encoding, Encoding::Other(_)),
        "{:?}",
        doc.encoding
    );
    type_at_end(&mut doc, "x");
    let r = c.fs().save_doc(&mut doc, SaveHow::Checked);
    assert!(matches!(r, Err(DocError::NotUtf8ReadOnly)), "{r:?}");
    assert_eq!(c.read("l.txt"), b"caf\xE9\n", "never rewritten");
}

/// The error kind of a refused `read_media` of `rel`.
fn media_refusal(c: &Case<'_>, rel: &str, max: u64) -> io::ErrorKind {
    match c.fs().read_media(&c.at(rel), max, false) {
        Err(DocError::Io(e)) => e.kind(),
        Err(e) => panic!("{rel}: {e:?}"),
        Ok((bytes, _)) => panic!("{rel}: {} bytes were read", bytes.len()),
    }
}

pub fn read_media_gives_the_bytes_and_their_version(fx: &Fixture) {
    let c = fx.case("media_read");
    let picture = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    c.write("a.png", picture);
    symlink("a.png", c.disk("link.png")).unwrap();
    let read = |rel: &str| c.fs().read_media(&c.at(rel), 1 << 20, false).unwrap();
    let (bytes, first) = read("a.png");
    assert_eq!(bytes, picture);
    assert_eq!(first, c.fs().seen(&c.at("a.png")).unwrap());
    let (bytes, through_link) = read("link.png");
    assert_eq!(bytes, picture);
    assert_eq!(through_link, first, "the version of the file, not the link");
    c.write("a.png", b"another picture, longer than the first");
    let (bytes, second) = read("a.png");
    assert_eq!(bytes, b"another picture, longer than the first");
    assert_ne!(second, first);

    // Looking at a file never moves the version its open document was read at.
    c.write("b.svg", b"<svg/>\n");
    let mut doc = c.open("b.svg");
    c.write("b.svg", b"<svg>elsewhere</svg>\n");
    assert_eq!(read("b.svg").0, b"<svg>elsewhere</svg>\n");
    type_at_end(&mut doc, "typed\n");
    changed_on_disk(c.fs().save_doc(&mut doc, SaveHow::Checked), "after a look");
    assert_eq!(c.read("b.svg"), b"<svg>elsewhere</svg>\n");
}

pub fn read_media_holds_to_its_limit(fx: &Fixture) {
    let c = fx.case("media_limit");
    c.write("a.png", &[7; 1000]);
    let (bytes, _) = c.fs().read_media(&c.at("a.png"), 1000, false).unwrap();
    assert_eq!(bytes, [7; 1000]);
    let too_large = io::ErrorKind::FileTooLarge;
    assert_eq!(media_refusal(&c, "a.png", 999), too_large);
    // Sparse, and so long that reading or hashing it first would take minutes.
    let huge = fs::File::create(c.disk("huge.png")).unwrap();
    huge.set_len(1 << 40).unwrap();
    let started = Instant::now();
    assert_eq!(media_refusal(&c, "huge.png", 64 << 20), too_large);
    assert!(started.elapsed() < PATIENCE, "{:?}", started.elapsed());
}

pub fn read_media_refuses_what_is_not_a_file(fx: &Fixture) {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    let c = fx.case("media_refuse");
    fs::create_dir(c.disk("folder.png")).unwrap();
    for (name, kind) in [("pipe.png", FileType::Fifo), ("sock.png", FileType::Socket)] {
        mknodat(CWD, c.disk(name), kind, Mode::from_raw_mode(0o600), 0).unwrap();
    }
    symlink("pipe.png", c.disk("to-pipe.png")).unwrap();
    let pipe = c.disk("pipe.png");
    let refusal = |name: &str| or_release(&pipe, || media_refusal(&c, name, 1 << 20));
    for name in ["pipe.png", "sock.png", "to-pipe.png"] {
        assert_eq!(refusal(name), io::ErrorKind::InvalidInput, "{name}");
    }
    let kind = refusal("folder.png");
    assert!(
        matches!(
            kind,
            io::ErrorKind::InvalidInput | io::ErrorKind::IsADirectory
        ),
        "{kind:?}"
    );
    assert_eq!(refusal("gone.png"), io::ErrorKind::NotFound);
}

/// What `call` returns. A call that waits for a writer of the FIFO `pipe` fails the case
/// after [`PATIENCE`] instead of hanging it.
fn or_release<T: Send>(pipe: &Path, call: impl FnOnce() -> T + Send) -> T {
    use std::os::unix::fs::OpenOptionsExt;
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        s.spawn(move || {
            let _ = tx.send(call());
        });
        rx.recv_timeout(PATIENCE).unwrap_or_else(|e| {
            // The scope joins the thread before the panic leaves it, so the wait must end first.
            let _ = fs::OpenOptions::new()
                .write(true)
                .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
                .open(pipe);
            panic!("the call gave no answer: {e}");
        })
    })
}

pub fn save_checked_writes_the_new_bytes(fx: &Fixture) {
    let c = fx.case("save_checked");
    c.write("a.txt", &[BOM, b"one\r\ntwo\r\n".as_slice()].concat());
    let mut doc = c.open("a.txt");
    type_at_end(&mut doc, "three\r\n");
    c.fs().save_doc(&mut doc, SaveHow::Checked).unwrap();
    assert_eq!(
        c.read("a.txt"),
        [BOM, b"one\r\ntwo\r\nthree\r\n".as_slice()].concat()
    );
    assert!(!doc.is_modified());
    assert_eq!(c.fs().check_doc(&mut doc), DiskState::InSync);
    // No temp file is left beside it.
    assert_eq!(c.names("", true, true), ["a.txt"]);
}

pub fn save_checked_keeps_the_file_mode(fx: &Fixture) {
    let c = fx.case("save_mode");
    c.write("run.sh", b"echo 1\n");
    fs::set_permissions(c.disk("run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
    let mut doc = c.open("run.sh");
    type_at_end(&mut doc, "echo 2\n");
    c.fs().save_doc(&mut doc, SaveHow::Checked).unwrap();
    let mode = fs::metadata(c.disk("run.sh")).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o750);
    assert_eq!(c.read("run.sh"), b"echo 1\necho 2\n");
}

pub fn save_checked_refuses_a_change_made_elsewhere(fx: &Fixture) {
    let c = fx.case("save_conflict");
    c.write("a.txt", b"mine\n");
    let mut doc = c.open("a.txt");
    c.write("a.txt", b"theirs, longer\n");
    type_at_end(&mut doc, "typed\n");
    changed_on_disk(c.fs().save_doc(&mut doc, SaveHow::Checked), "save");
    assert_eq!(c.read("a.txt"), b"theirs, longer\n", "no silent overwrite");
    assert_eq!(doc.disk_state, DiskState::ChangedOnDisk);
    assert!(doc.is_modified());
}

pub fn overwrite_seen_replaces_only_the_version_shown(fx: &Fixture) {
    let c = fx.case("overwrite_seen");
    c.write("a.txt", b"v1\n");
    let mut doc = c.open("a.txt");
    type_at_end(&mut doc, "mine\n");
    c.write("a.txt", b"v2 from elsewhere\n");
    let shown = c.fs().seen(&c.at("a.txt")).unwrap();
    c.fs()
        .save_doc(&mut doc, SaveHow::OverwriteSeen(&shown))
        .unwrap();
    assert_eq!(c.read("a.txt"), b"v1\nmine\n");
    // A still newer version asks again.
    c.write("a.txt", b"v3 from elsewhere again\n");
    type_at_end(&mut doc, "more\n");
    changed_on_disk(
        c.fs().save_doc(&mut doc, SaveHow::OverwriteSeen(&shown)),
        "stale seen",
    );
    assert_eq!(c.read("a.txt"), b"v3 from elsewhere again\n");
}

pub fn save_as_writes_another_file_and_moves_the_document(fx: &Fixture) {
    let c = fx.case("save_as");
    c.write("a.txt", b"text\n");
    let mut doc = c.open("a.txt");
    type_at_end(&mut doc, "more\n");
    c.fs()
        .save_doc(&mut doc, SaveHow::As(&c.at("b.txt")))
        .unwrap();
    assert_eq!(c.read("b.txt"), b"text\nmore\n");
    assert_eq!(c.read("a.txt"), b"text\n");
    assert_eq!(doc.path.as_deref(), Some(c.at("b.txt").as_path()));
    assert!(!doc.is_modified());
}

pub fn save_as_seen_refuses_a_target_changed_after_it_was_shown(fx: &Fixture) {
    let c = fx.case("save_as_seen");
    c.write("a.txt", b"text\n");
    c.write("b.txt", b"old\n");
    let mut doc = c.open("a.txt");
    let shown = c.fs().seen(&c.at("b.txt")).unwrap();
    c.write("b.txt", b"newer, longer\n");
    changed_on_disk(
        c.fs()
            .save_doc(&mut doc, SaveHow::AsSeen(&c.at("b.txt"), &shown)),
        "changed target",
    );
    assert_eq!(c.read("b.txt"), b"newer, longer\n");
    assert_eq!(doc.path.as_deref(), Some(c.at("a.txt").as_path()));
    // An absent file is a version too: one created after it was shown is not replaced.
    let absent = c.fs().seen(&c.at("c.txt")).unwrap();
    c.write("c.txt", b"created meanwhile\n");
    changed_on_disk(
        c.fs()
            .save_doc(&mut doc, SaveHow::AsSeen(&c.at("c.txt"), &absent)),
        "created target",
    );
    assert_eq!(c.read("c.txt"), b"created meanwhile\n");
    // The version shown now is replaced.
    let fresh = c.fs().seen(&c.at("b.txt")).unwrap();
    c.fs()
        .save_doc(&mut doc, SaveHow::AsSeen(&c.at("b.txt"), &fresh))
        .unwrap();
    assert_eq!(c.read("b.txt"), b"text\n");
    assert_eq!(doc.path.as_deref(), Some(c.at("b.txt").as_path()));
}

pub fn reload_and_check_follow_the_disk(fx: &Fixture) {
    let c = fx.case("reload");
    c.write("a.txt", b"one\n");
    let mut doc = c.open("a.txt");
    assert_eq!(c.fs().check_doc(&mut doc), DiskState::InSync);
    c.write("a.txt", b"two, longer\n");
    assert_eq!(c.fs().check_doc(&mut doc), DiskState::ChangedOnDisk);
    c.fs().reload_doc(&mut doc).unwrap();
    assert_eq!(doc.buffer.text().to_string(), "two, longer\n");
    assert!(!doc.is_modified());
    assert_eq!(doc.disk_state, DiskState::InSync);
    assert_eq!(c.fs().check_doc(&mut doc), DiskState::InSync);
    fs::remove_file(c.disk("a.txt")).unwrap();
    assert_eq!(c.fs().check_doc(&mut doc), DiskState::DeletedOnDisk);
}

pub fn children_lists_folders_first_and_honours_hidden_and_ignored(fx: &Fixture) {
    let c = fx.case("children");
    for f in [
        "b.txt",
        "A.txt",
        ".hidden",
        "build.log",
        "dir/inner.txt",
        ".git/HEAD",
    ] {
        c.write(f, b"x");
    }
    c.write(".gitignore", b"*.log\n");
    assert_eq!(c.names("", false, false), ["dir", "A.txt", "b.txt"]);
    assert_eq!(
        c.names("", true, false),
        ["dir", ".gitignore", ".hidden", "A.txt", "b.txt"]
    );
    let all = c.list("", true, true).unwrap();
    let names: Vec<String> = all.iter().map(Node::name).collect();
    assert_eq!(
        names,
        [
            "dir",
            ".gitignore",
            ".hidden",
            "A.txt",
            "b.txt",
            "build.log"
        ],
        ".git is never listed"
    );
    for n in &all {
        assert_eq!(n.path, c.at(&n.name()), "paths in the place's names");
        assert_eq!(n.depth, 1, "{}: depth below the workspace folder", n.name());
        assert_eq!(n.ignored, n.name() == "build.log", "{}", n.name());
        let want = if n.name() == "dir" {
            NodeKind::Dir
        } else {
            NodeKind::File
        };
        assert_eq!(n.kind, want, "{}", n.name());
    }
    assert_eq!(c.names("dir", false, false), ["inner.txt"]);
    assert_eq!(c.list("dir", false, false).unwrap()[0].depth, 2);
}

pub fn children_shows_links_without_following_them(fx: &Fixture) {
    let c = fx.case("children_links");
    c.write("d/f.txt", b"x");
    symlink("d", c.disk("to_dir")).unwrap();
    symlink("d/f.txt", c.disk("to_file")).unwrap();
    symlink("nowhere", c.disk("broken")).unwrap();
    symlink(".", c.disk("d/self")).unwrap();
    let kinds: Vec<(String, NodeKind)> = c
        .list("", false, false)
        .unwrap()
        .iter()
        .map(|n| (n.name(), n.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("d".to_string(), NodeKind::Dir),
            ("to_dir".to_string(), NodeKind::Symlink(SymlinkTarget::Dir)),
            (
                "broken".to_string(),
                NodeKind::Symlink(SymlinkTarget::Broken)
            ),
            (
                "to_file".to_string(),
                NodeKind::Symlink(SymlinkTarget::File)
            ),
        ]
    );
    let inner = c.list("d", false, false).unwrap();
    let self_link = inner.iter().find(|n| n.name() == "self").unwrap();
    assert_eq!(self_link.kind, NodeKind::Symlink(SymlinkTarget::Loop));
}

pub fn children_refuses_paths_outside_the_folder(fx: &Fixture) {
    let c = fx.case("children_outside");
    c.write("a.txt", b"x");
    let through_parent = c.at("../children_outside");
    let r = c.fs().children(&fx.root, &through_parent, true, true);
    assert!(r.is_err(), "`..`: {r:?}");
    let r = c.fs().children(&c.at, &fx.root, true, true);
    assert!(r.is_err(), "above the folder: {r:?}");
    let r = c.list("missing", true, true);
    assert!(
        matches!(&r, Err(e) if e.kind() == io::ErrorKind::NotFound),
        "missing folder: {r:?}"
    );
}

pub fn is_dir_tells_folders_from_files(fx: &Fixture) {
    let c = fx.case("is_dir");
    c.write("d/f.txt", b"x");
    assert!(c.fs().is_dir(&c.at("d")));
    assert!(!c.fs().is_dir(&c.at("d/f.txt")));
    assert!(!c.fs().is_dir(&c.at("missing")));
}

pub fn create_makes_parents_and_never_replaces(fx: &Fixture) {
    let c = fx.case("create");
    c.fs().create_file(&c.at("a/b/new.rs")).unwrap();
    assert_eq!(c.read("a/b/new.rs"), b"");
    c.write("a/b/new.rs", b"kept\n");
    already_exists(c.fs().create_file(&c.at("a/b/new.rs")), "file again");
    assert_eq!(c.read("a/b/new.rs"), b"kept\n");
    c.fs().create_dir(&c.at("x/y")).unwrap();
    assert!(c.disk("x/y").is_dir());
    already_exists(c.fs().create_dir(&c.at("x/y")), "dir again");
    already_exists(c.fs().create_file(&c.at("x/y")), "file onto a dir");
}

pub fn rename_never_replaces(fx: &Fixture) {
    let c = fx.case("rename");
    c.write("f.txt", b"f\n");
    c.write("g.txt", b"g\n");
    c.write("d/inner.txt", b"i\n");
    c.fs().rename(&c.at("f.txt"), &c.at("h.txt")).unwrap();
    assert!(!c.exists("f.txt"));
    assert_eq!(c.read("h.txt"), b"f\n");
    already_exists(c.fs().rename(&c.at("h.txt"), &c.at("g.txt")), "onto a file");
    assert_eq!(
        (c.read("h.txt"), c.read("g.txt")),
        (b"f\n".to_vec(), b"g\n".to_vec())
    );
    c.fs().rename(&c.at("d"), &c.at("e")).unwrap();
    assert_eq!(c.read("e/inner.txt"), b"i\n");
    c.fs().rename(&c.at("g.txt"), &c.at("g.txt")).unwrap();
    assert_eq!(
        c.read("g.txt"),
        b"g\n",
        "a rename onto itself changes nothing"
    );
    not_found(c.fs().rename(&c.at("gone"), &c.at("x")), "missing source");
}

pub fn copy_copies_files_and_trees_and_never_replaces(fx: &Fixture) {
    let c = fx.case("copy");
    c.write("f.txt", b"f\n");
    c.write("d/sub/inner.txt", b"i\n");
    c.fs().copy(&c.at("f.txt"), &c.at("f2.txt")).unwrap();
    assert_eq!(c.read("f2.txt"), b"f\n");
    assert_eq!(c.read("f.txt"), b"f\n");
    c.fs().copy(&c.at("d"), &c.at("d2")).unwrap();
    assert_eq!(c.read("d2/sub/inner.txt"), b"i\n");
    already_exists(c.fs().copy(&c.at("f.txt"), &c.at("f2.txt")), "onto a file");
    already_exists(c.fs().copy(&c.at("d"), &c.at("d2")), "onto a dir");
    let r = c.fs().copy(&c.at("d"), &c.at("d/sub/d"));
    assert!(matches!(r, Err(FsOpError::IntoItself { .. })), "{r:?}");
    not_found(c.fs().copy(&c.at("gone"), &c.at("x")), "missing source");
}

pub fn copy_keeps_a_link_a_link(fx: &Fixture) {
    let c = fx.case("copy_link");
    c.write("target.txt", b"t\n");
    symlink("target.txt", c.disk("link")).unwrap();
    c.fs().copy(&c.at("link"), &c.at("link2")).unwrap();
    let meta = fs::symlink_metadata(c.disk("link2")).unwrap();
    assert!(
        meta.file_type().is_symlink(),
        "the copy is a link: {meta:?}"
    );
    assert_eq!(
        fs::read_link(c.disk("link2")).unwrap(),
        Path::new("target.txt")
    );
}

pub fn move_to_moves_into_a_folder(fx: &Fixture) {
    let c = fx.case("move_to");
    c.write("f.txt", b"f\n");
    c.write("g.txt", b"g\n");
    c.write("dest/g.txt", b"other g\n");
    let to = c.fs().move_to(&c.at("f.txt"), &c.at("dest")).unwrap();
    assert_eq!(to, c.at("dest/f.txt"));
    assert!(!c.exists("f.txt"));
    assert_eq!(c.read("dest/f.txt"), b"f\n");
    already_exists(c.fs().move_to(&c.at("g.txt"), &c.at("dest")), "name taken");
    assert_eq!(c.read("dest/g.txt"), b"other g\n");
    not_found(
        c.fs().move_to(&c.at("g.txt"), &c.at("nowhere")),
        "missing folder",
    );
    c.write("tree/sub/inner.txt", b"i\n");
    let to = c.fs().move_to(&c.at("tree"), &c.at("dest")).unwrap();
    assert_eq!(to, c.at("dest/tree"));
    assert!(!c.exists("tree"));
    assert_eq!(c.read("dest/tree/sub/inner.txt"), b"i\n");
    assert_eq!(c.read("g.txt"), b"g\n");
}

pub fn delete_reports_each_path(fx: &Fixture) {
    let c = fx.case("delete");
    c.write("f.txt", b"f\n");
    c.write("d/inner.txt", b"i\n");
    c.write("keep.txt", b"k\n");
    let asked = [c.at("f.txt"), c.at("gone.txt"), c.at("d")];
    let results = c.fs().delete(&asked);
    let paths: Vec<&PathBuf> = results.iter().map(|(p, _)| p).collect();
    assert_eq!(
        paths,
        asked.iter().collect::<Vec<_>>(),
        "one result per path, in order"
    );
    assert!(results[0].1.is_ok(), "{:?}", results[0]);
    assert!(results[1].1.is_err(), "{:?}", results[1]);
    assert!(results[2].1.is_ok(), "{:?}", results[2]);
    assert!(!c.exists("f.txt") && !c.exists("d"));
    assert_eq!(c.read("keep.txt"), b"k\n");
}

fn watcher(c: &Case) -> (Box<dyn WatchSet>, Receiver<FsEvent>) {
    let (tx, rx) = mpsc::channel();
    let w = c.fs().watcher(tx).unwrap();
    (w, rx)
}

pub fn watch_dir_reports_an_entry_made_elsewhere(fx: &Fixture) {
    let c = fx.case("watch_dir");
    let (mut w, rx) = watcher(&c);
    w.watch_dir(&c.at).unwrap();
    c.write("new.txt", b"x");
    expect_event(&rx, &c.at("new.txt"), |e| {
        matches!(e, FsEvent::Created(_) | FsEvent::Modified(_))
    });
    w.unwatch_dir(&c.at);
}

pub fn watch_reports_a_file_changed_elsewhere(fx: &Fixture) {
    let c = fx.case("watch_file");
    c.write("a.txt", b"one\n");
    let (mut w, rx) = watcher(&c);
    w.watch(&c.at("a.txt")).unwrap();
    c.write("a.txt", b"two, longer\n");
    expect_event(&rx, &c.at("a.txt"), |e| matches!(e, FsEvent::Modified(_)));
    fs::remove_file(c.disk("a.txt")).unwrap();
    expect_event(&rx, &c.at("a.txt"), |e| matches!(e, FsEvent::Removed(_)));
    w.unwatch(&c.at("a.txt"));
}

pub fn own_save_is_not_reported(fx: &Fixture) {
    let c = fx.case("watch_own");
    c.write("a.txt", b"one\n");
    let (mut w, rx) = watcher(&c);
    w.watch(&c.at("a.txt")).unwrap();
    let mut doc = c.open("a.txt");
    doc.set_own_writes(w.own_writes());
    type_at_end(&mut doc, "two\n");
    c.fs().save_doc(&mut doc, SaveHow::Checked).unwrap();
    // Several debounce periods: an echo of our own save would have arrived by then.
    let quiet = rx.recv_timeout(vr_core::DEBOUNCE * 4);
    assert!(quiet.is_err(), "own save reported back: {quiet:?}");
    // Someone else's write still is.
    c.write("a.txt", b"theirs, longer\n");
    expect_event(&rx, &c.at("a.txt"), |e| matches!(e, FsEvent::Modified(_)));
}

/// How long a stopped watch is given to stay silent. Events already on their way when the
/// watch stopped are drained for the same time first.
const QUIET: Duration = Duration::from_millis(500);

/// Panics when an event about a path under `dir` arrives within [`QUIET`].
fn expect_quiet(rx: &Receiver<FsEvent>, dir: &Path) {
    let until = Instant::now() + QUIET;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(ev) if event_path(&ev).is_some_and(|p| p.starts_with(dir)) => {
                panic!("event after the watch stopped: {ev:?}")
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

fn drain(rx: &Receiver<FsEvent>) {
    let until = Instant::now() + QUIET;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if rx.recv_timeout(left).is_err() {
            return;
        }
    }
}

pub fn watch_dirs_and_unwatch_follow_the_set(fx: &Fixture) {
    let c = fx.case("watch_dirs");
    c.write("one/keep", b"");
    c.write("two/keep", b"");
    c.write("f.txt", b"one\n");
    let (mut w, rx) = watcher(&c);
    let dirs = [c.at("one"), c.at("two")];
    let failed = w.watch_dirs(&dirs);
    assert!(failed.is_empty(), "{failed:?}");
    c.write("one/a.txt", b"x");
    expect_event(&rx, &c.at("one/a.txt"), |e| {
        matches!(e, FsEvent::Created(_) | FsEvent::Modified(_))
    });
    c.write("two/b.txt", b"x");
    expect_event(&rx, &c.at("two/b.txt"), |e| {
        matches!(e, FsEvent::Created(_) | FsEvent::Modified(_))
    });
    w.unwatch_dirs(&dirs);
    drain(&rx);
    c.write("one/later.txt", b"x");
    c.write("two/later.txt", b"x");
    expect_quiet(&rx, &c.at);

    // `unwatch` stops a file watch.
    w.watch(&c.at("f.txt")).unwrap();
    c.write("f.txt", b"two, longer\n");
    expect_event(&rx, &c.at("f.txt"), |e| matches!(e, FsEvent::Modified(_)));
    w.unwatch(&c.at("f.txt"));
    drain(&rx);
    c.write("f.txt", b"three, longer still\n");
    expect_quiet(&rx, &c.at);
}
