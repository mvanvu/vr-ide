//! The per-place check of vr-git that replaces the retired process fence (S12, SEC-S1): a
//! server's repo is discovered and read only through that server's exec (`Options::exec`),
//! so a path the server shares with a local repo never starts a local git, never probes or
//! resolves a local file, and leaves the local twin ("the decoy") unchanged. A shim `git`
//! first in the local `PATH` records every local start. Each case names the fence case of the
//! old `tests/fence.rs` it ports.

mod common;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::Fixture;
use vr_git::{
    GitExec, GitWorker, Head, Limits, LocalRunner, Options, Output, PathProbe, Repo, Request,
};

/// The server's exec: paths beneath `shared` (the folder both machines have) are answered from
/// `disk` (where this test keeps the server's copy), with the server's own git.
struct Server {
    runner: LocalRunner,
    shared: PathBuf,
    disk: PathBuf,
    seen: Mutex<Vec<PathBuf>>,
}

impl Server {
    fn new(server: &Fixture, shared: &Path) -> Arc<Server> {
        Arc::new(Server {
            runner: LocalRunner::new(server.options()).unwrap(),
            shared: shared.to_path_buf(),
            disk: server.dir.clone(),
            seen: Mutex::default(),
        })
    }

    fn on_server(&self, p: &Path) -> PathBuf {
        self.seen.lock().unwrap().push(p.to_path_buf());
        match p.strip_prefix(&self.shared) {
            Ok(rest) => self.disk.join(rest),
            // Not a path of the server's folder: one that exists nowhere on it.
            Err(_) => PathBuf::from("/vr-git-place-test-nowhere").join(p),
        }
    }

    /// `bytes` with every path of the server's copy renamed to the shared folder's name.
    fn to_shared(&self, bytes: &[u8]) -> Vec<u8> {
        let disk = self
            .disk
            .canonicalize()
            .unwrap_or_else(|_| self.disk.clone());
        let from = disk.as_os_str().as_bytes();
        let to = self.shared.as_os_str().as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut rest = bytes;
        while let Some(i) = rest.windows(from.len()).position(|w| w == from) {
            out.extend_from_slice(&rest[..i]);
            out.extend_from_slice(to);
            rest = &rest[i + from.len()..];
        }
        out.extend_from_slice(rest);
        out
    }

    fn seen(&self) -> Vec<PathBuf> {
        self.seen.lock().unwrap().clone()
    }
}

impl GitExec for Server {
    fn run(
        &self,
        cwd: &Path,
        args: &[&OsStr],
        stdin: Option<&[u8]>,
        lim: &Limits,
    ) -> vr_git::Result<Output> {
        let cwd = self.on_server(cwd);
        let mut out = self.runner.run(&cwd, args, stdin, lim)?;
        // The server answers in its own namespace: its git prints the shared folder's name.
        out.stdout = self.to_shared(&out.stdout);
        Ok(out)
    }

    fn probe(&self, paths: &[&Path]) -> vr_git::Result<Vec<Option<PathProbe>>> {
        let real: Vec<PathBuf> = paths.iter().map(|p| self.on_server(p)).collect();
        let refs: Vec<&Path> = real.iter().map(PathBuf::as_path).collect();
        self.runner.probe(&refs)
    }

    fn canonicalize(&self, p: &Path) -> vr_git::Result<Option<PathBuf>> {
        // The server answers in its own namespace: the shared folder's name.
        let Some(real) = self.runner.canonicalize(&self.on_server(p))? else {
            return Ok(None);
        };
        let Ok(disk) = self.disk.canonicalize() else {
            return Ok(None);
        };
        Ok(Some(match real.strip_prefix(&disk) {
            Ok(rest) => self.shared.join(rest),
            Err(_) => real,
        }))
    }

    fn shutdown(&self) {
        self.runner.shutdown();
    }
}

