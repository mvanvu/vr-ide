//! Tests of the embedded team copy (plan §2, SEC-T1–T7, SEC-T16, AC-T4, AC-T5).

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use super::*;

/// Test seams: a fake effective uid, a write stopped as a killed process would stop it, and a
/// hook between the write and the rename of the temp dir.
pub(crate) mod seam {
    use std::cell::{Cell, RefCell};

    type Hook = Box<dyn FnOnce()>;

    thread_local! {
        static EUID: Cell<Option<u32>> = const { Cell::new(None) };
        static CRASH_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
        static CRASHED: Cell<bool> = const { Cell::new(false) };
        static FAIL_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
        static LOCK_WAIT: Cell<Option<std::time::Duration>> = const { Cell::new(None) };
        static SCAN_DEADLINE: Cell<Option<std::time::Duration>> = const { Cell::new(None) };
        static BEFORE_RENAME: RefCell<Option<Hook>> = RefCell::new(None);
    }

    pub fn euid() -> Option<u32> {
        EUID.with(|c| c.get())
    }
    pub fn set_euid(uid: Option<u32>) {
        EUID.with(|c| c.set(uid));
    }
    pub fn crash_after(files: Option<usize>) {
        CRASH_AFTER.with(|c| c.set(files));
        CRASHED.with(|c| c.set(false));
    }
    pub fn crashed() -> bool {
        CRASHED.with(|c| c.get())
    }
    pub fn lock_wait() -> Option<std::time::Duration> {
        LOCK_WAIT.with(|c| c.get())
    }
    pub fn set_lock_wait(w: Option<std::time::Duration>) {
        LOCK_WAIT.with(|c| c.set(w));
    }
    pub fn scan_deadline() -> Option<std::time::Duration> {
        SCAN_DEADLINE.with(|c| c.get())
    }
    pub fn set_scan_deadline(d: Option<std::time::Duration>) {
        SCAN_DEADLINE.with(|c| c.set(d));
    }
    pub fn fail_after(files: Option<usize>) {
        FAIL_AFTER.with(|c| c.set(files));
    }
    pub fn count_file(written: usize) -> std::io::Result<()> {
        if FAIL_AFTER.with(|c| c.get()) == Some(written) {
            return Err(std::io::Error::other("disk full seam"));
        }
        if CRASH_AFTER.with(|c| c.get()) == Some(written) {
            CRASHED.with(|c| c.set(true));
            return Err(std::io::Error::other("crash seam"));
        }
        Ok(())
    }
    pub fn on_before_rename(f: impl FnOnce() + 'static) {
        BEFORE_RENAME.with(|b| *b.borrow_mut() = Some(Box::new(f)));
    }
    pub fn before_rename() {
        if let Some(f) = BEFORE_RENAME.with(|b| b.borrow_mut().take()) {
            f();
        }
    }
}

static SMALL: &[Entry] = &[
    ("README.md", 0o400, b"team\n"),
    ("agents/qc.md", 0o400, b"qc\n"),
    ("hooks/hooks.json", 0o400, b"{}\n"),
    ("skills/p/references/run.sh", 0o500, b"#!/bin/sh\necho ok\n"),
];
const SMALL_NAME: &str = "00000000000000aa";

fn state() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn team_dir(state: &Path) -> PathBuf {
    state.join(TEAM_DIR)
}

fn names(dir: &Path) -> Vec<String> {
    // The team lock file is not a copy; the lock tests check it on their own.
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n != LOCK_NAME)
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Makes every dir and file below `p` (and `p`) writable by the owner, for tampering.
fn unlock(p: &Path) {
    let meta = std::fs::symlink_metadata(p).unwrap();
    if meta.file_type().is_symlink() {
        return;
    }
    let mode = meta.mode() & 0o7777;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode | 0o200)).unwrap();
    if meta.is_dir() {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            unlock(&e.path());
        }
    }
}

/// (relative path, mode) of every entry below `root`, dirs included.
fn modes(root: &Path) -> BTreeMap<String, u32> {
    fn go(root: &Path, dir: &Path, out: &mut BTreeMap<String, u32>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            let rel = e
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            out.insert(rel, m.mode() & 0o7777);
            if m.is_dir() {
                go(root, &e.path(), out);
            }
        }
    }
    let mut out = BTreeMap::new();
    go(root, root, &mut out);
    out
}

fn verifies(state: &Path, content: &[Entry], name: &str) -> bool {
    let team = rustix::fs::open(team_dir(state), dir_flags(), Mode::empty()).unwrap();
    matches!(
        existing(team.as_fd(), &team_dir(state), name, &Node::of(content)),
        Ok(Verdict::Good)
    )
}

fn bad_dirs(state: &Path) -> Vec<String> {
    names(&team_dir(state))
        .into_iter()
        .filter(|n| n.contains(".bad-"))
        .collect()
}

fn tmp_dirs(state: &Path) -> Vec<String> {
    names(&team_dir(state))
        .into_iter()
        .filter(|n| n.starts_with(".tmp-"))
        .collect()
}

fn marker_dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("marker"), b"untouched").unwrap();
    d
}

fn assert_marker(d: &tempfile::TempDir) {
    assert_eq!(names(d.path()), vec!["marker".to_string()]);
    assert_eq!(
        std::fs::read(d.path().join("marker")).unwrap(),
        b"untouched"
    );
}

// ---------------------------------------------------------------------------------------------
// Content and hash (build.rs, SEC-T3, SEC-T6)

#[test]
fn team_content_hash_matches_the_manifest_of_the_embedded_table() {
    assert!(!content().is_empty());
    assert_eq!(hash(), manifest::hash(content().iter().copied()));
    assert_eq!(hash_name().len(), 16);
    assert!(is_hex16(&hash_name()));
    let mut sorted: Vec<&str> = content().iter().map(|e| e.0).collect();
    sorted.sort();
    assert_eq!(sorted, content().iter().map(|e| e.0).collect::<Vec<_>>());
}

