//! `Repo::status` against real git repos: every status kind, odd names, nested repositories,
//! submodules, the output cap and the worker request.

mod common;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::Fixture;
use vr_git::{FileStatus, GitWorker, Options, Reply, Request};

/// git with the fixture env whose exit status does not matter (a merge that conflicts).
fn git_any(f: &Fixture, args: &[&str]) {
    let _ = Command::new("git")
        .current_dir(&f.dir)
        .env_clear()
        .envs(f.env())
        .env("GIT_AUTHOR_NAME", "a")
        .env("GIT_AUTHOR_EMAIL", "a@e")
        .env("GIT_COMMITTER_NAME", "a")
        .env("GIT_COMMITTER_EMAIL", "a@e")
        .args(args)
        .output()
        .unwrap();
}

fn of(s: &vr_git::Status, p: &str) -> Option<FileStatus> {
    s.get(Path::new(p)).cloned()
}

#[test]
fn every_kind_of_change_is_reported_per_file() {
    let f = Fixture::new();
    f.write(".gitignore", "target/\n*.log\n");
    f.write("keep.txt", "k\n");
    f.write("mod.txt", "m\n");
    f.write("gone.txt", "g\n");
    f.write("old name.txt", "r\n");
    f.write("src/deep/a.rs", "a\n");
    f.commit_all("c1");
    f.write("mod.txt", "m2\n");
    std::fs::remove_file(f.path("gone.txt")).unwrap();
    std::fs::create_dir_all(f.path("new dir")).unwrap();
    f.git(&["mv", "old name.txt", "new dir/new name.txt"]);
    f.write("added.txt", "a\n");
    f.git(&["add", "added.txt"]);
    f.write("src/deep/b.rs", "b\n");
    f.write("with\nnewline .txt", "n\n");
    f.write(OsStr::from_bytes(b"caf\xe9.txt"), "x\n");
    f.write("target/debug/out.bin", "o\n");
    f.write("x.log", "l\n");
    let s = f.repo().status().unwrap();
    assert!(!s.truncated());
    use FileStatus::*;
    assert_eq!(of(&s, "keep.txt"), None);
    assert_eq!(of(&s, "mod.txt"), Some(Modified));
    assert_eq!(of(&s, "gone.txt"), Some(Deleted));
    assert_eq!(
        of(&s, "new dir/new name.txt"),
        Some(Renamed {
            from: PathBuf::from("old name.txt")
        })
    );
    assert_eq!(of(&s, "added.txt"), Some(Added));
    assert_eq!(of(&s, "src/deep/b.rs"), Some(Untracked));
    assert_eq!(of(&s, "with\nnewline .txt"), Some(Untracked));
    assert_eq!(
        s.get(Path::new(OsStr::from_bytes(b"caf\xe9.txt"))),
        Some(&Untracked)
    );
    // An ignored folder is one row; what is under it reads ignored without being listed.
    assert_eq!(of(&s, "target"), Some(Ignored));
    assert_eq!(of(&s, "target/debug/out.bin"), Some(Ignored));
    assert!(
        !s.entries()
            .iter()
            .any(|e| e.path.starts_with("target") && e.path != Path::new("target"))
    );
    assert_eq!(of(&s, "x.log"), Some(Ignored));
    // Roll-up: folders holding a change, never one holding only ignored paths.
    assert!(s.folder_changed(Path::new("")));
    assert!(s.folder_changed(Path::new("src")));
    assert!(s.folder_changed(Path::new("src/deep")));
    assert!(s.folder_changed(Path::new("new dir")));
    assert!(!s.folder_changed(Path::new("target")));
    // The changed-files list keeps git's order and leaves ignored rows out.
    let changed: Vec<PathBuf> = s.changes().map(|e| e.path.clone()).collect();
    assert_eq!(changed.len(), 7, "{changed:?}");
    assert_eq!(changed[0], PathBuf::from("added.txt"));
}

#[test]
fn an_unmerged_path_is_a_conflict() {
    let f = Fixture::new();
    f.write("c.txt", "base\n");
    f.commit_all("base");
    f.git(&["checkout", "-q", "-b", "other"]);
    f.write("c.txt", "theirs\n");
    f.commit_all("theirs");
    f.git(&["checkout", "-q", "main"]);
    f.write("c.txt", "ours\n");
    f.commit_all("ours");
    git_any(&f, &["merge", "-q", "other"]);
    let s = f.repo().status().unwrap();
    assert_eq!(of(&s, "c.txt"), Some(FileStatus::Conflict));
}

