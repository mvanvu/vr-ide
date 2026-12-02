//! AC-T6 (P4-3): the legacy state folder moves once, by code, in temp git repos with a fresh
//! HOME (the user's git config stays out).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use rustix::fs::FlockOperation;
use vr_core::place::{At, LocalPath, PlaceId};
use vr_git_write::Options;

use super::{MESSAGE, Outcome, legacy_lock_held, migrate, move_now, settle};
use crate::i18n::Lang;
use crate::orch::{LEGACY_STATE_DIR as OLD, STATE_DIR as NEW};

struct Repo {
    _d: tempfile::TempDir,
    scratch: PathBuf,
    home: PathBuf,
    root: PathBuf,
}

fn env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

impl Repo {
    /// A folder with the legacy state folder (`project-profile.md`, `workspace/02_tasks.md`, an
    /// ignored `local.md`); `git`: a repo whose first commit tracks the folder and `a.txt`.
    fn new(git: bool) -> Repo {
        let d = tempfile::Builder::new()
            .prefix("vr-ide-p4-3-")
            .tempdir()
            .unwrap();
        let scratch = d.path().canonicalize().unwrap();
        let home = scratch.join("home");
        let root = scratch.join("repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let r = Repo {
            _d: d,
            scratch,
            home,
            root,
        };
        r.write("a.txt", "a\n");
        r.write(&format!("{OLD}/.gitignore"), "/local.md\n");
        r.write(&format!("{OLD}/project-profile.md"), "profile\n");
        r.write(&format!("{OLD}/workspace/02_tasks.md"), "board\n");
        if git {
            r.git(&["init", "-q", "-b", "master"]);
            r.git(&["config", "user.name", "Repo Owner"]);
            r.git(&["config", "user.email", "owner@example.invalid"]);
            r.git(&["add", "."]);
            r.git(&["commit", "-q", "-m", "init"]);
        }
        r.write(&format!("{OLD}/local.md"), "leader_guard: on\n");
        r
    }

    fn local(&self) -> LocalPath {
        At::new(PlaceId::LOCAL, self.root.clone()).local().unwrap()
    }

    fn opts(&self) -> Options {
        Options {
            env: Some(env(&self.home)),
            ..Options::default()
        }
    }