#[test]
fn team_content_equals_the_tree_with_git_modes() {
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/team/vr-team");
    let git = manifest::git_index(&tree)
        .unwrap()
        .expect("the repo tracks the team tree");
    let walked = manifest::walk(&tree, Some(&git)).unwrap();
    let embedded: Vec<(String, u32, Vec<u8>)> = content()
        .iter()
        .map(|(p, m, b)| (p.to_string(), *m, b.to_vec()))
        .collect();
    let on_disk: Vec<(String, u32, Vec<u8>)> = walked
        .files
        .into_iter()
        .map(|w| (w.path, w.mode, w.bytes))
        .collect();
    assert_eq!(embedded, on_disk);
    // Exactly the tracked set, with the exec set from git's 100755 entries.
    assert_eq!(content().len(), git.tracked.len());
    for (path, exec) in &git.tracked {
        let mode = content().iter().find(|e| e.0 == path).unwrap().1;
        assert_eq!(mode, if *exec { 0o500 } else { 0o400 }, "{path}");
    }
    let mode_of = |p: &str| content().iter().find(|e| e.0.ends_with(p)).map(|e| e.1);
    assert_eq!(mode_of("references/run-heavy.sh"), Some(0o500));
    assert_eq!(mode_of("references/rule-checks.sh"), Some(0o500));
    assert_eq!(mode_of("hooks/hooks.json"), Some(0o400));
    // The build re-runs on the index (an exec-bit change touches only the index).
    let index = manifest::git_index_file(&tree).unwrap();
    assert!(index.is_file(), "{}", index.display());
}

#[test]
fn team_hash_changes_with_one_byte_or_one_mode() {
    let base = manifest::hash(SMALL.iter().copied());
    let mut byte: Vec<(&str, u32, Vec<u8>)> =
        SMALL.iter().map(|(p, m, b)| (*p, *m, b.to_vec())).collect();
    byte[1].2[0] ^= 1;
    let changed = manifest::hash(byte.iter().map(|(p, m, b)| (*p, *m, &b[..])));
    assert_ne!(base, changed);
    let mut mode: Vec<Entry> = SMALL.to_vec();
    mode[0].1 = 0o500;
    assert_ne!(base, manifest::hash(mode.iter().copied()));
    let mut renamed: Vec<Entry> = SMALL.to_vec();
    renamed[0].0 = "README.mdx";
    assert_ne!(base, manifest::hash(renamed.iter().copied()));
    // Order of the input does not matter: the manifest is sorted.
    let mut rev: Vec<Entry> = SMALL.to_vec();
    rev.reverse();
    assert_eq!(base, manifest::hash(rev.iter().copied()));
}

fn index(tracked: &[(&str, bool)], ignored: &[&str]) -> manifest::GitIndex {
    manifest::GitIndex {
        tracked: tracked.iter().map(|(p, e)| (p.to_string(), *e)).collect(),
        ignored: ignored.iter().map(|p| p.to_string()).collect(),
    }
}

fn seeded_tree() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("vr-team");
    std::fs::create_dir_all(root.join("hooks")).unwrap();
    std::fs::write(root.join("hooks/g.py"), b"x").unwrap();
    std::fs::write(root.join("run.sh"), b"y").unwrap();
    std::fs::set_permissions(root.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    (d, root)
}

fn walked_modes(w: &manifest::Walk) -> Vec<(&str, u32)> {
    w.files.iter().map(|w| (w.path.as_str(), w.mode)).collect()
}

#[test]
fn team_build_walk_takes_modes_from_git_and_fails_on_untracked_files() {
    let (_d, root) = seeded_tree();
    // Without git: the disk exec bit.
    let w = manifest::walk(&root, None).unwrap();
    assert_eq!(
        walked_modes(&w),
        vec![("hooks/g.py", 0o400), ("run.sh", 0o500)]
    );
    // With git: git's bit wins over the disk.
    let git =
        manifest::parse_ls_files(b"100755 abc 0\thooks/g.py\x00100644 abc 0\trun.sh\0").unwrap();
    let git = manifest::GitIndex {
        tracked: git,
        ignored: Default::default(),
    };
    let w = manifest::walk(&root, Some(&git)).unwrap();
    assert_eq!(
        walked_modes(&w),
        vec![("hooks/g.py", 0o500), ("run.sh", 0o400)]
    );
    // An untracked file git does not ignore fails the build (a forgotten `git add`).
    std::fs::write(root.join("hooks/extra.py"), b"z").unwrap();
    assert!(
        manifest::walk(&root, Some(&git))
            .unwrap_err()
            .contains("not tracked")
    );
    std::fs::remove_file(root.join("hooks/extra.py")).unwrap();
    // A tracked file missing on disk fails too.
    let more = index(
        &[("hooks/g.py", false), ("run.sh", false), ("gone", false)],
        &[],
    );
    assert!(
        manifest::walk(&root, Some(&more))
            .unwrap_err()
            .contains("missing on disk")
    );
    // A git symlink or submodule entry fails.
    assert!(manifest::parse_ls_files(b"120000 abc 0\tlink\0").is_err());
    assert!(manifest::parse_ls_files(b"160000 abc 0\tsub\0").is_err());
}

#[test]
fn team_build_walk_leaves_out_ignored_untracked_files() {
    let (_d, root) = seeded_tree();
    std::fs::create_dir_all(root.join("hooks/__pycache__")).unwrap();
    std::fs::write(root.join("hooks/__pycache__/g.cpython-312.pyc"), b"pyc").unwrap();
    std::fs::write(root.join("hooks/.g.py.swp"), b"swap").unwrap();
    std::os::unix::fs::symlink("/etc", root.join("hooks/venv")).unwrap();
    let git = index(
        &[("hooks/g.py", false), ("run.sh", true)],
        &[
            "hooks/__pycache__/g.cpython-312.pyc",
            "hooks/.g.py.swp",
            "hooks/venv",
        ],
    );
    let w = manifest::walk(&root, Some(&git)).unwrap();
    assert_eq!(
        walked_modes(&w),
        vec![("hooks/g.py", 0o400), ("run.sh", 0o500)]
    );
    assert_eq!(
        w.skipped,
        vec![
            "hooks/.g.py.swp",
            "hooks/__pycache__/g.cpython-312.pyc",
            "hooks/venv"
        ]
    );
    // The same files, not ignored: the build fails.
    let not_ignored = index(&[("hooks/g.py", false), ("run.sh", true)], &["hooks/venv"]);
    assert!(
        manifest::walk(&root, Some(&not_ignored))
            .unwrap_err()
            .contains("not tracked")
    );
}

