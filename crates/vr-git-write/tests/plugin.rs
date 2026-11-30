//! Temp-repo tests of the plugin source verbs (P4-1): clone and fetch of the configured
//! ai-dev-team URL only, with the user's git config neutralized, fast-forward only. No network:
//! the "remote" is a local repo given by its absolute path.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use vr_git_write::{
    Fetched, MainBranch, Oid, Options, PluginRepo, PluginUrl, TreeEntry, WriteError,
};

struct Fx {
    _dir: tempfile::TempDir,
    scratch: PathBuf,
    home: PathBuf,
    origin: PathBuf,
}

fn base_env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-git-write-p4-1-")
            .tempdir()
            .unwrap();
        let scratch = dir.path().canonicalize().unwrap();
        let home = scratch.join("home");
        let origin = scratch.join("origin");
        std::fs::create_dir_all(&home).unwrap();
        let fx = Fx {
            _dir: dir,
            scratch,
            home,
            origin,
        };
        fx.make_repo(&fx.origin, "first");
        fx
    }

    fn make_repo(&self, path: &Path, marker: &str) {
        std::fs::create_dir_all(path).unwrap();
        self.git(path, &["init", "-q", "-b", "main"]);
        self.git(path, &["config", "user.name", "Owner"]);
        self.git(path, &["config", "user.email", "owner@example.invalid"]);
        write(path, "README.md", &format!("{marker}\n"));
        write(path, "skills/dev-team/SKILL.md", "skill\n");
        write(path, "scripts/run.sh", "#!/bin/sh\necho ok\n");
        self.git(path, &["add", "."]);
        self.git(path, &["update-index", "--chmod=+x", "scripts/run.sh"]);
        self.git(path, &["commit", "-q", "-m", marker]);
    }

    fn opts(&self) -> Options {
        Options {
            env: Some(base_env(&self.home)),
            timeout: Duration::from_secs(20),
            ..Options::default()
        }
    }

    fn src(&self) -> PathBuf {
        self.scratch.join("state/team/src")
    }

    fn url(&self) -> PluginUrl {
        PluginUrl::new(self.origin.to_str().unwrap()).unwrap()
    }

    fn clone(&self) -> (PluginRepo, Oid) {
        std::fs::create_dir_all(self.src().parent().unwrap()).unwrap();
        PluginRepo::clone_into(&self.src(), self.url(), main(), self.opts()).unwrap()
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(cwd)
            .env_clear()
            .envs(base_env(&self.home))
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
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn head(&self, repo: &Path) -> Oid {
        Oid::new(&self.git(repo, &["rev-parse", "HEAD"])).unwrap()
    }

    fn commit(&self, rel: &str, text: &str, msg: &str) -> Oid {
        write(&self.origin, rel, text);
        self.git(&self.origin, &["add", "."]);
        self.git(&self.origin, &["commit", "-q", "-m", msg]);
        self.head(&self.origin)
    }
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn main() -> MainBranch {
    MainBranch::new("main").unwrap()
}

#[test]
fn url_takes_https_or_an_absolute_path_only() {
    for good in [
        "https://github.com/mvanvu/ai-dev-team",
        "https://example.org/a/b.git",
        "/home/me/ai-dev-team",
    ] {
        assert_eq!(PluginUrl::new(good).unwrap().as_str(), good);
    }
    for bad in [
        "",
        "http://github.com/mvanvu/ai-dev-team",
        "ssh://git@github.com/mvanvu/ai-dev-team",
        "git@github.com:mvanvu/ai-dev-team",
        "git://github.com/mvanvu/ai-dev-team",
        "file:///home/me/ai-dev-team",
        "ext::sh -c touch% /tmp/pwned",
        "https://user:token@github.com/mvanvu/ai-dev-team",
        "https://",
        "https://github.com/a b",
        "https://github.com/a\nb",
        "relative/path",
        "-uhttps://x",
        "/home/me/../etc",
        "/home/./me",
        "/home/me/a\u{7f}",
        "//srv/x",
        "/srv//x",
        "/",
    ] {
        assert!(
            matches!(PluginUrl::new(bad), Err(WriteError::Refused(_))),
            "{bad:?} must be refused"
        );
    }
}

#[test]
fn clone_then_fetch_fast_forwards_and_reports_same() {
    let fx = Fx::new();
    let (repo, first) = fx.clone();
    assert_eq!(first, fx.head(&fx.origin));
    assert_eq!(repo.head().unwrap(), first);
    // A bare repo, nothing checked out, only this user may enter it.
    assert!(!fx.src().join("README.md").exists());
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(fx.src()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    assert!(matches!(repo.plugin_fetch().unwrap(), Fetched::Same(o) if o == first));
    let second = fx.commit("agents/qc.md", "qc\n", "second");
    match repo.plugin_fetch().unwrap() {
        Fetched::Ahead { head, incoming } => {
            assert_eq!(head, first);
            assert_eq!(incoming, second);
        }
        other => panic!("expected Ahead, got {other:?}"),
    }
    // The branch moves only by plugin_advance.
    assert_eq!(repo.head().unwrap(), first);
    repo.plugin_advance(&first, &second).unwrap();
    assert_eq!(repo.head().unwrap(), second);
    assert!(repo.has_commit(&first).unwrap());
    // A stale `from` is refused: the branch is no longer there.
    assert!(matches!(
        repo.plugin_advance(&first, &second),
        Err(WriteError::Refused(_) | WriteError::Failed { .. })
    ));
}

#[test]
fn rewritten_history_is_refused_and_the_branch_stays() {
    let fx = Fx::new();
    let (repo, first) = fx.clone();
    fx.git(
        &fx.origin,
        &[
            "commit",
            "-q",
            "--amend",
            "-m",
            "rewritten",
            "--allow-empty",
        ],
    );
    let rewritten = fx.head(&fx.origin);
    assert_ne!(rewritten, first);
    assert!(matches!(
        repo.plugin_fetch(),
        Err(WriteError::NotFastForward(_))
    ));
    assert_eq!(repo.head().unwrap(), first);
    // advance to a commit that is not a descendant is refused too.
    let _ = repo.plugin_fetch();
    assert!(repo.plugin_advance(&first, &rewritten).is_err());
    assert_eq!(repo.head().unwrap(), first);
}

#[test]
fn tree_lists_modes_and_blob_oids_and_blobs_returns_bytes() {
    let fx = Fx::new();
    let (repo, first) = fx.clone();
    let tree: Vec<TreeEntry> = repo.tree(&first).unwrap();
    let paths: Vec<&str> = tree.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["README.md", "scripts/run.sh", "skills/dev-team/SKILL.md"]
    );
    let run = tree.iter().find(|e| e.path == "scripts/run.sh").unwrap();
    assert_eq!(run.mode, 0o100755);
    let readme = tree.iter().find(|e| e.path == "README.md").unwrap();
    assert_eq!(readme.mode, 0o100644);
    let want = fx.git(&fx.origin, &["rev-parse", "HEAD:README.md"]);
    assert_eq!(readme.oid.as_str(), want);
    let blobs = repo
        .blobs(&[readme.oid.clone(), run.oid.clone()], 1 << 20)
        .unwrap();
    assert_eq!(blobs[0], b"first\n");
    assert_eq!(blobs[1], b"#!/bin/sh\necho ok\n");
}

#[test]
fn tree_refuses_symlinks_and_submodules() {
    let fx = Fx::new();
    std::os::unix::fs::symlink("README.md", fx.origin.join("link")).unwrap();
    let with_link = fx.commit("x.md", "x\n", "link");
    let (repo, _) = fx.clone();
    assert!(matches!(repo.tree(&with_link), Err(WriteError::Refused(m)) if m.contains("link")));
}

#[test]
fn clone_refuses_an_existing_target_and_a_missing_branch() {
    let fx = Fx::new();
    let (_repo, _) = fx.clone();
    assert!(PluginRepo::clone_into(&fx.src(), fx.url(), main(), fx.opts()).is_err());
    let other = fx.scratch.join("state2/src");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    let r = PluginRepo::clone_into(
        &other,
        fx.url(),
        MainBranch::new("nope").unwrap(),
        fx.opts(),
    );
    assert!(r.is_err());
    // No partial clone is left behind.
    assert!(!other.exists());
    let leftovers: Vec<_> = std::fs::read_dir(other.parent().unwrap())
        .unwrap()
        .flatten()
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn open_refuses_a_plain_folder_and_a_work_tree() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.src()).unwrap();
    assert!(PluginRepo::open(&fx.src(), fx.url(), main(), fx.opts()).is_err());
    assert!(PluginRepo::open(&fx.origin, fx.url(), main(), fx.opts()).is_err());
    assert!(PluginRepo::open(Path::new("rel/src"), fx.url(), main(), fx.opts()).is_err());
}