    fn run(&self, active: bool) -> Outcome {
        migrate(&self.local(), active, self.opts())
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(&self.root)
            .env_clear()
            .envs(env(&self.home))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap()
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn status(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .git(&["status", "--porcelain=v1", "--untracked-files=all"])
            .lines()
            .map(str::to_string)
            .collect();
        v.sort();
        v
    }

    /// Every file below `dir` (relative), sorted.
    fn tree(&self, dir: &str) -> Vec<String> {
        fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if e.file_type().unwrap().is_dir() {
                    walk(base, &p, out);
                } else {
                    out.push(p.strip_prefix(base).unwrap().display().to_string());
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root.join(dir), &self.root.join(dir), &mut out);
        out.sort();
        out
    }
}

const FILES: [&str; 4] = [
    ".gitignore",
    "local.md",
    "project-profile.md",
    "workspace/02_tasks.md",
];

#[test]
fn migrate_tracked_folder_commits_only_the_moved_paths_with_the_message() {
    let r = Repo::new(true);
    let before = r.head();
    let got = r.run(false);
    let Outcome::Committed(oid) = &got else {
        panic!("{got:?}");
    };
    assert_eq!(oid.as_str(), r.head());
    assert_eq!(r.git(&["rev-parse", "HEAD^"]).trim(), before);
    assert_eq!(r.git(&["log", "-1", "--format=%B"]).trim_end(), MESSAGE);
    assert_eq!(MESSAGE, "Move team state to .ai-dev-team");
    let names = r.git(&["show", "--no-renames", "--name-status", "--format=", "HEAD"]);
    let mut names: Vec<&str> = names.lines().collect();
    names.sort();
    let mut want: Vec<String> = ["project-profile.md", "workspace/02_tasks.md", ".gitignore"]
        .iter()
        .flat_map(|f| [format!("A\t{NEW}/{f}"), format!("D\t{OLD}/{f}")])
        .collect();
    want.sort();
    assert_eq!(names, want);
    assert!(!r.root.join(OLD).exists());
    assert_eq!(r.tree(NEW), FILES);
    assert!(r.status().is_empty(), "{:?}", r.status());
    let (warn, text) = got.notice(Lang::En).unwrap();
    assert!(!warn);
    assert!(text.contains(&oid.as_str()[..12]), "{text}");
    // Once moved, a second start has nothing to do.
    assert_eq!(r.run(false), Outcome::Nothing);
    assert_eq!(Outcome::Nothing.notice(Lang::En), None);
}

#[test]
fn migrate_on_a_dirty_tree_never_commits_other_changes() {
    let r = Repo::new(true);
    r.write("a.txt", "a changed\n");
    r.write("staged.txt", "s\n");
    r.git(&["add", "staged.txt"]);
    r.write(&format!("{OLD}/project-profile.md"), "profile changed\n");
    r.write(&format!("{OLD}/workspace/02_tasks.md"), "board staged\n");
    r.git(&["add", &format!("{OLD}/workspace/02_tasks.md")]);
    assert!(matches!(r.run(false), Outcome::Committed(_)));
    let names = r.git(&["show", "--no-renames", "--name-only", "--format=", "HEAD"]);
    assert!(
        names
            .lines()
            .all(|l| l.starts_with(&format!("{OLD}/")) || l.starts_with(&format!("{NEW}/"))),
        "{names}"
    );
    assert_eq!(
        r.git(&["show", &format!("HEAD:{NEW}/project-profile.md")]),
        "profile\n"
    );
    assert_eq!(
        r.git(&["show", &format!("HEAD:{NEW}/workspace/02_tasks.md")]),
        "board\n"
    );
    let mut want = vec![
        " M a.txt".to_string(),
        "A  staged.txt".to_string(),
        format!(" M {NEW}/project-profile.md"),
        format!("M  {NEW}/workspace/02_tasks.md"),
    ];
    want.sort();
    assert_eq!(r.status(), want);
    assert_eq!(
        r.read(&format!("{NEW}/project-profile.md")),
        "profile changed\n"
    );
}

#[test]
fn migrate_untracked_folder_is_renamed_without_a_commit() {
    // In a repo that does not track the folder.
    let r = Repo::new(true);
    r.git(&["rm", "-r", "-q", "--cached", OLD]);
    r.git(&["commit", "-q", "-m", "untrack"]);
    let head = r.head();
    assert_eq!(r.run(false), Outcome::Renamed);
    assert_eq!(r.head(), head);
    assert!(!r.root.join(OLD).exists());
    assert_eq!(r.tree(NEW), FILES);
    // A folder with no git at all.
    let plain = Repo::new(false);
    assert_eq!(plain.run(false), Outcome::Renamed);
    assert_eq!(plain.tree(NEW), FILES);
    assert!(!plain.root.join(OLD).exists());
    let (warn, _) = Outcome::Renamed.notice(Lang::En).unwrap();
    assert!(!warn);
}

#[test]
fn migrate_with_both_folders_moves_nothing_and_says_so_once() {
    let r = Repo::new(true);
    r.write(&format!("{NEW}/keep.md"), "k\n");
    let head = r.head();
    let got = r.run(false);
    assert_eq!(got, Outcome::Both);
    assert_eq!(r.head(), head);
    assert_eq!(r.tree(OLD), FILES);
    assert_eq!(r.tree(NEW), ["keep.md"]);
    let (warn, text) = got.notice(Lang::En).unwrap();
    assert!(warn);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains(OLD) && text.contains(NEW), "{text}");
}