#[test]
fn team_build_walk_without_git_leaves_out_python_caches_only() {
    let (_d, root) = seeded_tree();
    std::fs::create_dir_all(root.join("hooks/__pycache__")).unwrap();
    std::fs::write(root.join("hooks/__pycache__/g.cpython-312.pyc"), b"pyc").unwrap();
    std::fs::write(root.join("hooks/old.pyc"), b"pyc").unwrap();
    let w = manifest::walk(&root, None).unwrap();
    assert_eq!(
        walked_modes(&w),
        vec![("hooks/g.py", 0o400), ("run.sh", 0o500)]
    );
    assert_eq!(w.skipped, vec!["hooks/__pycache__", "hooks/old.pyc"]);
    // Anything else is embedded: a swap file is a file of the tree without git.
    std::fs::write(root.join("hooks/.g.py.swp"), b"swap").unwrap();
    assert_eq!(manifest::walk(&root, None).unwrap().files.len(), 3);
}

#[test]
fn team_build_git_index_reads_tracked_and_ignored_files_of_a_real_repo() {
    let (d, root) = seeded_tree();
    let git = |args: &[&str]| {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(d.path())
            .args(args)
            .env_remove("GIT_DIR")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    git(&["init", "-q"]);
    std::fs::write(d.path().join(".gitignore"), "__pycache__/\n*.pyc\n").unwrap();
    git(&["add", "vr-team/hooks/g.py", "vr-team/run.sh"]);
    std::fs::create_dir_all(root.join("hooks/__pycache__")).unwrap();
    std::fs::write(root.join("hooks/__pycache__/g.cpython-312.pyc"), b"pyc").unwrap();
    let g = manifest::git_index(&root).unwrap().unwrap();
    assert_eq!(
        g,
        index(
            &[("hooks/g.py", false), ("run.sh", true)],
            &["hooks/__pycache__/g.cpython-312.pyc"]
        )
    );
    let w = manifest::walk(&root, Some(&g)).unwrap();
    assert_eq!(
        walked_modes(&w),
        vec![("hooks/g.py", 0o400), ("run.sh", 0o500)]
    );
    // A new file without `git add` and not ignored still fails.
    std::fs::write(root.join("hooks/new.py"), b"n").unwrap();
    let g = manifest::git_index(&root).unwrap().unwrap();
    assert!(
        manifest::walk(&root, Some(&g))
            .unwrap_err()
            .contains("not tracked")
    );
    assert!(manifest::git_index_file(&root).unwrap().is_file());
    // A folder git does not know: no index, the disk is used.
    let bare = tempfile::tempdir().unwrap();
    assert_eq!(manifest::git_index(bare.path()).unwrap(), None);
}

#[test]
fn team_build_walk_refuses_symlinks_and_special_files() {
    let (d, root) = seeded_tree();
    // A symlink at a file, at a dir, and as the root itself.
    std::os::unix::fs::symlink("/etc/hostname", root.join("hooks/l")).unwrap();
    assert!(
        manifest::walk(&root, None)
            .unwrap_err()
            .contains("symbolic link")
    );
    std::fs::remove_file(root.join("hooks/l")).unwrap();
    std::os::unix::fs::symlink("/etc", root.join("etc")).unwrap();
    assert!(
        manifest::walk(&root, None)
            .unwrap_err()
            .contains("symbolic link")
    );
    std::fs::remove_file(root.join("etc")).unwrap();
    let link_root = d.path().join("link-root");
    std::os::unix::fs::symlink(&root, &link_root).unwrap();
    assert!(manifest::walk(&link_root, None).is_err());
    // A FIFO.
    rustix::fs::mknodat(
        rustix::fs::CWD,
        root.join("fifo"),
        FileType::Fifo,
        Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();
    assert!(
        manifest::walk(&root, None)
            .unwrap_err()
            .contains("not a regular file")
    );
}

// ---------------------------------------------------------------------------------------------
// Write, modes, AC-T4, AC-T5, SEC-T6

#[test]
fn team_ensure_writes_a_read_only_copy_with_manifest_modes() {
    let s = state();
    let path = ensure(s.path()).unwrap();
    assert_eq!(
        path,
        s.path().join("team").join(hash_name()).join("vr-team")
    );
    let team_meta = std::fs::metadata(team_dir(s.path())).unwrap();
    assert_eq!(team_meta.mode() & 0o7777, 0o700);
    assert_eq!(team_meta.uid(), rustix::process::geteuid().as_raw());
    let hash_dir = path.parent().unwrap();
    assert_eq!(std::fs::metadata(hash_dir).unwrap().mode() & 0o7777, 0o500);
    let got = modes(&path);
    let mut want = BTreeMap::new();
    for (p, m, _) in content() {
        want.insert(p.to_string(), *m);
        let mut parent = Path::new(p).parent();
        while let Some(d) = parent.filter(|d| !d.as_os_str().is_empty()) {
            want.insert(d.to_string_lossy().into_owned(), 0o500);
            parent = d.parent();
        }
    }
    assert_eq!(got, want);
    for (p, _, bytes) in content() {
        assert_eq!(&std::fs::read(path.join(p)).unwrap()[..], *bytes, "{p}");
    }
    // SEC-T6: an agent's append to a rule file fails.
    let err = std::fs::OpenOptions::new()
        .append(true)
        .open(path.join(content()[0].0))
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    // A new file in a dir of the copy fails too (python's __pycache__).
    let err = std::fs::write(path.join("hooks/__pycache__"), b"x").unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    // A second ensure uses the copy as it is.
    let before = std::fs::metadata(path.join(content()[0].0)).unwrap().ino();
    assert_eq!(ensure(s.path()).unwrap(), path);
    assert_eq!(
        std::fs::metadata(path.join(content()[0].0)).unwrap().ino(),
        before
    );
    assert!(tmp_dirs(s.path()).is_empty() && bad_dirs(s.path()).is_empty());
}

#[test]
fn team_scripts_run_from_the_written_copy() {
    // AC-T5: the copy's scripts keep their exec bit and run from the read-only dir.
    let s = state();
    let path = ensure(s.path()).unwrap();
    let bin = path.join("skills/project-profiling/references");
    let status = std::process::Command::new(bin.join("run-heavy.sh"))
        .arg("--status")
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let scratch = tempfile::tempdir().unwrap();
    let profile = scratch.path().join("profile.md");
    let notes = scratch.path().join("notes.md");
    std::fs::write(&profile, "guard: `cargo fmt --all --check`\n").unwrap();
    std::fs::write(&notes, "ran cargo fmt --all --check\n").unwrap();
    let guard = std::process::Command::new(bin.join("rule-checks.sh"))
        .arg("guard-line")
        .arg(&notes)
        .arg(&profile)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&guard.stdout);
    assert!(
        guard.status.success() && out.contains("BASE-25 ok"),
        "{out}"
    );
    // Running them wrote nothing into the copy.
    assert!(verifies(s.path(), content(), &hash_name()));
}

// ---------------------------------------------------------------------------------------------
// SEC-T1 symlinks at each level

#[test]
fn team_symlink_as_team_dir_is_refused_and_target_untouched() {
    let s = state();
    let target = marker_dir();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path())).unwrap();
    let err = ensure(s.path()).unwrap_err();
    // The notice names the real path, so the user can remove the link.
    assert_eq!(
        err,
        TeamError::Symlink(team_dir(s.path()).display().to_string())
    );
    assert!(
        err.to_string()
            .contains(&team_dir(s.path()).display().to_string())
    );
    assert_marker(&target);
}