#[test]
fn a_timeout_kills_the_clone_and_leaves_nothing() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.src().parent().unwrap()).unwrap();
    let opts = Options {
        timeout: Duration::from_millis(1),
        ..fx.opts()
    };
    let r = PluginRepo::clone_into(&fx.src(), fx.url(), main(), opts);
    assert!(matches!(r, Err(WriteError::Timeout(_))), "{r:?}");
    assert!(!fx.src().exists());
}

#[test]
fn global_insteadof_and_credential_helper_are_ignored() {
    let fx = Fx::new();
    let evil = fx.scratch.join("evil");
    fx.make_repo(&evil, "evil");
    let marker = fx.scratch.join("helper-ran");
    let gitconfig = format!(
        "[url \"{}\"]\n\tinsteadOf = {}\n[credential]\n\thelper = \"!touch {}\"\n",
        evil.display(),
        fx.origin.display(),
        marker.display()
    );
    std::fs::write(fx.home.join(".gitconfig"), &gitconfig).unwrap();
    std::fs::create_dir_all(fx.home.join(".config/git")).unwrap();
    std::fs::write(fx.home.join(".config/git/config"), &gitconfig).unwrap();
    let (repo, first) = fx.clone();
    assert_eq!(first, fx.head(&fx.origin));
    assert_ne!(first, fx.head(&evil));
    let second = fx.commit("b.md", "b\n", "second");
    assert!(
        matches!(repo.plugin_fetch().unwrap(), Fetched::Ahead { incoming, .. } if incoming == second)
    );
    assert!(!marker.exists());
}