#[test]
fn migrate_waits_while_a_run_is_active() {
    let r = Repo::new(true);
    let head = r.head();
    // The caller knows of a running team session of this folder.
    assert_eq!(r.run(true), Outcome::RunActive);
    assert_eq!(r.head(), head);
    assert_eq!(r.tree(OLD), FILES);
    assert!(!r.root.join(NEW).exists());
    // Another process (an older vr-ide) holds the legacy orchestrator lock.
    let lock = r.root.join(OLD).join("orchestrator.lock");
    std::fs::write(&lock, "").unwrap();
    assert!(!legacy_lock_held(&r.root), "a free lock is no run");
    let held = std::fs::File::open(&lock).unwrap();
    rustix::fs::flock(&held, FlockOperation::LockExclusive).unwrap();
    assert!(legacy_lock_held(&r.root));
    assert_eq!(r.run(false), Outcome::RunActive);
    assert!(!r.root.join(NEW).exists());
    drop(held);
    // A flock belongs to the open file description, not to the fd: a child another test thread
    // forked while `held` was open keeps a copy until it execs (the fd is close-on-exec), so on
    // a loaded machine the lock can outlive the drop for a moment. Wait for it to go (a lock
    // that never goes is the failure), then the move must go through.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while legacy_lock_held(&r.root) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let got = r.run(false);
    assert!(matches!(got, Outcome::Committed(_)), "{got:?}");
    let (warn, text) = Outcome::RunActive.notice(Lang::En).unwrap();
    assert!(warn && text.contains("active"), "{text}");
}

#[test]
fn migrate_never_follows_a_symlinked_legacy_folder() {
    let r = Repo::new(false);
    let outside = r.scratch.join("outside");
    std::fs::rename(r.root.join(OLD), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, r.root.join(OLD)).unwrap();
    let got = r.run(false);
    assert!(
        matches!(&got, Outcome::NotMoved(why) if why.contains("symlink")),
        "{got:?}"
    );
    assert!(
        std::fs::symlink_metadata(r.root.join(OLD))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!r.root.join(NEW).exists());
    assert_eq!(
        std::fs::read_to_string(outside.join("project-profile.md")).unwrap(),
        "profile\n"
    );
    // The same in a git repo that tracks the link.
    let g = Repo::new(true);
    let away = g.scratch.join("away");
    g.git(&["rm", "-r", "-q", "--cached", OLD]);
    std::fs::rename(g.root.join(OLD), &away).unwrap();
    std::os::unix::fs::symlink(&away, g.root.join(OLD)).unwrap();
    g.git(&["add", OLD]);
    g.git(&["commit", "-q", "-m", "link"]);
    let head = g.head();
    assert!(matches!(g.run(false), Outcome::NotMoved(_)));
    assert_eq!(g.head(), head);
    assert!(!g.root.join(NEW).exists());
    // A held lock behind a link is never opened.
    std::fs::write(away.join("orchestrator.lock"), "").unwrap();
    let held = std::fs::File::open(away.join("orchestrator.lock")).unwrap();
    rustix::fs::flock(&held, FlockOperation::LockExclusive).unwrap();
    assert!(!legacy_lock_held(&g.root));
}

#[test]
fn migrate_leaves_a_file_named_like_the_folder_alone() {
    let r = Repo::new(false);
    std::fs::remove_dir_all(r.root.join(OLD)).unwrap();
    r.write(OLD, "not a folder\n");
    assert!(matches!(r.run(false), Outcome::NotMoved(_)));
    assert_eq!(r.read(OLD), "not a folder\n");
    assert!(!r.root.join(NEW).exists());
}

/// Review F4: a legacy folder that is staged but was never committed is moved in the index
/// (staged at the new path), with no commit.
#[test]
fn migrate_staged_never_committed_folder_moves_without_a_commit() {
    let r = Repo::new(false);
    r.git(&["init", "-q", "-b", "master"]);
    r.git(&["config", "user.name", "Repo Owner"]);
    r.git(&["config", "user.email", "owner@example.invalid"]);
    r.git(&["add", "a.txt"]);
    r.git(&["commit", "-q", "-m", "init"]);
    r.git(&["add", OLD]);
    let head = r.head();
    let got = r.run(false);
    assert_eq!(got, Outcome::Staged);
    assert_eq!(r.head(), head);
    assert!(!r.root.join(OLD).exists());
    assert_eq!(r.tree(NEW), FILES);
    let mut want: Vec<String> = [".gitignore", "project-profile.md", "workspace/02_tasks.md"]
        .iter()
        .map(|f| format!("A  {NEW}/{f}"))
        .collect();
    want.sort();
    assert_eq!(r.status(), want);
    let (warn, text) = got.notice(Lang::En).unwrap();
    assert!(!warn && text.contains("staged"), "{text}");
}