#[test]
fn team_symlink_as_hash_dir_is_refused_and_target_untouched() {
    let s = state();
    let target = marker_dir();
    std::fs::create_dir(team_dir(s.path())).unwrap();
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path()).join(hash_name())).unwrap();
    let err = ensure(s.path()).unwrap_err();
    let want = team_dir(s.path()).join(hash_name()).display().to_string();
    assert_eq!(err, TeamError::Symlink(want));
    assert_marker(&target);
    // Not moved aside either.
    assert!(bad_dirs(s.path()).is_empty());
}

#[test]
fn team_symlink_as_plugin_dir_is_refused_and_target_untouched() {
    let s = state();
    let target = marker_dir();
    let path = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0;
    let hash_dir = path.parent().unwrap().to_path_buf();
    unlock(&hash_dir);
    std::fs::remove_dir_all(&path).unwrap();
    std::os::unix::fs::symlink(target.path(), &path).unwrap();
    std::fs::set_permissions(&hash_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let err = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap_err();
    assert_eq!(err, TeamError::Symlink(path.display().to_string()));
    assert_marker(&target);
    assert!(bad_dirs(s.path()).is_empty());
}

#[test]
fn team_symlink_in_place_of_a_file_is_refused_and_target_untouched() {
    let s = state();
    let target = marker_dir();
    let path = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0;
    unlock(&path);
    std::fs::remove_file(path.join("hooks/hooks.json")).unwrap();
    std::os::unix::fs::symlink(target.path().join("marker"), path.join("hooks/hooks.json"))
        .unwrap();
    let err = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap_err();
    assert!(
        err == TeamError::Symlink(path.join("hooks/hooks.json").display().to_string()),
        "{err:?}"
    );
    assert_marker(&target);
}

#[test]
fn team_module_makes_no_path_based_fs_call_below_the_state_root() {
    // SEC-T1 grep check: the only std::fs calls are the /proc reader and the error paths of
    // File::from(fd); nothing builds a path below the state dir for std::fs.
    let src = include_str!("team.rs");
    for (i, line) in src.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if code.contains("std::fs::") {
            let ok = code.contains("std::fs::File::from")
                || code.contains("std::fs::read_dir(proc_root)")
                || code.contains("std::fs::read(dir.join(\"cmdline\"))")
                || code.contains("std::fs::metadata(&dir)");
            assert!(ok, "team.rs:{}: {line}", i + 1);
        }
        assert!(
            !code.contains("accounts"),
            "team.rs:{}: SEC-T14/SEC-16",
            i + 1
        );
        assert!(
            !code.contains("CLAUDE_CONFIG_DIR"),
            "team.rs:{}: SEC-16",
            i + 1
        );
    }
}

// ---------------------------------------------------------------------------------------------
// SEC-T2 roots

#[test]
fn team_relative_state_dir_is_refused() {
    let err = ensure(Path::new("./.vr-ide")).unwrap_err();
    assert!(matches!(err, TeamError::StateDir(_)), "{err:?}");
    assert!(!Path::new("./.vr-ide/team").exists());
}

#[test]
fn team_group_writable_team_dir_is_refused() {
    let s = state();
    std::fs::create_dir(team_dir(s.path())).unwrap();
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o770)).unwrap();
    let err = ensure(s.path()).unwrap_err();
    assert!(
        matches!(err, TeamError::TeamDir(ref m) if m.contains("group")),
        "{err:?}"
    );
    assert!(names(&team_dir(s.path())).is_empty());
}

