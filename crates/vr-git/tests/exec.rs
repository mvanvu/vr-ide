//! The `GitExec` seam (R9): every vr-git call goes through `Options::exec` when one is given,
//! passes the read-command allow-list, and gives the same answers as the local runner.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::Fixture;
use vr_git::{
    FIXED_CONFIG, GitError, GitExec, GitWorker, Limits, LocalRunner, OID, Options, Output,
    PathProbe, READ_COMMANDS, Repo, Request, check_args,
};

/// Delegates to a local runner and records every call. Paths beneath `fake` stand for paths
/// beneath `real` (a "remote" folder that does not exist on this disk under that name).
struct Recorder {
    local: LocalRunner,
    map: Option<(PathBuf, PathBuf)>,
    runs: Mutex<Vec<Vec<Vec<u8>>>>,
    probes: Mutex<Vec<PathBuf>>,
    canon: Mutex<Vec<PathBuf>>,
    shut: Mutex<u32>,
    /// The probe call (`"probe"`) or canonicalize call (`"canon"`) of this number (from 0)
    /// fails as a call that could not be made.
    fail: Option<(&'static str, usize)>,
}

impl Recorder {
    fn new(f: &Fixture, map: Option<(PathBuf, PathBuf)>) -> Arc<Recorder> {
        Recorder::failing(f, map, None)
    }

    fn failing(
        f: &Fixture,
        map: Option<(PathBuf, PathBuf)>,
        fail: Option<(&'static str, usize)>,
    ) -> Arc<Recorder> {
        Arc::new(Recorder {
            local: LocalRunner::new(f.options()).unwrap(),
            map,
            runs: Mutex::default(),
            probes: Mutex::default(),
            canon: Mutex::default(),
            shut: Mutex::default(),
            fail,
        })
    }

    /// The error of call `n` of `kind` when it is the one to fail.
    fn failure(&self, kind: &str, n: usize) -> vr_git::Result<()> {
        match self.fail {
            Some((k, at)) if k == kind && at == n => Err(GitError::Io("not connected".into())),
            _ => Ok(()),
        }
    }

    fn real(&self, p: &Path) -> PathBuf {
        match &self.map {
            Some((fake, real)) => match p.strip_prefix(fake) {
                Ok(rest) => real.join(rest),
                Err(_) => p.to_path_buf(),
            },
            None => p.to_path_buf(),
        }
    }

    fn calls(&self) -> Vec<Vec<Vec<u8>>> {
        self.runs.lock().unwrap().clone()
    }
}

impl GitExec for Recorder {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        self.runs
            .lock()
            .unwrap()
            .push(args.iter().map(|a| a.as_bytes().to_vec()).collect());
        self.local.run(&self.real(cwd), args, stdin, lim)
    }

    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        let n = {
            let mut probes = self.probes.lock().unwrap();
            let n = probes.len();
            probes.extend(paths.iter().map(|p| p.to_path_buf()));
            n
        };
        self.failure("probe", n)?;
        let real: Vec<PathBuf> = paths.iter().map(|p| self.real(p)).collect();
        let refs: Vec<&Path> = real.iter().map(PathBuf::as_path).collect();
        self.local.probe(&refs)
    }

    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        let n = {
            let mut canon = self.canon.lock().unwrap();
            canon.push(p.to_path_buf());
            canon.len() - 1
        };
        self.failure("canon", n)?;
        self.local.canonicalize(&self.real(p))
    }

    fn shutdown(&self) {
        *self.shut.lock().unwrap() += 1;
        self.local.shutdown();
    }
}

fn with_exec(f: &Fixture, exec: Arc<Recorder>) -> Options {
    Options {
        // The exec runs git; this side needs none.
        env: Some(vec![("PATH".into(), "/nonexistent".into())]),
        exec: Some(exec),
        ..f.options()
    }
}