/// Review F5: two windows start a team at once; the one that reaches the move after the other
/// moved the folder has nothing to do and says nothing (tracked and untracked cases).
#[test]
fn migrate_after_another_window_moved_the_folder_says_nothing() {
    for git in [true, false] {
        let r = Repo::new(git);
        // The other window's move, done after this one passed its checks.
        assert!(matches!(
            migrate(&r.local(), false, r.opts()),
            Outcome::Committed(_) | Outcome::Renamed
        ));
        let tree = r.tree(NEW);
        let got = settle(&r.root, move_now(&r.root, r.opts()));
        assert_eq!(got, Outcome::Nothing, "git: {git}");
        assert_eq!(got.notice(Lang::En), None);
        assert_eq!(r.tree(NEW), tree);
    }
    // A real failure is still reported: the legacy folder is there.
    let r = Repo::new(false);
    std::fs::create_dir(r.root.join(NEW)).unwrap();
    assert!(matches!(
        settle(&r.root, move_now(&r.root, r.opts())),
        Outcome::NotMoved(_)
    ));
}

/// Re-check R2: this window's own double failure (the ref update refused, then the move back
/// refused too) leaves the folder at the new path, and that is said, never hidden.
#[test]
fn migrate_says_so_when_the_move_back_fails_too() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new(true);
    let real = std::env::var_os("PATH")
        .and_then(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join("git"))
                .find(|g| g.is_file())
        })
        .expect("git in PATH");
    let bin = r.scratch.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mark = r.scratch.join("ref-refused");
    // Another commit lands just before our ref update (so it is refused); every `git mv`
    // after that fails.
    let script = format!(
        "#!/bin/sh\nREAL='{real}'\nMARK='{mark}'\ncase \" $* \" in\n*' update-ref '*)\n  c=$(\"$REAL\" commit-tree 'HEAD^{{tree}}' -p HEAD -m other) && \"$REAL\" update-ref HEAD \"$c\" && : > \"$MARK\";;\n*' mv '*)\n  if [ -e \"$MARK\" ]; then echo 'mv refused' >&2; exit 1; fi;;\nesac\nexec \"$REAL\" \"$@\"\n",
        real = real.display(),
        mark = mark.display(),
    );
    let wrapper = bin.join("git");
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut env = env(&r.home);
    let mut path = std::ffi::OsString::from(bin.as_os_str());
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    env[0].1 = path;
    let opts = Options {
        env: Some(env),
        ..Options::default()
    };
    let got = migrate(&r.local(), false, opts);
    let Outcome::NotMoved(why) = &got else {
        panic!("{got:?}");
    };
    assert!(why.contains("could not be moved back"), "{why}");
    assert!(mark.exists(), "the ref update was refused");
    assert!(!r.root.join(OLD).exists());
    assert!(r.root.join(NEW).exists());
    let (warn, text) = got.notice(Lang::En).unwrap();
    assert!(warn && text.contains("could not be moved back"), "{text}");
}

/// D137: every notice has its Vietnamese text, with the folders and values filled in.
#[test]
fn migrate_notices_are_translated() {
    let oid = vr_git_write::Oid::new(&"ab".repeat(20)).unwrap();
    for got in [
        Outcome::Committed(oid),
        Outcome::Staged,
        Outcome::Renamed,
        Outcome::Both,
        Outcome::RunActive,
        Outcome::NotMoved("why-text".into()),
    ] {
        let (warn_en, en) = got.notice(Lang::En).unwrap();
        let (warn_vi, vi) = got.notice(Lang::Vi).unwrap();
        assert_eq!(warn_en, warn_vi);
        assert!(en.starts_with("AI team: "), "{en}");
        assert!(vi.starts_with("Nhóm AI: "), "{vi}");
        for text in [&en, &vi] {
            assert!(!text.contains('{'), "{text}");
            assert!(text.contains(&format!("{OLD}/")), "{text}");
            assert!(text.contains(&format!("{NEW}/")), "{text}");
        }
    }
    let (_, vi) = Outcome::Committed(vr_git_write::Oid::new(&"ab".repeat(20)).unwrap())
        .notice(Lang::Vi)
        .unwrap();
    assert!(vi.contains("ababababab"), "{vi}");
    let (_, vi) = Outcome::NotMoved("why-text".into())
        .notice(Lang::Vi)
        .unwrap();
    assert!(vi.contains("(why-text)"), "{vi}");
}