#[test]
fn team_group_writable_or_symlinked_state_dir_is_refused() {
    let s = state();
    std::fs::set_permissions(s.path(), std::fs::Permissions::from_mode(0o775)).unwrap();
    assert!(matches!(ensure(s.path()), Err(TeamError::StateDir(_))));
    assert!(!team_dir(s.path()).exists());
    let real = state();
    let holder = tempfile::tempdir().unwrap();
    let link = holder.path().join("state");
    std::os::unix::fs::symlink(real.path(), &link).unwrap();
    assert!(matches!(ensure(&link), Err(TeamError::StateDir(_))));
    assert!(!team_dir(real.path()).exists());
}

#[test]
fn team_root_owned_by_another_user_is_refused() {
    // Not reproducible unprivileged: the decision function with fake values, then the seam.
    assert_eq!(check_root(1000, 0o40700, 1000), Ok(()));
    assert_eq!(
        check_root(1001, 0o40700, 1000),
        Err("is not owned by this user")
    );
    assert_eq!(
        check_root(1000, 0o40770, 1000),
        Err("is writable by group or others")
    );
    assert_eq!(
        check_root(1000, 0o40702, 1000),
        Err("is writable by group or others")
    );
    assert_eq!(check_root(1000, 0o40750, 1000), Ok(()));
    let s = state();
    seam::set_euid(Some(rustix::process::geteuid().as_raw() + 1));
    let err = ensure(s.path()).unwrap_err();
    seam::set_euid(None);
    assert!(
        matches!(err, TeamError::StateDir(ref m) if m.contains("not owned")),
        "{err:?}"
    );
    assert!(!team_dir(s.path()).exists());
}

// ---------------------------------------------------------------------------------------------
// SEC-T3 hash dirs, aside, never in place

#[test]
fn team_different_content_gets_a_different_dir() {
    let s = state();
    let a = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0;
    let other: Vec<Entry> = vec![("README.md", 0o400, b"other\n")];
    let b = ensure_with(s.path(), &other, "00000000000000bb").unwrap().0;
    assert_ne!(a, b);
    assert!(verifies(s.path(), SMALL, SMALL_NAME));
    assert!(verifies(s.path(), &other, "00000000000000bb"));
}

#[test]
fn team_tampered_copy_is_moved_aside_and_the_old_inode_kept() {
    let s = state();
    let path = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0;
    let file = path.join("agents/qc.md");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    let mut held = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
    std::io::Write::write_all(&mut held, b"QC").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400)).unwrap();
    let held_ino = held.metadata().unwrap().ino();

    assert_eq!(ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0, path);
    let bad = bad_dirs(s.path());
    assert_eq!(bad.len(), 1, "{bad:?}");
    assert!(bad[0].starts_with(&format!("{SMALL_NAME}.bad-")));
    let aside = team_dir(s.path())
        .join(&bad[0])
        .join("vr-team/agents/qc.md");
    assert_eq!(std::fs::metadata(&aside).unwrap().ino(), held_ino);
    assert_eq!(std::fs::read(&aside).unwrap(), b"QC\n");
    assert_ne!(std::fs::metadata(&file).unwrap().ino(), held_ino);
    assert!(verifies(s.path(), SMALL, SMALL_NAME));
}

// ---------------------------------------------------------------------------------------------
// SEC-T4 exact file set

/// Applies `tamper` to a verified small copy (made writable first, modes put back after),
/// then checks the copy is moved aside and replaced by one that verifies.
fn aside_and_rewrite(tamper: impl FnOnce(&Path)) {
    let s = state();
    let path = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0;
    let hash_dir = path.parent().unwrap().to_path_buf();
    let before = modes(&hash_dir);
    unlock(&hash_dir);
    tamper(&path);
    // Put back the modes `unlock` changed, but not the ones the tamper itself set, so the
    // copy differs only by the tamper.
    for (rel, mode) in &before {
        let p = hash_dir.join(rel);
        if std::fs::symlink_metadata(&p).is_ok_and(|m| m.mode() & 0o7777 == mode | 0o200) {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(*mode)).unwrap();
        }
    }
    std::fs::set_permissions(&hash_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert!(!verifies(s.path(), SMALL, SMALL_NAME), "tamper not seen");
    assert_eq!(ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0, path);
    assert_eq!(bad_dirs(s.path()).len(), 1);
    assert!(verifies(s.path(), SMALL, SMALL_NAME));
    assert!(tmp_dirs(s.path()).is_empty());
}

#[test]
fn team_extra_agent_file_is_moved_aside() {
    aside_and_rewrite(|p| std::fs::write(p.join("agents/evil.md"), b"x").unwrap());
}

#[test]
fn team_extra_hooks_json_in_a_sub_dir_is_moved_aside() {
    aside_and_rewrite(|p| {
        std::fs::create_dir_all(p.join("skills/p/hooks")).unwrap();
        std::fs::write(p.join("skills/p/hooks/hooks.json"), b"{}").unwrap();
    });
}

#[test]
fn team_missing_script_is_moved_aside() {
    aside_and_rewrite(|p| std::fs::remove_file(p.join("skills/p/references/run.sh")).unwrap());
}

#[test]
fn team_changed_byte_is_moved_aside() {
    aside_and_rewrite(|p| std::fs::write(p.join("README.md"), b"tean\n").unwrap());
}

#[test]
fn team_changed_mode_is_moved_aside() {
    aside_and_rewrite(|p| {
        let f = p.join("skills/p/references/run.sh");
        std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o400)).unwrap();
        std::fs::set_permissions(p.join("README.md"), std::fs::Permissions::from_mode(0o400))
            .unwrap();
    });
}

#[test]
fn team_fifo_in_place_of_a_file_is_moved_aside() {
    aside_and_rewrite(|p| {
        let f = p.join("agents/qc.md");
        std::fs::remove_file(&f).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &f,
            FileType::Fifo,
            Mode::from_raw_mode(0o400),
            0,
        )
        .unwrap();
    });
}