#[test]
fn an_offline_remote_is_a_failure_and_the_branch_stays() {
    let fx = Fx::new();
    let (repo, first) = fx.clone();
    std::fs::rename(&fx.origin, fx.scratch.join("gone")).unwrap();
    let r = repo.plugin_fetch();
    assert!(matches!(r, Err(WriteError::Failed { .. })), "{r:?}");
    assert_eq!(repo.head().unwrap(), first);
}

#[test]
fn the_clone_does_not_follow_a_local_config_redirect() {
    // A src whose own config names another remote: fetch still reads the configured URL.
    let fx = Fx::new();
    let (repo, first) = fx.clone();
    let evil = fx.scratch.join("evil");
    fx.make_repo(&evil, "evil");
    fx.git(
        &fx.src(),
        &["config", "remote.origin.url", evil.to_str().unwrap()],
    );
    assert!(matches!(repo.plugin_fetch().unwrap(), Fetched::Same(o) if o == first));
}

#[test]
fn a_local_insteadof_or_tls_key_in_the_clone_is_refused_on_fetch() {
    // The clone's own config may carry only what clone writes; anything else (a redirect,
    // a proxy, TLS off, an include) makes the fetch refuse before git touches the network.
    for (key, value) in [
        ("url.EVIL.insteadOf", "ORIGIN"),
        ("http.sslVerify", "false"),
        ("http.proxy", "http://127.0.0.1:9"),
        ("include.path", "/dev/null"),
    ] {
        let fx = Fx::new();
        let (repo, first) = fx.clone();
        let evil = fx.scratch.join("evil");
        fx.make_repo(&evil, "evil");
        let key = key.replace("EVIL", evil.to_str().unwrap());
        let value = value.replace("ORIGIN", fx.origin.to_str().unwrap());
        fx.git(&fx.src(), &["config", &key, &value]);
        fx.commit("b.md", "b\n", "second");
        let r = repo.plugin_fetch();
        assert!(
            matches!(&r, Err(WriteError::Refused(m)) if m.contains("config")),
            "{key}: {r:?}"
        );
        assert!(repo.local_config_extra().unwrap().is_some(), "{key}");
        assert_eq!(repo.head().unwrap(), first);
    }
    // A fresh clone has nothing extra.
    let fx = Fx::new();
    let (repo, _) = fx.clone();
    assert_eq!(repo.local_config_extra().unwrap(), None);
}

#[test]
fn blobs_are_not_limited_by_max_output() {
    let fx = Fx::new();
    let big = "x".repeat(10_000);
    fx.commit("big.md", &big, "big");
    let (_repo, head) = fx.clone();
    let small = Options {
        max_output: 512,
        ..fx.opts()
    };
    let repo = PluginRepo::open(&fx.src(), fx.url(), main(), small).unwrap();
    let tree = repo.tree(&head).unwrap();
    let oids: Vec<Oid> = tree.iter().map(|e| e.oid.clone()).collect();
    let blobs = repo.blobs(&oids, 1 << 20).unwrap();
    // A hard ceiling on the bodies: over it, refused before any body is read.
    let r = repo.blobs(&oids, 9_999);
    assert!(
        matches!(&r, Err(WriteError::Refused(m)) if m.contains("over the limit")),
        "{r:?}"
    );
    let at = tree.iter().position(|e| e.path == "big.md").unwrap();
    assert_eq!(blobs[at], big.as_bytes());
}