/// A repo where every read takes every branch that issues git: an upstream, `core.autocrlf`
/// set, a modified tracked file, a staged file not in HEAD.
fn rich_repo() -> Fixture {
    let f = Fixture::new();
    f.write("a.txt", "one\ntwo\n");
    f.write("b.txt", "b\n");
    f.commit_all("first");
    f.write("a.txt", "one\ntwo\nthree\n");
    f.commit_all("second");
    f.git(&["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
    f.git(&["config", "remote.origin.url", "/nonexistent"]);
    f.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/*",
    ]);
    f.git(&["config", "branch.main.remote", "origin"]);
    f.git(&["config", "branch.main.merge", "refs/heads/main"]);
    f.git(&["config", "core.autocrlf", "true"]);
    f.write("new.txt", "staged\n");
    f.git(&["add", "new.txt"]);
    f
}

/// git dates uncommitted lines "now", which differs between two reads.
fn blame(b: vr_git::Result<Option<vr_git::Blame>>) -> String {
    let b = b.map(|o| {
        o.map(|mut b| {
            for c in &mut b.commits {
                if c.uncommitted {
                    c.author.time = 0;
                }
            }
            b
        })
    });
    format!("{b:?}")
}

/// Every public read, with answers, so two repos can be compared.
fn read_everything(r: &Repo) -> Vec<String> {
    let a = Path::new("a.txt");
    let crlf = "one\r\ntwo\r\nthree\r\nfour\r\n";
    vec![
        format!("{:?}", r.head()),
        format!("{:?}", r.ahead_behind()),
        format!("{:?}", r.line_changes(a, crlf)),
        format!("{:?}", r.line_changes(a, "one\nTWO\nthree\n")),
        blame(r.inline_blame(a, "one\nx\n")),
        blame(r.file_blame(a, "one\ntwo\nthree\n")),
        blame(r.file_blame(Path::new("new.txt"), "staged\n")),
        format!("{:?}", r.line_changes(Path::new("b.txt"), "b\r\n")),
        format!("{:?}", r.status()),
        format!("{:?}", r.status_in(&[std::path::PathBuf::from("a.txt")])),
        format!("{:?}", r.head_blob(a)),
        format!("{:?}", r.head_blob(Path::new("new.txt"))),
        format!("{:?}", r.has_filter(a)),
    ]
}

#[test]
fn every_vr_git_call_passes_check_args_and_answers_like_the_local_runner() {
    let f = rich_repo();
    let rec = Recorder::new(&f, None);
    let seam = Repo::discover_with(&f.dir, with_exec(&f, rec.clone()))
        .unwrap()
        .expect("repo through the exec");
    let local = f.repo();
    assert_eq!(read_everything(&seam), read_everything(&local));
    // A blame that fails on a tracked file: vr-git then lists the HEAD tree. An unknown
    // `blame.date` stops only blame.
    f.git(&["config", "blame.date", "no-such-format"]);
    let a = Path::new("a.txt");
    let failed = seam.file_blame(a, "one\n");
    assert!(matches!(failed, Err(GitError::Failed { .. })), "{failed:?}");
    assert_eq!(failed, local.file_blame(a, "one\n"));
    // Detached: the short id read.
    let head = f.head();
    f.git(&["checkout", "-q", "--detach", &head]);
    assert_eq!(format!("{:?}", seam.head()), format!("{:?}", local.head()));

    let calls = rec.calls();
    assert!(!calls.is_empty());
    let mut used: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for call in &calls {
        let v: Vec<&[u8]> = call.iter().map(Vec::as_slice).collect();
        assert_eq!(
            check_args(&v),
            Ok(()),
            "{:?}",
            v.iter()
                .map(|w| String::from_utf8_lossy(w))
                .collect::<Vec<_>>()
        );
        let cmd = String::from_utf8_lossy(&call[0]).into_owned();
        let words = used.entry(cmd).or_default();
        for w in &call[1..] {
            let w = String::from_utf8_lossy(w).into_owned();
            let is_oid = w.len() == 40 && w.bytes().all(|b| b.is_ascii_hexdigit());
            words.insert(if is_oid { OID.to_string() } else { w.clone() });
            if w == "--" {
                break;
            }
        }
    }
    // The table holds exactly what vr-git issues: no unused subcommand, no unused word.
    let table: BTreeMap<String, BTreeSet<String>> = READ_COMMANDS
        .iter()
        .map(|(c, w)| (c.to_string(), w.iter().map(|s| s.to_string()).collect()))
        .collect();
    assert_eq!(used, table);
}

#[test]
fn discover_resolve_and_stamps_go_through_the_exec() {
    let f = rich_repo();
    let fake = PathBuf::from(format!("/vr-git-r9-not-on-disk-{}", std::process::id()));
    assert!(!fake.exists());
    let rec = Recorder::new(&f, Some((fake.clone(), f.dir.clone())));
    let repo = Repo::discover_with(&fake.join("a.txt"), with_exec(&f, rec.clone()))
        .unwrap()
        .expect("a path only the exec knows is discovered");
    assert_eq!(repo.workdir(), f.dir);
    assert!(rec.probes.lock().unwrap().contains(&fake.join("a.txt")));
    assert!(rec.canon.lock().unwrap().contains(&fake));
    assert_eq!(
        repo.relative(&fake.join("a.txt")).unwrap(),
        PathBuf::from("a.txt")
    );
    std::fs::create_dir(f.dir.join("subdir")).unwrap();
    assert!(!repo.is_parent_repo(), "found from a file at the top");
    let sub = Repo::discover_with(&fake.join("subdir"), with_exec(&f, rec.clone()))
        .unwrap()
        .expect("a folder only the exec knows is discovered");
    assert!(sub.is_parent_repo());

    let (tx, rx) = mpsc::channel();
    let w = GitWorker::start(repo, move || {
        let _ = tx.send(());
    });
    rec.probes.lock().unwrap().clear();
    let id = w.request(Request::LineChanges {
        path: fake.join("a.txt"),
        text: "one\n".into(),
    });
    let resp = loop {
        rx.recv_timeout(Duration::from_secs(20)).expect("answer");
        if let Some(r) = w.try_recv()
            && r.id == id
        {
            break r;
        }
    };
    assert!(resp.result.is_ok(), "{:?}", resp.result);
    let probed = rec.probes.lock().unwrap().clone();
    let git_dir = f.dir.join(".git");
    for want in [
        fake.join("a.txt"),
        git_dir.join("HEAD"),
        git_dir.join("index"),
        git_dir.join("refs/heads/main"),
    ] {
        assert!(probed.contains(&want), "{want:?} not probed: {probed:?}");
    }
    drop(w);
    assert!(
        *rec.shut.lock().unwrap() >= 1,
        "dropping the worker shuts the exec"
    );
}

#[test]
fn the_exec_answers_missing_paths_as_no_repo() {
    let f = Fixture::bare_dir();
    let rec = Recorder::new(&f, None);
    let r = Repo::discover_with(&f.dir.join("nothing/here"), with_exec(&f, rec.clone()));
    assert!(matches!(r, Ok(None)), "{r:?}");
    assert!(
        rec.calls().is_empty(),
        "no git for a path that does not exist"
    );
}

/// A lookup the exec could not make (the probe of the path, the canonical form of the start
/// folder or of the work tree) is an error of the discovery, never "no repo": the caller
/// cannot tell what is there and asks again.
#[test]
fn a_failed_lookup_is_a_discovery_error_not_no_repo() {
    let f = rich_repo();
    // The probe of the path, then the canonical start folder, then the work tree.
    for fail in [("probe", 0), ("canon", 0), ("canon", 1)] {
        let rec = Recorder::failing(&f, None, Some(fail));
        let r = Repo::discover_with(&f.dir, with_exec(&f, rec.clone()));
        assert_eq!(
            r.map(|r| r.map(|r| r.workdir().to_path_buf())),
            Err(GitError::Io("not connected".into())),
            "{fail:?}"
        );
    }
    let rec = Recorder::new(&f, None);
    let r = Repo::discover_with(&f.dir, with_exec(&f, rec)).unwrap();
    assert_eq!(r.map(|r| r.workdir().to_path_buf()), Some(f.dir.clone()));
}

/// The lookup of a file's folder that could not be made is an error the caller asks again,
/// never "the path keeps its names" (which puts a path through a link outside the repo).
#[test]
fn a_failed_lookup_of_a_file_folder_is_an_error_not_a_path_outside_the_repo() {
    let f = rich_repo();
    let link = f.tmp.path().join("work-link");
    std::os::unix::fs::symlink(&f.dir, &link).unwrap();
    let file = link.join("a.txt");
    // Discovery makes canonicalize calls 0 (the start) and 1 (the work tree); call 2 is the
    // lookup of the file's folder.
    let rec = Recorder::failing(&f, None, Some(("canon", 2)));
    let repo = Repo::discover_with(&f.dir, with_exec(&f, rec))
        .unwrap()
        .unwrap();
    assert_eq!(
        repo.relative(&file),
        Err(GitError::Io("not connected".into()))
    );
    assert_eq!(repo.relative(&file), Ok(PathBuf::from("a.txt")));
    // A folder that does not exist is an answer: the path keeps the names it was given.
    assert_eq!(
        repo.relative(&f.dir.join("gone/new.txt")),
        Ok(PathBuf::from("gone/new.txt"))
    );

    // Through the worker: the failed read is answered as the error and not cached, so the
    // same request asked again gets the marks.
    let rec = Recorder::failing(&f, None, Some(("canon", 2)));
    let repo = Repo::discover_with(&f.dir, with_exec(&f, rec))
        .unwrap()
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let w = GitWorker::start(repo, move || {
        let _ = tx.send(());
    });
    let ask = || {
        let id = w.request(Request::LineChanges {
            path: file.clone(),
            text: "one\n".into(),
        });
        loop {
            rx.recv_timeout(Duration::from_secs(60)).expect("answer");
            if let Some(r) = w.try_recv()
                && r.id == id
            {
                break r.result;
            }
        }
    };
    let first = ask();
    assert!(
        matches!(&first, Err(GitError::Io(m)) if m == "not connected"),
        "{first:?}"
    );
    let again = ask();
    assert!(again.is_ok(), "{again:?}");
}

/// The subcommand words (`rev-parse`, `rev-list`, ...) of the runs recorded since `from`.
fn runs_since(rec: &Recorder, from: usize) -> Vec<String> {
    rec.calls()[from..]
        .iter()
        .map(|args| {
            args.iter()
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// A `.git` change asks HEAD and ahead/behind together: ahead/behind runs only its own two
/// gits (upstream name, counts), never HEAD's reads again, and still answers `None` when HEAD
/// is detached, unborn or without an upstream (or the upstream ref is missing).
#[test]
fn ahead_behind_runs_two_gits_and_is_none_when_detached_unborn_or_without_upstream() {
    let f = rich_repo();
    let rec = Recorder::new(&f, None);
    let repo = Repo::discover_with(&f.dir, with_exec(&f, rec.clone()))
        .unwrap()
        .unwrap();
    let ask = |what: &str| {
        let from = rec.calls().len();
        let ab = repo.ahead_behind().unwrap();
        let runs = runs_since(&rec, from);
        assert!(
            runs.len() <= 2 && !runs.iter().any(|r| r.contains("symbolic-ref")),
            "{what}: {runs:?}"
        );
        ab
    };
    let ab = ask("on a branch").expect("an upstream");
    assert_eq!(
        (ab.upstream.as_str(), ab.ahead, ab.behind),
        ("origin/main", 1, 0)
    );

    // HEAD and ahead/behind together: the four reads of a `.git` change.
    let from = rec.calls().len();
    repo.head().unwrap();
    repo.ahead_behind().unwrap();
    let runs = runs_since(&rec, from);
    assert_eq!(runs.len(), 4, "{runs:?}");

    f.git(&["switch", "-q", "--detach", "HEAD"]);
    assert_eq!(ask("detached"), None);
    f.git(&["switch", "-q", "main"]);

    f.git(&["config", "branch.main.merge", "refs/heads/gone"]);
    assert_eq!(ask("upstream ref missing"), None);
    f.git(&["config", "--unset", "branch.main.merge"]);
    f.git(&["config", "--unset", "branch.main.remote"]);
    assert_eq!(ask("no upstream"), None);

    // Unborn, with an upstream whose ref exists.
    f.git(&["switch", "-q", "--orphan", "fresh"]);
    f.git(&["config", "branch.fresh.remote", "origin"]);
    f.git(&["config", "branch.fresh.merge", "refs/heads/main"]);
    assert_eq!(ask("unborn with an upstream"), None);
}

/// The "parent repo" label compares the folder discovery started from, which discovery
/// already resolved: a lookup of the root that fails after discovery (a link that went down)
/// never turns the label off.
#[test]
fn the_parent_repo_label_needs_no_lookup_after_discovery() {
    let f = rich_repo();
    std::fs::create_dir(f.dir.join("subdir")).unwrap();
    let fake = PathBuf::from(format!("/vr-git-parent-not-on-disk-{}", std::process::id()));
    assert!(!fake.exists());
    // Discovery makes canonicalize calls 0 (the start) and 1 (the work tree); any later lookup
    // fails.
    let rec = Recorder::failing(&f, Some((fake.clone(), f.dir.clone())), Some(("canon", 2)));
    let sub = Repo::discover_with(&fake.join("subdir"), with_exec(&f, rec.clone()))
        .unwrap()
        .unwrap();
    let looked_up = rec.canon.lock().unwrap().len();
    assert!(sub.is_parent_repo());
    assert_eq!(
        rec.canon.lock().unwrap().len(),
        looked_up,
        "no second lookup"
    );

    let rec = Recorder::failing(&f, Some((fake.clone(), f.dir.clone())), Some(("canon", 2)));
    let top = Repo::discover_with(&fake, with_exec(&f, rec))
        .unwrap()
        .unwrap();
    assert!(!top.is_parent_repo());
}

#[test]
fn local_runner_refuses_argv_off_the_list_before_spawning() {
    let f = rich_repo();
    let (script, marker) = f.marker_script("fsmonitor");
    f.git(&["config", "core.fsmonitor", script.to_str().unwrap()]);
    let runner = LocalRunner::new(f.options()).unwrap();
    let lim = Limits::new(Duration::from_secs(10), 1 << 20);
    let run = |words: &[&str]| {
        let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        runner.run(&f.dir, &args, None, &lim)
    };
    for bad in [
        &["status"][..],
        &["-c", "core.sshCommand=x", "rev-parse", "HEAD"],
        &["rev-parse", "--output=/x"],
        &["ls-tree", "--upload-pack=x", "HEAD"],
        &["config", "core.autocrlf", "false"],
    ] {
        let e = run(bad).unwrap_err();
        assert!(matches!(e, GitError::Refused(_)), "{bad:?}: {e:?}");
    }
    // Allowed reads run with the forced config: the fsmonitor never runs.
    let out = run(&["ls-files", "-z", "--stage", "--", "a.txt"]).unwrap();
    assert_eq!(out.code, 0);
    let top = run(&[
        "rev-parse",
        "--is-bare-repository",
        "--is-inside-work-tree",
        "--path-format=absolute",
        "--git-dir",
        "--git-common-dir",
        "--show-toplevel",
    ])
    .unwrap();
    assert!(String::from_utf8_lossy(&top.stdout).ends_with(&format!("{}\n", f.dir.display())));
    assert!(
        !marker.exists(),
        "core.fsmonitor ran through the local runner"
    );
    // Control: plain git does run it.
    let _ = std::process::Command::new("git")
        .current_dir(&f.dir)
        .env_clear()
        .envs(f.env())
        .args(["status"])
        .output()
        .unwrap();
    assert!(
        marker.exists(),
        "control: plain git status runs core.fsmonitor"
    );
}

#[test]
fn forced_config_is_exported_for_the_helper() {
    for want in [
        ("core.fsmonitor", "false"),
        ("core.hooksPath", "/dev/null"),
        ("core.pager", "cat"),
        ("protocol.allow", "never"),
        ("diff.external", ""),
    ] {
        assert!(FIXED_CONFIG.contains(&want), "{want:?}");
    }
}

#[test]
fn the_driver_list_read_honours_the_call_timeout() {
    // QC R13: the driver-list read ran under the runner's own 10 s, not the caller's limit.
    let f = rich_repo();
    let bin = f.tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let git = bin.join("git");
    common::write_executable(&git, "#!/bin/sh\nsleep 60\n");
    let mut path = bin.into_os_string();
    path.push(":/usr/bin:/bin");
    let runner = LocalRunner::new(Options {
        env: Some(vec![("PATH".into(), path)]),
        ..Options::default()
    })
    .unwrap();
    let args = ["ls-files", "-z", "--stage", "--", "a.txt"].map(OsStr::new);
    let t = std::time::Instant::now();
    let res = runner.run(
        &f.dir,
        &args,
        None,
        &Limits::new(Duration::from_millis(300), 1 << 20),
    );
    assert!(matches!(res, Err(GitError::Timeout(_))), "{res:?}");
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    // The cancel flag stops the driver read too.
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let lim = Limits {
        cancel: Some(cancel.clone()),
        ..Limits::new(Duration::from_secs(60), 1 << 20)
    };
    let c = cancel.clone();
    let stop = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    let t = std::time::Instant::now();
    let res = runner.run(&f.dir, &args, None, &lim);
    stop.join().unwrap();
    assert!(matches!(res, Err(GitError::Superseded)), "{res:?}");
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
}