#[test]
fn team_entry_of_another_owner_is_moved_aside() {
    // Owner of entries inside the copy: the seam swaps the uid only for the check of the
    // existing copy; the rewrite then runs under the real uid.
    let s = state();
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    let team = rustix::fs::open(team_dir(s.path()), dir_flags(), Mode::empty()).unwrap();
    seam::set_euid(Some(rustix::process::geteuid().as_raw() + 1));
    let v = existing(
        team.as_fd(),
        &team_dir(s.path()),
        SMALL_NAME,
        &Node::of(SMALL),
    );
    seam::set_euid(None);
    assert!(matches!(v, Ok(Verdict::Bad(ref r)) if r.contains("not owned")));
}

// ---------------------------------------------------------------------------------------------
// SEC-T5 concurrent and interrupted writes

#[test]
fn team_two_threads_ensure_the_same_copy() {
    let s = state();
    let dir = s.path().to_path_buf();
    let barrier = Arc::new(Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let (dir, barrier) = (dir.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                ensure(&dir)
            })
        })
        .collect();
    let paths: Vec<PathBuf> = handles
        .into_iter()
        .map(|h| h.join().unwrap().unwrap())
        .collect();
    assert_eq!(paths[0], paths[1]);
    assert!(verifies(s.path(), content(), &hash_name()));
    assert!(
        tmp_dirs(s.path()).is_empty(),
        "{:?}",
        names(&team_dir(s.path()))
    );
    assert!(bad_dirs(s.path()).is_empty());
}

#[test]
fn team_lost_rename_uses_the_winners_copy() {
    // Deterministic race: another writer finishes between our write and our rename.
    let s = state();
    let dir = s.path().to_path_buf();
    seam::on_before_rename(move || {
        let _ = ensure_with(&dir, SMALL, SMALL_NAME).unwrap();
    });
    let path = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap().0;
    assert!(verifies(s.path(), SMALL, SMALL_NAME));
    assert!(tmp_dirs(s.path()).is_empty());
    assert!(bad_dirs(s.path()).is_empty());
    assert!(path.ends_with(format!("{SMALL_NAME}/vr-team")));
}

#[test]
fn team_lost_rename_to_a_bad_copy_moves_it_aside_and_retries_once() {
    let s = state();
    let dir = s.path().to_path_buf();
    seam::on_before_rename(move || {
        let bad = dir.join(TEAM_DIR).join(SMALL_NAME).join("vr-team");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("README.md"), b"planted").unwrap();
    });
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    assert!(verifies(s.path(), SMALL, SMALL_NAME));
    assert_eq!(bad_dirs(s.path()).len(), 1);
    assert!(tmp_dirs(s.path()).is_empty());
}

#[test]
fn team_write_failure_leaves_no_copy_and_no_temp() {
    // A read-only team dir stands for a read-only disk: one error, nothing written.
    let s = state();
    std::fs::create_dir(team_dir(s.path())).unwrap();
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o500)).unwrap();
    let err = ensure(s.path()).unwrap_err();
    assert!(matches!(err, TeamError::Write(_)), "{err:?}");
    assert!(!err.to_string().is_empty());
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(names(&team_dir(s.path())).is_empty());
}

#[test]
fn team_interrupted_write_leaves_only_a_temp_dir() {
    let s = state();
    seam::crash_after(Some(2));
    let err = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap_err();
    seam::crash_after(None);
    assert!(matches!(err, TeamError::Write(_)));
    let left = names(&team_dir(s.path()));
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with(&format!(".tmp-{}-", std::process::id())));
    // The next start writes its own copy beside it.
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    assert!(verifies(s.path(), SMALL, SMALL_NAME));
    // Cleanup removes the stale temp once its process is gone.
    let stale = team_dir(s.path()).join(&left[0]);
    let dead = team_dir(s.path()).join(".tmp-999999999-dead");
    std::fs::rename(&stale, &dead).unwrap();
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    let done = cleanup_with(s.path(), given(&running), SMALL_NAME, now_secs(), &|_| {
        false
    });
    assert_eq!(done.removed, vec![".tmp-999999999-dead".to_string()]);
    assert_eq!(names(&team_dir(s.path())), vec![SMALL_NAME.to_string()]);
}

// ---------------------------------------------------------------------------------------------
// SEC-T7 cleanup

/// A scan that returns `running` as it is now.
fn given(running: &RunningDirs) -> Scan {
    let running = running.clone();
    Box::new(move || running)
}