/// The local twin: a repo on branch `main` with a modified `a.txt`, a shim `git` that counts
/// local starts, and the server's copy of the same folder on branch `srv`.
struct Twin {
    local: Fixture,
    server: Fixture,
    spawned: PathBuf,
    shim_dir: PathBuf,
}

fn real_git() -> PathBuf {
    let path = std::env::var_os("PATH").unwrap();
    std::env::split_paths(&path)
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git in PATH")
}

fn twin() -> Twin {
    let local = Fixture::new();
    local.write("a.txt", "one\n");
    local.commit_all("first");
    local.write("a.txt", "one\ntwo\n");
    let server = Fixture::bare_dir();
    server.git(&["init", "-q", "-b", "srv"]);
    server.write("a.txt", "server\n");
    server.commit_all("server first");
    let root = local.tmp.path().canonicalize().unwrap();
    let shim_dir = root.join("shim");
    fs::create_dir_all(&shim_dir).unwrap();
    let spawned = root.join("spawned.log");
    let shim = shim_dir.join("git");
    fs::write(
        &shim,
        format!(
            "#!/bin/sh\necho run >> '{}'\nexec '{}' \"$@\"\n",
            spawned.display(),
            real_git().display()
        ),
    )
    .unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    Twin {
        local,
        server,
        spawned,
        shim_dir,
    }
}

impl Twin {
    /// The local options: the shim first in `PATH`.
    fn local_options(&self) -> Options {
        let mut env = self.local.env();
        for (k, v) in &mut env {
            if k == "PATH" {
                let mut p = OsString::from(&self.shim_dir);
                p.push(":");
                p.push(&*v);
                *v = p;
            }
        }
        Options {
            env: Some(env),
            ..Options::default()
        }
    }

    /// The options of the server's place: its exec, with the same local `PATH` (a local start
    /// would still be counted).
    fn server_options(&self, exec: Arc<Server>) -> Options {
        Options {
            exec: Some(exec),
            ..self.local_options()
        }
    }

    fn local_spawns(&self) -> usize {
        fs::read_to_string(&self.spawned)
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }
}

fn branch(h: &Head) -> Option<&str> {
    match h {
        Head::Branch { name, .. } => Some(name),
        Head::Detached { .. } => None,
    }
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime, Vec<u8>)>;

/// Paths, sizes, mtimes and contents of everything under `root`, `.git` included.
fn snapshot(root: &Path) -> Snapshot {
    fn walk(dir: &Path, out: &mut Snapshot) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            let content = if m.is_file() {
                fs::read(&p).unwrap()
            } else {
                Vec::new()
            };
            out.insert(p.clone(), (m.len(), m.modified().unwrap(), content));
            if m.is_dir() {
                walk(&p, out);
            }
        }
    }
    let mut out = Snapshot::new();
    walk(root, &mut out);
    out
}