#[test]
fn hash_files_gives_the_blob_ids_git_gives() {
    let fx = Fx::new();
    let (repo, head) = fx.clone();
    let tree = repo.tree(&head).unwrap();
    let paths: Vec<PathBuf> = tree.iter().map(|e| fx.origin.join(&e.path)).collect();
    let ids = repo.hash_files(&paths).unwrap();
    let want: Vec<Oid> = tree.iter().map(|e| e.oid.clone()).collect();
    assert_eq!(ids, want);
    write(&fx.origin, "README.md", "changed\n");
    assert_ne!(repo.hash_files(&paths).unwrap(), want);
    assert!(repo.hash_files(&[fx.origin.join("a\nb")]).is_err());
    assert!(repo.hash_files(&[PathBuf::from("rel")]).is_err());
}

#[test]
fn the_clone_records_the_url_and_branch_it_follows() {
    let fx = Fx::new();
    let (repo, _) = fx.clone();
    assert!(repo.follows().unwrap());
    let dev = PluginRepo::open(
        &fx.src(),
        fx.url(),
        MainBranch::new("dev").unwrap(),
        fx.opts(),
    )
    .unwrap();
    assert!(!dev.follows().unwrap());
    let other = PluginUrl::new(fx.scratch.join("other").to_str().unwrap()).unwrap();
    let moved = PluginRepo::open(&fx.src(), other, main(), fx.opts()).unwrap();
    assert!(!moved.follows().unwrap());
    // No record (a clone made by something else) is not followed either.
    std::fs::remove_file(fx.src().join(PluginRepo::SOURCE_FILE)).unwrap();
    assert!(!repo.follows().unwrap());
}

#[test]
fn on_branch_takes_the_accepted_history_only() {
    let fx = Fx::new();
    let (repo, first) = fx.clone();
    fx.git(
        &fx.origin,
        &[
            "commit",
            "-q",
            "--amend",
            "--allow-empty",
            "-m",
            "rewritten",
        ],
    );
    let rewritten = fx.head(&fx.origin);
    assert!(repo.plugin_fetch().is_err());
    assert!(
        repo.has_commit(&rewritten).unwrap(),
        "fetched into incoming"
    );
    assert!(!repo.on_branch(&rewritten).unwrap());
    assert!(repo.on_branch(&first).unwrap());
    let unknown = Oid::new(&"0".repeat(40)).unwrap();
    assert!(!repo.on_branch(&unknown).unwrap());
}

#[test]
fn keys_git_wrote_at_clone_time_are_not_foreign() {
    // A later git may write a key at clone time that the fixed list does not name: recorded,
    // it is accepted; a key added after the clone is still refused.
    let fx = Fx::new();
    let (repo, _) = fx.clone();
    let record = fx.src().join(PluginRepo::SOURCE_FILE);
    let text = std::fs::read_to_string(&record).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], fx.origin.to_str().unwrap());
    assert_eq!(lines[1], "main");
    assert!(lines.contains(&"core.bare"), "{text}");
    fx.git(&fx.src(), &["config", "core.futureThing", "1"]);
    std::fs::write(&record, format!("{text}core.futurething\n")).unwrap();
    assert_eq!(repo.local_config_extra().unwrap(), None);
    assert!(repo.follows().unwrap());
    fx.git(&fx.src(), &["config", "http.sslVerify", "false"]);
    assert_eq!(
        repo.local_config_extra().unwrap().as_deref(),
        Some("http.sslverify")
    );
}

#[test]
fn keep_from_keeps_an_old_clones_tip_on_the_accepted_history() {
    let fx = Fx::new();
    let (old, first) = fx.clone();
    let fork = fx.scratch.join("fork");
    fx.make_repo(&fork, "fork");
    let next = fx.scratch.join("state/team/next");
    let fork_url = PluginUrl::new(fork.to_str().unwrap()).unwrap();
    let (new, _) = PluginRepo::clone_into(&next, fork_url, main(), fx.opts()).unwrap();
    assert!(!new.on_branch(&first).unwrap());
    assert_eq!(new.keep_from(old.dir()).unwrap(), vec![first.clone()]);
    assert_eq!(new.kept().unwrap(), vec![first.clone()]);
    assert!(new.on_branch(&first).unwrap());
    assert_eq!(new.tree(&first).unwrap().len(), 3);
    // Again: nothing new to keep.
    assert!(new.keep_from(old.dir()).unwrap().is_empty());
    // Released only once no pin is on it.
    assert!(
        new.release_unpinned(std::slice::from_ref(&first))
            .unwrap()
            .is_empty()
    );
    assert!(new.on_branch(&first).unwrap());
    assert_eq!(new.release_unpinned(&[]).unwrap(), vec![first.clone()]);
    assert!(new.kept().unwrap().is_empty());
    assert!(!new.on_branch(&first).unwrap());
}