/// [`cleanup_with`] repeated until a pass removed something (or 20 s went by). A pass that
/// finds the team lock taken removes nothing, and a lock fd dropped just before can still be
/// held for a moment by a child that another test thread forked and has not exec'd yet (its
/// copy closes at the exec), so a test expecting a removal retries instead of assuming the
/// lock is free the instant it was dropped.
fn cleanup_until_removed(
    state: &Path,
    running: &RunningDirs,
    current: &str,
    alive: &dyn Fn(i32) -> bool,
) -> Cleaned {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let done = cleanup_with(state, given(running), current, now_secs(), alive);
        if !done.removed.is_empty() || std::time::Instant::now() > deadline {
            return done;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

const OLD: &str = "0123456789abcdef";
const OTHER: &str = "fedcba9876543210";

fn seeded() -> tempfile::TempDir {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    for n in [OLD, OTHER] {
        let _ = ensure_with(s.path(), SMALL, n).unwrap();
    }
    let t = team_dir(s.path());
    let now = now_secs();
    std::fs::create_dir(t.join(format!("{OLD}.bad-{}-1-aa", now - 8 * 24 * 3600))).unwrap();
    std::fs::create_dir(t.join(format!("{OLD}.bad-{}-1-bb", now - 3600))).unwrap();
    std::fs::create_dir(t.join(format!(".tmp-{}-live", std::process::id()))).unwrap();
    std::fs::create_dir(t.join(".tmp-999999999-gone")).unwrap();
    std::fs::write(t.join("notes.txt"), b"user file").unwrap();
    s
}

#[test]
fn team_cleanup_removes_unused_old_dirs_and_keeps_used_and_current() {
    let s = seeded();
    let used = s.path().join("team").join(OTHER).join("vr-team");
    let running = RunningDirs {
        values: vec![used.into_os_string()],
        complete: true,
    };
    let done = cleanup_until_removed(s.path(), &running, SMALL_NAME, &|p| {
        p == std::process::id() as i32
    });
    let mut removed = done.removed.clone();
    removed.sort();
    assert_eq!(removed.len(), 3, "{done:?}");
    assert!(removed.contains(&OLD.to_string()));
    assert!(removed.iter().any(|n| n.ends_with("-1-aa")));
    assert!(removed.contains(&".tmp-999999999-gone".to_string()));
    let left = names(&team_dir(s.path()));
    for keep in [SMALL_NAME, OTHER, "notes.txt"] {
        assert!(left.contains(&keep.to_string()), "{keep} gone: {left:?}");
    }
    assert!(left.iter().any(|n| n.ends_with("-1-bb")));
    assert!(
        left.iter()
            .any(|n| n.starts_with(&format!(".tmp-{}-", std::process::id())))
    );
    assert!(verifies(s.path(), SMALL, OTHER));
}

#[test]
fn team_cleanup_with_an_unreadable_process_keeps_everything() {
    let s = seeded();
    let before = names(&team_dir(s.path()));
    let running = RunningDirs {
        values: vec![],
        complete: false,
    };
    let done = cleanup_with(s.path(), given(&running), SMALL_NAME, now_secs(), &|_| {
        false
    });
    assert!(done.removed.is_empty());
    assert_eq!(names(&team_dir(s.path())), before);
}

#[test]
fn team_cleanup_unlinks_a_symlink_and_leaves_its_target() {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    let target = marker_dir();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path()).join(OLD)).unwrap();
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    let done = cleanup_with(s.path(), given(&running), SMALL_NAME, now_secs(), &|_| true);
    assert_eq!(done.removed, vec![OLD.to_string()]);
    assert_marker(&target);
    assert_eq!(names(&team_dir(s.path())), vec![SMALL_NAME.to_string()]);
}

#[test]
fn team_cleanup_refuses_a_bad_team_dir_and_a_missing_one() {
    let s = state();
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    assert_eq!(cleanup(s.path(), &running), Cleaned::default());
    assert!(!team_dir(s.path()).exists());
    let target = marker_dir();
    std::fs::create_dir(target.path().join(OLD)).unwrap();
    std::os::unix::fs::symlink(target.path(), team_dir(s.path())).unwrap();
    assert_eq!(cleanup(s.path(), &running), Cleaned::default());
    assert!(target.path().join(OLD).exists());
    let done = cleanup_at_start(s.path()).unwrap().join().unwrap();
    assert_eq!(done, Cleaned::default());
    assert!(target.path().join(OLD).exists());
}

#[test]
fn team_plugin_dir_args_are_read_from_a_cmdline() {
    let cmd = b"claude\0--settings\0x.json\0--plugin-dir\0/s/team/0123456789abcdef/vr-team\0--resume\0id\0";
    assert_eq!(
        plugin_dir_args(cmd),
        vec![OsString::from("/s/team/0123456789abcdef/vr-team")]
    );
    assert_eq!(
        plugin_dir_args(b"claude\0--plugin-dir=/a/b\0"),
        vec![OsString::from("/a/b")]
    );
    assert!(plugin_dir_args(b"claude\0--plugin-dir\0").is_empty());
    assert!(plugin_dir_args(b"vim\0plugin-dir\0").is_empty());
    let r = RunningDirs {
        values: plugin_dir_args(cmd),
        complete: true,
    };
    assert!(r.uses(OLD));
    assert!(!r.uses(OTHER));
    assert!(!r.uses("0123456789abcde"));
}