/// Ports `a_decoy_repo_is_never_discovered` and `a_repo_found_before_arming_cannot_run_or_probe`:
/// the server's repo at a path the local disk also has is found, read and stamped by the
/// worker through the server's exec only.
#[test]
fn a_server_repo_reaches_only_its_exec_never_the_local_twin() {
    let t = twin();
    let shared = t.local.dir.clone();
    let before = snapshot(&shared);
    let server = Server::new(&t.server, &shared);
    let repo = Repo::discover_with(&shared.join("a.txt"), t.server_options(server.clone()))
        .unwrap()
        .expect("the server's repo");
    assert_eq!(repo.workdir(), shared, "named in the server's namespace");
    assert_eq!(repo.git_dir(), shared.join(".git"));
    assert_eq!(branch(&repo.head().unwrap()), Some("srv"));
    // A folder only the server has: resolving it on the local disk would find nothing.
    t.server.write("srv-only/b.txt", "b\n");
    let deep = Repo::discover_with(
        &shared.join("srv-only/b.txt"),
        t.server_options(server.clone()),
    )
    .unwrap()
    .expect("resolved by the server");
    assert_eq!(deep.workdir(), shared);
    // The server's committed text, not the local one: one changed line against "server\n".
    let changes = repo
        .line_changes(&shared.join("a.txt"), "server\nmore\n")
        .unwrap()
        .expect("tracked on the server");
    assert_eq!(changes.len(), 1);
    let _ = repo.ahead_behind();
    let _ = repo.inline_blame(Path::new("a.txt"), "server\n");

    let (tx, rx) = mpsc::channel();
    let w = GitWorker::start(repo, move || {
        let _ = tx.send(());
    });
    let id = w.request(Request::Head);
    let resp = loop {
        rx.recv_timeout(Duration::from_secs(20)).expect("answer");
        if let Some(r) = w.try_recv()
            && r.id == id
        {
            break r;
        }
    };
    let reply = resp.result.unwrap();
    assert!(
        matches!(&*reply, vr_git::Reply::Head(h) if branch(h) == Some("srv")),
        "{reply:?}"
    );
    drop(w);

    let seen = server.seen();
    assert!(seen.contains(&shared.join("a.txt")), "{seen:?}");
    assert!(
        seen.contains(&shared.join(".git/HEAD")),
        "the worker's stamp: {seen:?}"
    );
    assert_eq!(t.local_spawns(), 0, "no local git started");
    assert_eq!(snapshot(&shared), before, "the local twin is unchanged");
}

/// Ports `local_runner_refuses_decoy_relative_and_parent_paths`: a relative, empty or `..`
/// path of a server goes to that server's exec as it is; nothing runs or is probed locally.
/// The server resolves the `..` path, so it names the server's repo, never the local one.
#[test]
fn a_server_path_relative_or_with_parent_stays_on_its_exec() {
    let t = twin();
    let shared = t.local.dir.clone();
    let before = snapshot(&shared);
    let server = Server::new(&t.server, &shared);
    let up = shared.join("..").join("repo");
    for p in [
        PathBuf::from("repo"),
        PathBuf::from(""),
        PathBuf::from("a.txt"),
    ] {
        let r = Repo::discover_with(&p, t.server_options(server.clone()));
        assert!(matches!(r, Ok(None)), "{p:?}: {r:?}");
        assert!(server.seen().contains(&p), "{p:?} went to the server");
    }
    let repo = Repo::discover_with(&up, t.server_options(server.clone()))
        .unwrap()
        .expect("the server resolves the parent path");
    assert_eq!(repo.workdir(), shared);
    assert_eq!(
        branch(&repo.head().unwrap()),
        Some("srv"),
        "the server's repo"
    );
    assert!(server.seen().contains(&up), "{up:?} went to the server");
    assert_eq!(t.local_spawns(), 0, "no local git started");
    assert_eq!(snapshot(&shared), before);
}

/// Ports `a_repo_in_an_allowed_dir_keeps_working_while_armed` and the control half of
/// `trap_mode_panics_before_git_starts`: beside a server repo of the same path, the local
/// repo (no exec: the local runner) is found and read locally, and its starts are counted.
#[test]
fn a_local_repo_keeps_working_beside_a_server_repo() {
    let t = twin();
    let shared = t.local.dir.clone();
    let server = Server::new(&t.server, &shared);
    let remote = Repo::discover_with(&shared, t.server_options(server))
        .unwrap()
        .expect("server repo");
    let local = Repo::discover_with(&shared, t.local_options())
        .unwrap()
        .expect("local repo");
    assert_eq!(branch(&local.head().unwrap()), Some("main"));
    assert_eq!(branch(&remote.head().unwrap()), Some("srv"));
    assert_eq!(
        local
            .line_changes(&shared.join("a.txt"), "one\ntwo\n")
            .unwrap()
            .map(|v| v.len()),
        Some(1)
    );
    assert!(t.local_spawns() > 0, "the shim counts local starts");
}