#[test]
fn a_parent_repo_status_stays_in_the_opened_folder() {
    // A dotfiles-style repo above the opened folder `work/foo`, which has no repo of its own.
    let f = Fixture::new();
    f.write(".profile", "p\n");
    f.write("work/foo/tracked.txt", "t\n");
    f.commit_all("c1");
    f.write(".profile", "changed\n");
    f.write("secret/notes.txt", "outside\n");
    f.write("work/other.txt", "outside\n");
    f.write("work/foo/tracked.txt", "t2\n");
    f.write("work/foo/new.txt", "n\n");
    let repo = vr_git::Repo::discover_with(&f.path("work/foo"), f.options())
        .unwrap()
        .unwrap();
    assert!(repo.is_parent_repo());
    let s = repo.status().unwrap();
    assert_eq!(of(&s, "work/foo/tracked.txt"), Some(FileStatus::Modified));
    assert_eq!(of(&s, "work/foo/new.txt"), Some(FileStatus::Untracked));
    let listed: Vec<PathBuf> = s.entries().iter().map(|e| e.path.clone()).collect();
    assert!(
        listed.iter().all(|p| p.starts_with("work/foo")),
        "a path outside the opened folder was listed: {listed:?}"
    );
    // Explicit folders: the root reads the whole work tree, a folder outside is refused.
    let all = repo.status_in(std::slice::from_ref(&f.dir)).unwrap();
    assert_eq!(of(&all, "secret/notes.txt"), Some(FileStatus::Untracked));
    assert_eq!(of(&all, ".profile"), Some(FileStatus::Modified));
    let both = repo
        .status_in(&[f.path("work/foo"), PathBuf::from("secret")])
        .unwrap();
    assert_eq!(of(&both, "secret/notes.txt"), Some(FileStatus::Untracked));
    assert_eq!(of(&both, "work/other.txt"), None);
    assert!(matches!(
        repo.status_in(&[f.tmp.path().join("home")]),
        Err(vr_git::GitError::OutsideRepo(_))
    ));
    // A repo found at its own root reads everything.
    let own = f.repo().status().unwrap();
    assert_eq!(of(&own, "secret/notes.txt"), Some(FileStatus::Untracked));
}

#[test]
fn a_parent_repo_status_of_many_folders_never_widens_past_them() {
    let f = Fixture::new();
    f.write(".profile", "p\n");
    f.write("work/foo/tracked.txt", "t\n");
    f.commit_all("c1");
    f.write(".profile", "changed\n");
    f.write("secret/notes.txt", "outside\n");
    let mut folders = Vec::new();
    for i in 0..33 {
        f.write(format!("work/d{i}/new.txt"), "n\n");
        folders.push(f.path(&format!("work/d{i}")));
    }
    let repo = vr_git::Repo::discover_with(&f.path("work/foo"), f.options())
        .unwrap()
        .unwrap();
    assert!(repo.is_parent_repo());
    let s = repo.status_in(&folders).unwrap();
    assert_eq!(of(&s, "work/d0/new.txt"), Some(FileStatus::Untracked));
    assert_eq!(of(&s, "work/d32/new.txt"), Some(FileStatus::Untracked));
    let listed: Vec<PathBuf> = s.entries().iter().map(|e| e.path.clone()).collect();
    assert!(
        listed
            .iter()
            .all(|p| p.to_string_lossy().starts_with("work/d")),
        "a path outside the opened folders was listed: {listed:?}"
    );
}

#[test]
fn a_chunked_parent_repo_read_keeps_both_rows_of_a_path() {
    let f = Fixture::new();
    f.write("work/foo/tracked.txt", "t\n");
    f.write("work/d0/f.txt", "f\n");
    f.commit_all("c1");
    f.git(&["rm", "--cached", "work/d0/f.txt"]);
    let mut folders = Vec::new();
    for i in 0..33 {
        f.write(format!("work/d{i}/new.txt"), "n\n");
        folders.push(f.path(&format!("work/d{i}")));
    }
    let rows = |s: &vr_git::Status| -> Vec<vr_git::StatusEntry> {
        s.entries()
            .iter()
            .filter(|e| e.path == Path::new("work/d0/f.txt"))
            .cloned()
            .collect()
    };
    let parent = vr_git::Repo::discover_with(&f.path("work/foo"), f.options())
        .unwrap()
        .unwrap();
    assert!(parent.is_parent_repo());
    let chunked = rows(&parent.status_in(&folders).unwrap());
    let single = rows(&parent.status_in(&folders[..1]).unwrap());
    assert_eq!(single.len(), 2, "git gives two rows: {single:?}");
    assert_eq!(chunked, single);
}