#[test]
fn team_proc_reader_marks_an_unreadable_own_process_as_unknown() {
    let fake = tempfile::tempdir().unwrap();
    let uid = rustix::process::geteuid().as_raw();
    let p = |pid: &str, cmd: &[u8]| {
        std::fs::create_dir(fake.path().join(pid)).unwrap();
        std::fs::write(fake.path().join(pid).join("cmdline"), cmd).unwrap();
    };
    p(
        "100",
        b"claude\0--plugin-dir\0/s/team/0123456789abcdef/vr-team\0",
    );
    p("101", b"bash\0");
    std::fs::create_dir(fake.path().join("self-not-a-pid")).unwrap();
    let r = plugin_dirs_in(fake.path(), uid);
    assert!(r.complete);
    assert_eq!(
        r.values,
        vec![OsString::from("/s/team/0123456789abcdef/vr-team")]
    );
    // An own process whose cmdline cannot be read: any dir may be in use.
    p("102", b"claude\0");
    std::fs::set_permissions(
        fake.path().join("102/cmdline"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let r = plugin_dirs_in(fake.path(), uid);
    assert!(!r.complete);
    // The same entry under another owner does not count (it cannot reach a 0700 dir).
    let r = plugin_dirs_in(fake.path(), uid + 1);
    assert!(r.complete);
    // The real /proc reads without error for this process.
    let me = running_plugin_dirs();
    let _ = me.complete;
}

// ---------------------------------------------------------------------------------------------
// SEC-T16

#[test]
fn team_claude_write_allow_list_is_pinned_empty() {
    // claude 2.1.332 traced with --plugin-dir: no create, write, rename or unlink in the
    // folder (T3 notes). Any name added here must come with a new trace.
    assert!(CLAUDE_WRITES.is_empty());
}

#[test]
fn team_write_error_midway_removes_the_temp() {
    // A full disk after some files: the temp dir goes, no copy, one error.
    let s = state();
    seam::fail_after(Some(3));
    let err = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap_err();
    seam::fail_after(None);
    assert!(
        matches!(err, TeamError::Write(ref m) if m.contains("disk full")),
        "{err:?}"
    );
    assert!(names(&team_dir(s.path())).is_empty());
}

// ---------------------------------------------------------------------------------------------
// SEC-T7 team lock (review T3 finding 4) and the start thread (finding 2)

fn lock_fd(state: &Path) -> OwnedFd {
    rustix::fs::open(
        team_dir(state).join(LOCK_NAME),
        OFlags::RDWR | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap()
}

#[test]
fn team_cleanup_skips_while_a_launch_holds_the_lock() {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, OLD).unwrap();
    // A launch of another build: its copy checked, its claude not yet started.
    let (_path, lock) = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    let running = RunningDirs {
        values: vec![],
        complete: true,
    };
    let done = cleanup_with(
        s.path(),
        given(&running),
        "fedcba9876543210",
        now_secs(),
        &|_| false,
    );
    assert!(done.removed.is_empty(), "{done:?}");
    assert!(team_dir(s.path()).join(OLD).exists());
    assert!(team_dir(s.path()).join(SMALL_NAME).exists());
    drop(lock);
    let done = cleanup_until_removed(s.path(), &running, SMALL_NAME, &|_| false);
    assert_eq!(done.removed, vec![OLD.to_string()]);
    assert!(
        team_dir(s.path()).join(LOCK_NAME).exists(),
        "the lock file stays"
    );
}

#[test]
fn team_cleanup_reads_processes_only_under_the_exclusive_lock() {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    let probe = lock_fd(s.path());
    let (tx, rx) = std::sync::mpsc::channel();
    let running: Scan = Box::new(move || {
        // A launch trying to start now must wait: the lock is held exclusive.
        let r = rustix::fs::flock(&probe, rustix::fs::FlockOperation::NonBlockingLockShared);
        tx.send(r).unwrap();
        RunningDirs {
            values: vec![],
            complete: true,
        }
    });
    cleanup_with(s.path(), running, SMALL_NAME, now_secs(), &|_| false);
    assert_eq!(rx.try_recv(), Ok(Err(Errno::WOULDBLOCK)));
}

#[test]
fn team_cleanup_gives_up_a_hung_scan_and_frees_the_lock() {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, OLD).unwrap();
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    // A cmdline read stuck on a process in D state: the scan returns only when released,
    // and then claims nothing runs, which would remove OLD if the pass still used it.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let (finished, ended) = std::sync::mpsc::channel::<()>();
    let running: Scan = Box::new(move || {
        let _ = held.recv_timeout(std::time::Duration::from_secs(10));
        let _ = finished.send(());
        RunningDirs {
            values: vec![],
            complete: true,
        }
    });
    seam::set_scan_deadline(Some(std::time::Duration::from_millis(100)));
    let started = std::time::Instant::now();
    let done = cleanup_with(s.path(), running, SMALL_NAME, now_secs(), &|_| false);
    seam::set_scan_deadline(None);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(done, Cleaned::default(), "a partial scan removes nothing");
    assert!(team_dir(s.path()).join(OLD).exists());
    // The scan still hangs, yet the lock is free: a cleanup-style exclusive lock and a launch
    // both get it at once.
    assert!(ended.try_recv().is_err(), "the scan is still stuck");
    let probe = lock_fd(s.path());
    rustix::fs::flock(&probe, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    drop(probe);
    seam::set_lock_wait(Some(std::time::Duration::from_millis(30)));
    let launched = ensure_with(s.path(), SMALL, SMALL_NAME);
    seam::set_lock_wait(None);
    let (path, lock) = launched.expect("launch is not Busy");
    assert_eq!(path, team_dir(s.path()).join(SMALL_NAME).join(PLUGIN));
    drop(lock);
    // Its late answer changes nothing.
    release.send(()).unwrap();
    ended
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(team_dir(s.path()).join(OLD).exists());
}

#[test]
fn team_ensure_reports_busy_while_cleanup_holds_the_lock() {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    let held = lock_fd(s.path());
    rustix::fs::flock(&held, rustix::fs::FlockOperation::LockExclusive).unwrap();
    seam::set_lock_wait(Some(std::time::Duration::from_millis(30)));
    let err = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap_err();
    seam::set_lock_wait(None);
    assert_eq!(err, TeamError::Busy);
    assert!(!err.to_string().is_empty());
    drop(held);
    assert!(ensure_with(s.path(), SMALL, SMALL_NAME).is_ok());
}

#[test]
fn team_lock_is_shared_between_launches_and_not_inherited() {
    let s = state();
    let (_a, la) = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    let (_b, lb) = ensure_with(s.path(), SMALL, SMALL_NAME).unwrap();
    for l in [&la, &lb] {
        let flags = rustix::io::fcntl_getfd(l).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
    }
    let meta = std::fs::symlink_metadata(team_dir(s.path()).join(LOCK_NAME)).unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.mode() & 0o777, 0o600);
}

#[test]
fn team_symlink_as_lock_file_is_refused_with_its_path() {
    let s = state();
    let target = marker_dir();
    std::fs::create_dir(team_dir(s.path())).unwrap();
    std::fs::set_permissions(team_dir(s.path()), std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = team_dir(s.path()).join(LOCK_NAME);
    std::os::unix::fs::symlink(target.path().join("marker"), &link).unwrap();
    let err = ensure(s.path()).unwrap_err();
    assert_eq!(err, TeamError::Symlink(link.display().to_string()));
    assert_marker(&target);
}

#[test]
fn team_cleanup_at_start_runs_on_its_own_thread() {
    let s = state();
    let _ = ensure_with(s.path(), SMALL, OLD).unwrap();
    let handle = cleanup_at_start(s.path()).expect("thread started");
    assert_eq!(handle.thread().name(), Some("team-cleanup"));
    let done = handle.join().unwrap();
    // OLD is not this build's hash and no process names it (unless some own process
    // cannot be read, when everything stays).
    if running_plugin_dirs().complete {
        assert!(done.removed.contains(&OLD.to_string()), "{done:?}");
    }
    assert!(!done.removed.contains(&hash_name()));
}