#[test]
fn a_renamed_file_removed_from_the_work_tree_keeps_its_old_path() {
    let f = Fixture::new();
    f.write("a/x.txt", "x\n");
    f.commit_all("c1");
    std::fs::create_dir_all(f.path("b")).unwrap();
    f.git(&["mv", "a/x.txt", "b/x.txt"]);
    std::fs::remove_file(f.path("b/x.txt")).unwrap();
    let s = f.repo().status().unwrap();
    let e = s
        .entries()
        .iter()
        .find(|e| e.path == Path::new("b/x.txt"))
        .expect("entry");
    assert_eq!(
        e.status,
        FileStatus::Renamed {
            from: PathBuf::from("a/x.txt")
        }
    );
    assert!(e.missing);
    assert!(s.folder_changed(Path::new("a")));
    assert!(s.folder_changed(Path::new("b")));
}

#[test]
fn nested_repositories_and_submodules() {
    let f = Fixture::new();
    f.write("top.txt", "t\n");
    f.commit_all("c1");
    // A submodule (gitlink) whose checked-out commit moves, and one that is only dirty.
    for name in ["sub", "dirty"] {
        let sub = f.path(name);
        std::fs::create_dir_all(&sub).unwrap();
        f.git_in(&sub, &["init", "-q", "-b", "main"]);
        std::fs::write(sub.join("s.txt"), "s\n").unwrap();
        f.git_in(&sub, &["add", "s.txt"]);
        f.git_in(&sub, &["commit", "-q", "-m", "s1"]);
        f.git(&["add", name]);
    }
    f.git(&["commit", "-q", "-m", "subs"]);
    std::fs::write(f.path("sub/s.txt"), "s2\n").unwrap();
    f.git_in(&f.path("sub"), &["commit", "-q", "-am", "s2"]);
    std::fs::write(f.path("dirty/s.txt"), "changed, not committed\n").unwrap();
    // A nested repository that is not a submodule.
    let nested = f.path("vendor/nested");
    std::fs::create_dir_all(&nested).unwrap();
    f.git_in(&nested, &["init", "-q"]);
    std::fs::write(nested.join("n.txt"), "n\n").unwrap();
    let s = f.repo().status().unwrap();
    assert_eq!(of(&s, "sub"), Some(FileStatus::SubmoduleChanged));
    assert!(s.folder_changed(Path::new("sub")));
    // Dirty submodule content is never looked at (`--ignore-submodules=dirty`).
    assert_eq!(of(&s, "dirty"), None);
    // The nested repository is one untracked folder; git does not list inside it.
    assert_eq!(of(&s, "vendor/nested"), Some(FileStatus::Untracked));
    assert_eq!(of(&s, "vendor/nested/n.txt"), None);
    assert!(s.folder_changed(Path::new("vendor")));
    assert!(s.folder_changed(Path::new("vendor/nested")));
}

#[test]
fn a_clean_and_an_unborn_repo_report_nothing() {
    let f = Fixture::new();
    let s = f.repo().status().unwrap();
    assert!(s.entries().is_empty() && !s.truncated());
    f.write("a", "a\n");
    f.commit_all("c");
    let s = f.repo().status().unwrap();
    assert!(s.entries().is_empty());
    assert!(!s.folder_changed(Path::new("")));
}

#[test]
fn output_over_the_cap_answers_truncated_not_an_error() {
    let f = Fixture::new();
    for i in 0..50 {
        f.write(format!("untracked-{i:03}.txt"), "u\n");
    }
    let repo = vr_git::Repo::discover_with(
        &f.dir,
        Options {
            max_output: 512,
            ..f.options()
        },
    )
    .unwrap()
    .unwrap();
    let s = repo.status().unwrap();
    assert!(s.truncated());
    assert!(s.entries().is_empty());
}

#[test]
fn the_worker_answers_status_off_the_calling_thread() {
    let f = Fixture::new();
    f.write("a.txt", "a\n");
    f.commit_all("c");
    f.write("b.txt", "b\n");
    let (tx, rx) = mpsc::channel();
    let w = GitWorker::start(f.repo(), move || {
        let _ = tx.send(());
    });
    let wait = |id: u64| {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            while let Some(r) = w.try_recv() {
                if r.id == id {
                    return r;
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no response to {id}");
            let _ = rx.recv_timeout(left);
        }
    };
    let r = wait(w.request(Request::Status { folders: vec![] }));
    let Reply::Status(s) = r.result.unwrap().as_ref().clone() else {
        panic!("not a status reply");
    };
    assert_eq!(of(&s, "b.txt"), Some(FileStatus::Untracked));
    // A file event drops the cached status: a new file shows on the next request.
    f.write("c.txt", "c\n");
    w.invalidate_path(&f.path("c.txt"));
    let r = wait(w.request(Request::Status { folders: vec![] }));
    let Reply::Status(s) = r.result.unwrap().as_ref().clone() else {
        panic!("not a status reply");
    };
    assert_eq!(of(&s, "c.txt"), Some(FileStatus::Untracked));
}
