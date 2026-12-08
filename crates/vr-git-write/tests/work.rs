//! Temp-repo tests of the D1 work clone (M7a): clone, status, fetch of the configured URL only,
//! plumbing commits on `team-rules/<n>`, fast-forward / reset of the local branch and the one
//! push. No network: every "remote" is a local bare repo given by its absolute path.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use vr_git_write::{MainBranch, Oid, Options, PluginUrl, WorkClone, WriteError};

struct Fx {
    _dir: tempfile::TempDir,
    scratch: PathBuf,
    home: PathBuf,
    seed: PathBuf,
    origin: PathBuf,
}

fn base_env(home: &Path) -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
    ]
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn main_branch() -> MainBranch {
    MainBranch::new("main").unwrap()
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("vr-git-write-m7a-")
            .tempdir()
            .unwrap();
        let scratch = dir.path().canonicalize().unwrap();
        let home = scratch.join("home");
        std::fs::create_dir_all(&home).unwrap();
        write(
            &home,
            ".gitconfig",
            "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n",
        );
        let fx = Fx {
            _dir: dir,
            seed: scratch.join("seed"),
            origin: scratch.join("origin.git"),
            scratch,
            home,
        };
        std::fs::create_dir_all(&fx.seed).unwrap();
        fx.git(&fx.seed, &["init", "-q", "-b", "main"]);
        write(&fx.seed, "skills/a/SKILL.md", "# A\nNever push.\n");
        write(&fx.seed, "agents/dev.md", "dev\n");
        write(&fx.seed, "scripts/run.sh", "#!/bin/sh\necho ok\n");
        fx.git(&fx.seed, &["add", "."]);
        fx.git(&fx.seed, &["update-index", "--chmod=+x", "scripts/run.sh"]);
        fx.git(&fx.seed, &["commit", "-q", "-m", "first"]);
        fx.bare(&fx.origin);
        fx.git(
            &fx.seed,
            &["push", "-q", fx.origin.to_str().unwrap(), "main:main"],
        );
        fx
    }

    fn bare(&self, path: &Path) {
        self.git(
            &self.scratch,
            &["init", "-q", "--bare", "-b", "main", path.to_str().unwrap()],
        );
    }

    fn opts(&self) -> Options {
        Options {
            env: Some(base_env(&self.home)),
            timeout: Duration::from_secs(20),
            ..Options::default()
        }
    }

    fn url(&self) -> PluginUrl {
        PluginUrl::new(self.origin.to_str().unwrap()).unwrap()
    }

    fn work_dir(&self) -> PathBuf {
        self.scratch.join("state/team/work")
    }

    fn clone(&self) -> WorkClone {
        std::fs::create_dir_all(self.work_dir().parent().unwrap()).unwrap();
        WorkClone::clone_into(&self.work_dir(), self.url(), main_branch(), self.opts()).unwrap()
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

    fn rev(&self, repo: &Path, r: &str) -> Oid {
        Oid::new(&self.git(repo, &["rev-parse", r])).unwrap()
    }

    /// A commit on origin's main made elsewhere (another machine).
    fn advance_origin(&self, rel: &str, text: &str) -> Oid {
        let o = self.origin.to_str().unwrap();
        self.git(&self.seed, &["fetch", "-q", o, "main"]);
        self.git(&self.seed, &["reset", "-q", "--hard", "FETCH_HEAD"]);
        write(&self.seed, rel, text);
        self.git(&self.seed, &["add", "."]);
        self.git(&self.seed, &["commit", "-q", "-m", "elsewhere"]);
        self.git(
            &self.seed,
            &["push", "-q", self.origin.to_str().unwrap(), "main:main"],
        );
        self.rev(&self.seed, "HEAD")
    }

    fn show(&self, repo: &Path, spec: &str) -> String {
        self.git(repo, &["show", spec])
    }

    /// The ref names origin holds, one per line.
    fn origin_refs(&self) -> String {
        self.git(&self.origin, &["for-each-ref", "--format=%(refname)"])
    }
}

#[test]
fn a_clone_is_on_the_branch_and_clean_and_dirt_or_another_branch_shows() {
    let fx = Fx::new();
    let w = fx.clone();
    let st = w.status().unwrap();
    assert_eq!(st.branch.as_deref(), Some("main"));
    assert!(!st.dirty);
    write(w.dir(), "notes.txt", "x\n");
    assert!(w.status().unwrap().dirty, "an untracked file is dirt");
    std::fs::remove_file(w.dir().join("notes.txt")).unwrap();
    write(w.dir(), "agents/dev.md", "changed\n");
    assert!(w.status().unwrap().dirty, "a tracked change is dirt");
    fx.git(w.dir(), &["checkout", "-q", "--", "agents/dev.md"]);
    fx.git(w.dir(), &["checkout", "-q", "-b", "other"]);
    let st = w.status().unwrap();
    assert_eq!(st.branch.as_deref(), Some("other"));
    assert!(!st.dirty);
    let mode = std::fs::metadata(w.dir()).unwrap().permissions();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
        0o700
    );
}

#[test]
fn only_the_top_of_a_plain_non_bare_clone_opens() {
    let fx = Fx::new();
    let w = fx.clone();
    let open = |p: &Path| WorkClone::open(p, fx.url(), main_branch(), fx.opts());
    assert!(open(w.dir()).is_ok());
    assert!(open(&fx.origin).is_err(), "bare");
    assert!(open(&w.dir().join("skills")).is_err(), "subfolder");
    let link = fx.scratch.join("link");
    std::os::unix::fs::symlink(w.dir(), &link).unwrap();
    assert!(open(&link).is_err(), "symlink");
    let linked = fx.scratch.join("linked");
    fx.git(
        w.dir(),
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            linked.to_str().unwrap(),
        ],
    );
    assert!(open(&linked).is_err(), "linked worktree (.git is a file)");
    let plain = fx.scratch.join("plain");
    std::fs::create_dir_all(plain.join(".git")).unwrap();
    assert!(open(&plain).is_err(), "an empty .git folder");
    assert!(open(Path::new("rel/work")).is_err(), "relative");
}

#[test]
fn fetch_moves_origin_only() {
    let fx = Fx::new();
    let w = fx.clone();
    let first = w.local_head().unwrap();
    assert_eq!(w.fetch().unwrap(), first);
    let tip = fx.advance_origin("agents/dev.md", "dev 2\n");
    assert_eq!(w.fetch().unwrap(), tip);
    assert_eq!(w.origin().unwrap(), tip);
    assert_eq!(
        w.local_head().unwrap(),
        first,
        "the local branch does not move"
    );
    assert_eq!(
        std::fs::read_to_string(w.dir().join("agents/dev.md")).unwrap(),
        "dev\n"
    );
    assert!(w.contains(&tip, &first).unwrap());
    assert!(!w.contains(&first, &tip).unwrap());
}

#[test]
fn a_tree_with_a_symlink_or_a_submodule_is_refused() {
    let fx = Fx::new();
    let w = fx.clone();
    std::os::unix::fs::symlink("../agents/dev.md", fx.seed.join("skills/link.md")).unwrap();
    let sym = fx.advance_origin("README.md", "r\n");
    w.fetch().unwrap();
    let e = w.tree(&sym).unwrap_err().to_string();
    assert!(e.contains("symbolic link"), "{e}");

    fx.git(&fx.seed, &["rm", "-q", "skills/link.md"]);
    let gitlink = format!("160000,{},vendor/sub", sym);
    fx.git(
        &fx.seed,
        &["update-index", "--add", "--cacheinfo", &gitlink],
    );
    fx.git(&fx.seed, &["commit", "-q", "-m", "sub"]);
    fx.git(
        &fx.seed,
        &["push", "-q", fx.origin.to_str().unwrap(), "main:main"],
    );
    let sub = w.fetch().unwrap();
    let e = w.tree(&sub).unwrap_err().to_string();
    assert!(e.contains("submodule"), "{e}");
}

#[test]
fn a_commit_replaces_only_the_named_files_keeps_modes_and_leaves_the_tree_alone() {
    let fx = Fx::new();
    let w = fx.clone();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(
            &base,
            &[
                ("skills/a/SKILL.md".into(), b"# A\nAsk first.\n".to_vec()),
                ("scripts/run.sh".into(), b"#!/bin/sh\necho two\n".to_vec()),
            ],
            "Ask before pushing",
        )
        .unwrap();
    let parent = fx.rev(w.dir(), &format!("{c}^"));
    assert_eq!(parent, base);
    assert_eq!(
        fx.show(w.dir(), &format!("{c}:skills/a/SKILL.md")),
        "# A\nAsk first."
    );
    assert_eq!(fx.show(w.dir(), &format!("{c}:agents/dev.md")), "dev");
    let ls = fx.git(w.dir(), &["ls-tree", "-r", c.as_str(), "scripts/run.sh"]);
    assert!(ls.starts_with("100755 "), "{ls}");
    let who = fx.git(
        w.dir(),
        &["log", "-1", "--format=%an <%ae>|%cn|%s", c.as_str()],
    );
    assert_eq!(
        who,
        "Rules Bot <rules@example.invalid>|Rules Bot|Ask before pushing"
    );
    assert_eq!(w.local_head().unwrap(), base, "no branch moved");
    assert!(
        !w.status().unwrap().dirty,
        "the work tree and index are untouched"
    );
    assert_eq!(
        std::fs::read_to_string(w.dir().join("skills/a/SKILL.md")).unwrap(),
        "# A\nNever push.\n"
    );
    let e = w
        .commit_files(&base, &[("skills/new.md".into(), b"x".to_vec())], "x")
        .unwrap_err();
    assert!(matches!(e, WriteError::Refused(_)), "{e}");
    assert!(w.commit_files(&base, &[], "x").is_err());
}

#[test]
fn a_commit_needs_the_users_identity() {
    let fx = Fx::new();
    let w = fx.clone();
    write(&fx.home, ".gitconfig", "");
    let base = w.fetch().unwrap();
    let e = w
        .commit_files(&base, &[("agents/dev.md".into(), b"x\n".to_vec())], "x")
        .unwrap_err()
        .to_string();
    assert!(e.contains("user.name"), "{e}");
}

#[test]
fn the_rules_branch_is_created_once_and_moves_only_from_its_value() {
    let fx = Fx::new();
    let w = fx.clone();
    let base = w.fetch().unwrap();
    let c1 = w
        .commit_files(&base, &[("agents/dev.md".into(), b"1\n".to_vec())], "one")
        .unwrap();
    let c2 = w
        .commit_files(&base, &[("agents/dev.md".into(), b"2\n".to_vec())], "two")
        .unwrap();
    assert_eq!(w.branch_oid("team-rules/3").unwrap(), None);
    w.set_rules_branch("team-rules/3", &c1, None).unwrap();
    assert_eq!(w.branch_oid("team-rules/3").unwrap(), Some(c1.clone()));
    assert!(
        w.set_rules_branch("team-rules/3", &c2, None).is_err(),
        "exists"
    );
    assert!(
        w.set_rules_branch("team-rules/3", &c2, Some(&c2)).is_err(),
        "old value"
    );
    w.set_rules_branch("team-rules/3", &c2, Some(&c1)).unwrap();
    assert!(w.delete_rules_branch("team-rules/3", &c1).is_err());
    w.delete_rules_branch("team-rules/3", &c2).unwrap();
    assert_eq!(w.branch_oid("team-rules/3").unwrap(), None);
    assert!(
        w.set_rules_branch("main", &c1, None).is_err(),
        "only team-rules/<n>"
    );
}

#[test]
fn fast_forward_and_reset_move_the_checked_out_branch_only_when_clean() {
    let fx = Fx::new();
    let w = fx.clone();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[("agents/dev.md".into(), b"new\n".to_vec())], "x")
        .unwrap();
    write(w.dir(), "stray.txt", "x\n");
    assert!(matches!(w.fast_forward(&c), Err(WriteError::Dirty(_))));
    std::fs::remove_file(w.dir().join("stray.txt")).unwrap();
    w.fast_forward(&c).unwrap();
    assert_eq!(w.local_head().unwrap(), c);
    assert_eq!(
        std::fs::read_to_string(w.dir().join("agents/dev.md")).unwrap(),
        "new\n"
    );
    assert!(
        w.reset_branch(&base, &base).is_err(),
        "the branch is not at base"
    );
    w.reset_branch(&c, &base).unwrap();
    assert_eq!(w.local_head().unwrap(), base);
    assert_eq!(
        std::fs::read_to_string(w.dir().join("agents/dev.md")).unwrap(),
        "dev\n"
    );
    assert!(!w.status().unwrap().dirty);
    // Not a descendant of the branch: refused.
    let side = fx.advance_origin("agents/dev.md", "side\n");
    w.fetch().unwrap();
    w.fast_forward(&side).unwrap();
    assert!(matches!(
        w.fast_forward(&c),
        Err(WriteError::NotFastForward(_))
    ));
    fx.git(w.dir(), &["checkout", "-q", "-b", "other"]);
    assert!(matches!(
        w.fast_forward(&side),
        Err(WriteError::WrongHead { .. })
    ));
}

#[test]
fn a_push_lands_on_the_configured_url_and_is_never_forced() {
    let fx = Fx::new();
    let w = fx.clone();
    // The clone's own remote points elsewhere (an ordinary key, not refused): the push still
    // goes to the configured URL, never to a remote name.
    let decoy = fx.scratch.join("decoy.git");
    fx.bare(&decoy);
    let d = decoy.to_str().unwrap();
    fx.git(w.dir(), &["config", "remote.origin.url", d]);
    fx.git(w.dir(), &["config", "remote.origin.pushurl", d]);
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(
            &base,
            &[("agents/dev.md".into(), b"mine\n".to_vec())],
            "mine",
        )
        .unwrap();
    w.set_rules_branch("team-rules/1", &c, None).unwrap();
    w.push_rules_branch("team-rules/1").unwrap();
    assert_eq!(fx.rev(&fx.origin, "team-rules/1"), c);
    assert_eq!(
        fx.rev(&fx.origin, "main"),
        base,
        "the plugin branch is never pushed"
    );
    assert_eq!(
        fx.git(&decoy, &["for-each-ref"]),
        "",
        "pushed to the remote name"
    );

    // The branch moves elsewhere on origin; a commit on the old head is rejected and origin
    // keeps its head (never forced).
    let other = fx.advance_origin("README.md", "elsewhere\n");
    let o = fx.origin.to_str().unwrap();
    fx.git(
        &fx.seed,
        &["push", "-q", "-f", o, "HEAD:refs/heads/team-rules/1"],
    );
    let c2 = w
        .commit_files(
            &c,
            &[("agents/dev.md".into(), b"again\n".to_vec())],
            "again",
        )
        .unwrap();
    w.set_rules_branch("team-rules/1", &c2, Some(&c)).unwrap();
    let e = w.push_rules_branch("team-rules/1").unwrap_err();
    // Told apart from a credential or hook refusal (D-WS2-9 notices).
    assert!(matches!(e, WriteError::PushRejected(_)), "{e}");
    assert_eq!(fx.rev(&fx.origin, "team-rules/1"), other, "not forced");
    // Only a team-rules/<n> name is pushed: the plugin branch or any other name is refused
    // before git runs.
    for bad in [
        "main",
        "team-rules/x",
        "refs/heads/main",
        "team-rules/1:main",
    ] {
        assert!(
            matches!(w.push_rules_branch(bad), Err(WriteError::Refused(_))),
            "{bad}"
        );
    }
    // Only the named branch is pushed: another rules branch stays local.
    w.set_rules_branch("team-rules/2", &c2, None).unwrap();
    let refs = fx.git(&fx.origin, &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(refs, "refs/heads/main\nrefs/heads/team-rules/1");
    assert_eq!(fx.rev(&fx.origin, "main"), other);
}

#[test]
fn the_remote_rules_branches_are_listed_without_changing_anything_local() {
    let fx = Fx::new();
    let w = fx.clone();
    assert_eq!(w.remote_rules_branches().unwrap(), Vec::<String>::new());
    let o = fx.origin.to_str().unwrap();
    // Branches left on origin by another machine or an earlier work clone.
    for r in [
        "team-rules/1",
        "team-rules/7",
        "team-rules-x",
        "feature/team-rules/3",
    ] {
        fx.git(
            &fx.seed,
            &["push", "-q", o, &format!("HEAD:refs/heads/{r}")],
        );
    }
    let mut names = w.remote_rules_branches().unwrap();
    names.sort();
    assert_eq!(names, vec!["team-rules/1", "team-rules/7"]);
    assert_eq!(w.branch_oid("team-rules/1").unwrap(), None, "nothing local");
}

#[test]
fn a_push_through_gh_lands_like_the_helper_push_and_refuses_an_unplain_gh() {
    let fx = Fx::new();
    let w = fx.clone();
    let c = ready_commit(&w, "via gh\n");
    let gh = fx.scratch.join("bin/gh");
    write(&fx.scratch, "bin/gh", "#!/bin/sh\nexit 1\n");
    assert!(matches!(
        w.push_rules_branch_via_gh("team-rules/1", Path::new("bin/gh")),
        Err(WriteError::Refused(_))
    ));
    assert!(matches!(
        w.push_rules_branch_via_gh("main", &gh),
        Err(WriteError::Refused(_))
    ));
    assert_eq!(fx.origin_refs(), "refs/heads/main", "nothing pushed yet");
    w.push_rules_branch_via_gh("team-rules/1", &gh).unwrap();
    assert_eq!(fx.rev(&fx.origin, "team-rules/1"), c);
}

#[test]
fn the_users_insteadof_is_ignored_and_only_credential_entries_are_taken() {
    let fx = Fx::new();
    let w = fx.clone();
    let decoy = fx.scratch.join("decoy.git");
    fx.bare(&decoy);
    let base = w.fetch().unwrap();
    write(
        &fx.home,
        ".gitconfig",
        &format!(
            "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n\
             [url \"{d}\"]\n\tinsteadOf = {o}\n\tpushInsteadOf = {o}\n\
             [credential]\n\thelper = store --file=/nonexistent/creds\n\
             [credential \"https://example.org\"]\n\thelper = cache\n\
             [http]\n\tproxy = http://127.0.0.1:9\n",
            d = decoy.display(),
            o = fx.origin.display()
        ),
    );
    assert_eq!(
        w.user_credentials().unwrap(),
        vec![
            (
                "credential.helper".to_string(),
                "store --file=/nonexistent/creds".to_string()
            ),
            (
                "credential.https://example.org.helper".to_string(),
                "cache".to_string()
            ),
        ]
    );
    let c = w
        .commit_files(
            &base,
            &[("agents/dev.md".into(), b"mine\n".to_vec())],
            "mine",
        )
        .unwrap();
    w.set_rules_branch("team-rules/1", &c, None).unwrap();
    w.push_rules_branch("team-rules/1").unwrap();
    assert_eq!(fx.rev(&fx.origin, "team-rules/1"), c);
    let decoy_refs = fx.git(&decoy, &["for-each-ref"]);
    assert_eq!(
        decoy_refs, "",
        "the global insteadOf did not redirect the push"
    );
    assert_eq!(w.fetch().unwrap(), base);
}

#[test]
fn a_redirect_or_program_key_in_the_clones_config_refuses_fetch_checkout_and_push() {
    let fx = Fx::new();
    let w = fx.clone();
    let base = w.fetch().unwrap();
    let o = fx.origin.to_str().unwrap().to_string();
    for (key, value) in [
        ("url./tmp/decoy.git.insteadOf", o.as_str()),
        ("http.proxy", "http://127.0.0.1:9"),
        ("credential.helper", "store"),
        ("filter.x.smudge", "touch /tmp/pwned"),
        ("remote.origin.proxy", "http://127.0.0.1:9"),
        ("core.sshCommand", "touch /tmp/pwned"),
        ("include.path", "/tmp/other.config"),
        ("core.alternateRefsCommand", "touch /tmp/pwned"),
        ("gpg.program", "touch /tmp/pwned"),
        ("gpg.ssh.program", "touch /tmp/pwned"),
        ("push.gpgSign", "true"),
    ] {
        fx.git(w.dir(), &["config", key, value]);
        let found = w.foreign_config().unwrap();
        assert_eq!(
            found.as_deref(),
            Some(key.to_ascii_lowercase().as_str()),
            "{key}"
        );
        assert!(matches!(w.fetch(), Err(WriteError::Refused(_))), "{key}");
        assert!(
            matches!(
                w.push_rules_branch("team-rules/1"),
                Err(WriteError::Refused(_))
            ),
            "{key}"
        );
        let dir = fx.scratch.join("gate");
        assert!(
            matches!(w.checkout_into(&dir, &base), Err(WriteError::Refused(_))),
            "{key}"
        );
        fx.git(w.dir(), &["config", "--unset", key]);
    }
    // Keys a normal clone has are fine.
    fx.git(w.dir(), &["config", "pull.rebase", "true"]);
    assert_eq!(w.foreign_config().unwrap(), None);
    assert_eq!(fx.rev(&fx.origin, "main"), base);
}

/// A commit on origin's main held by the rules branch `team-rules/1`, ready to push.
fn ready_commit(w: &WorkClone, text: &str) -> Oid {
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(
            &base,
            &[("agents/dev.md".into(), text.as_bytes().to_vec())],
            "mine",
        )
        .unwrap();
    w.set_rules_branch("team-rules/1", &c, None).unwrap();
    c
}

#[test]
fn a_remote_named_by_the_url_cannot_redirect_the_fetch_or_the_push() {
    let fx = Fx::new();
    let w = fx.clone();
    let c = ready_commit(&w, "mine\n");
    let decoy = fx.scratch.join("decoy.git");
    fx.bare(&decoy);
    let d = decoy.to_str().unwrap();
    let o = fx.origin.to_str().unwrap();
    // Git takes a remote named by the exact URL string, so these keys would send an
    // explicit-URL fetch or push to the decoy.
    for var in ["url", "pushurl"] {
        let key = format!("remote.{o}.{var}");
        fx.git(w.dir(), &["config", &key, d]);
        let found = w.foreign_config().unwrap();
        assert_eq!(found.as_deref(), Some(key.to_ascii_lowercase().as_str()));
        assert!(matches!(w.fetch(), Err(WriteError::Refused(_))), "{key}");
        assert!(
            matches!(
                w.push_rules_branch("team-rules/1"),
                Err(WriteError::Refused(_))
            ),
            "{key}"
        );
        fx.git(w.dir(), &["config", "--unset", &key]);
    }
    // Any other key of such a remote is refused too; a plain nickname's are not.
    fx.git(w.dir(), &["config", "remote.host:repo.fetch", "x"]);
    assert_eq!(
        w.foreign_config().unwrap().as_deref(),
        Some("remote.host:repo.fetch")
    );
    fx.git(w.dir(), &["config", "--unset", "remote.host:repo.fetch"]);
    assert_eq!(w.foreign_config().unwrap(), None);
    assert_eq!(
        fx.git(&decoy, &["for-each-ref"]),
        "",
        "the decoy stays empty"
    );
    assert_eq!(fx.origin_refs(), "refs/heads/main", "nothing was pushed");
    w.push_rules_branch("team-rules/1").unwrap();
    assert_eq!(fx.rev(&fx.origin, "team-rules/1"), c);
    assert_eq!(
        fx.git(&decoy, &["for-each-ref"]),
        "",
        "the decoy stays empty"
    );
}

#[test]
fn an_insteadof_in_the_worktree_config_is_refused() {
    let fx = Fx::new();
    let w = fx.clone();
    let c = ready_commit(&w, "mine\n");
    let decoy = fx.scratch.join("decoy.git");
    fx.bare(&decoy);
    let o = fx.origin.to_str().unwrap();
    // `git config --local` does not list `.git/config.worktree`, which git still applies.
    fx.git(w.dir(), &["config", "extensions.worktreeConfig", "true"]);
    let key = format!("url.{}.insteadOf", decoy.display());
    fx.git(w.dir(), &["config", "--worktree", &key, o]);
    let push_key = format!("url.{}.pushInsteadOf", decoy.display());
    fx.git(w.dir(), &["config", "--worktree", &push_key, o]);
    assert_eq!(
        w.foreign_config().unwrap().as_deref(),
        Some(key.to_ascii_lowercase().as_str())
    );
    assert!(matches!(w.fetch(), Err(WriteError::Refused(_))));
    assert!(matches!(
        w.push_rules_branch("team-rules/1"),
        Err(WriteError::Refused(_))
    ));
    let dir = fx.scratch.join("gate");
    assert!(matches!(
        w.checkout_into(&dir, &c),
        Err(WriteError::Refused(_))
    ));
    assert_eq!(
        fx.git(&decoy, &["for-each-ref"]),
        "",
        "the decoy stays empty"
    );
    assert_eq!(fx.origin_refs(), "refs/heads/main", "nothing was pushed");
}

#[test]
fn a_checkout_left_by_an_interrupted_check_is_removed_and_nothing_else() {
    let fx = Fx::new();
    let w = fx.clone();
    let base = w.fetch().unwrap();
    let parent = fx.scratch.join("state/team");
    // A crash between `worktree add` and its removal leaves this behind.
    let left = parent.join(".vr-ide-gate-abc123");
    std::fs::create_dir(&left).unwrap();
    w.checkout_into(&left.join("tree"), &base).unwrap();
    write(&left, "tree/__pycache__/x.pyc", "build output");
    // An empty one (crash before the checkout) and folders that are not ours.
    std::fs::create_dir(parent.join(".vr-ide-gate-empty")).unwrap();
    std::fs::create_dir(parent.join("keep-me")).unwrap();
    std::fs::create_dir(fx.scratch.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(
        fx.scratch.join("elsewhere"),
        parent.join(".vr-ide-gate-link"),
    )
    .unwrap();
    assert_eq!(
        fx.git(w.dir(), &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        2
    );
    w.remove_stale_checkouts(&parent).unwrap();
    assert!(!left.exists());
    assert!(!parent.join(".vr-ide-gate-empty").exists());
    assert!(parent.join("keep-me").is_dir());
    assert!(parent.join("work").is_dir());
    assert!(
        fx.scratch.join("elsewhere").is_dir(),
        "a link is not followed"
    );
    assert_eq!(
        fx.git(w.dir(), &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
    // Nothing to do the next time.
    w.remove_stale_checkouts(&parent).unwrap();
}

#[test]
fn a_checkout_for_the_check_is_made_and_removed() {
    let fx = Fx::new();
    let w = fx.clone();
    let base = w.fetch().unwrap();
    let c = w
        .commit_files(&base, &[("agents/dev.md".into(), b"gate\n".to_vec())], "g")
        .unwrap();
    let dir = fx.scratch.join("gate");
    std::fs::create_dir(&dir).unwrap();
    w.checkout_into(&dir, &c).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("agents/dev.md")).unwrap(),
        "gate\n"
    );
    write(&dir, "__pycache__/x.pyc", "build output");
    w.remove_checkout(&dir).unwrap();
    assert!(!dir.exists());
    assert_eq!(
        fx.git(w.dir(), &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
    assert!(!w.status().unwrap().dirty);

    let seen = w
        .with_checkout(&fx.scratch, &c, |tree| {
            write(tree, "__pycache__/y.pyc", "build output");
            (
                tree.to_path_buf(),
                std::fs::read_to_string(tree.join("agents/dev.md")).unwrap(),
            )
        })
        .unwrap();
    assert_eq!(seen.1, "gate\n");
    assert!(!seen.0.exists());
    assert!(
        !seen.0.parent().unwrap().exists(),
        "the temp folder is gone too"
    );
    assert_eq!(
        fx.git(w.dir(), &["worktree", "list", "--porcelain"])
            .matches("worktree ")
            .count(),
        1
    );
}

#[test]
fn a_clone_is_refused_over_an_existing_path() {
    let fx = Fx::new();
    let _w = fx.clone();
    let again = WorkClone::clone_into(&fx.work_dir(), fx.url(), main_branch(), fx.opts());
    assert!(matches!(again, Err(WriteError::Refused(_))));
}

fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let (ok, out, err) = git_try(home, cwd, args);
    assert!(ok, "git {args:?}: {err}");
    out
}

fn git_try(home: &Path, cwd: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new("git")
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    )
}

fn refs(home: &Path, bare: &Path) -> String {
    git(
        home,
        bare,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    )
}

fn commit(w: &WorkClone, base: &Oid, text: &str) -> Oid {
    let c = w
        .commit_files(
            base,
            &[("agents/dev.md".into(), text.as_bytes().to_vec())],
            "commit",
        )
        .unwrap();
    w.set_rules_branch("team-rules/1", &c, None).unwrap();
    c
}

#[test]
fn every_redirect_attempt_is_refused_and_the_decoys_stay_empty() {
    let dir = tempfile::Builder::new()
        .prefix("vr-git-write-redir-")
        .tempdir()
        .unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    write(
        &home,
        ".gitconfig",
        "[user]\n\tname = Rules Bot\n\temail = rules@example.invalid\n",
    );
    let bare = |name: &str| {
        let p = root.join(name);
        git(
            &home,
            &root,
            &["init", "-q", "--bare", "-b", "main", p.to_str().unwrap()],
        );
        p
    };
    let origin = bare("origin.git");
    let decoy = bare("decoy.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(&home, &seed, &["init", "-q", "-b", "main"]);
    write(&seed, "agents/dev.md", "dev\n");
    git(&home, &seed, &["add", "."]);
    git(&home, &seed, &["commit", "-q", "-m", "first"]);
    git(
        &home,
        &seed,
        &["push", "-q", origin.to_str().unwrap(), "main:main"],
    );
    // A decoy with a branch of its own, so a redirected read is visible.
    git(&home, &seed, &["checkout", "-q", "-b", "decoyonly"]);
    git(
        &home,
        &seed,
        &["push", "-q", decoy.to_str().unwrap(), "decoyonly:decoyonly"],
    );
    let decoy_before = refs(&home, &decoy);
    let o = origin.to_str().unwrap().to_string();
    let d = decoy.to_str().unwrap().to_string();
    let opts = || Options {
        env: Some(vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("HOME".into(), home.clone().into()),
            ("XDG_CONFIG_HOME".into(), home.join(".config").into()),
        ]),
        timeout: Duration::from_secs(20),
        ..Options::default()
    };
    std::fs::create_dir_all(root.join("state")).unwrap();
    let work = root.join("state/work");
    let w =
        WorkClone::clone_into(&work, PluginUrl::new(&o).unwrap(), main_branch(), opts()).unwrap();
    let base = w.fetch().unwrap();
    let c = commit(&w, &base, "mine\n");
    let origin_before = refs(&home, &origin);

    // Each attempt: (name, the git config calls that set it up, then a plain-git control of
    // whether it would redirect, the marker file that must not appear).
    struct Attempt {
        name: &'static str,
        set: Vec<Vec<String>>,
        key: String,
        control_redirects: Option<Vec<String>>,
        marker: Option<PathBuf>,
    }
    let cfg = |args: &[&str]| args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let m_alt = root.join("marker-altrefs");
    let m_gpg = root.join("marker-gpg");
    std::fs::create_dir_all(root.join("alt")).unwrap();
    let attempts = vec![
        Attempt {
            name: "remote.<url>.url",
            set: vec![cfg(&["config", &format!("remote.{o}.url"), &d])],
            key: format!("remote.{o}.url"),
            // No control here: git only reads a remote named by the URL for non-path URLs
            // (the https control is in the other test).
            control_redirects: None,
            marker: None,
        },
        Attempt {
            name: "remote.<url>.pushurl",
            set: vec![cfg(&["config", &format!("remote.{o}.pushurl"), &d])],
            key: format!("remote.{o}.pushurl"),
            control_redirects: None,
            marker: None,
        },
        Attempt {
            name: "insteadOf in config.worktree",
            set: vec![
                cfg(&["config", "extensions.worktreeConfig", "true"]),
                cfg(&["config", "--worktree", &format!("url.{d}.insteadOf"), &o]),
            ],
            key: format!("url.{d}.insteadof"),
            control_redirects: Some(cfg(&["ls-remote", &o])),
            marker: None,
        },
        Attempt {
            name: "url.* in the clone config",
            set: vec![cfg(&["config", &format!("url.{d}.insteadOf"), &o])],
            key: format!("url.{d}.insteadof"),
            control_redirects: Some(cfg(&["ls-remote", &o])),
            marker: None,
        },
        Attempt {
            name: "core.alternateRefsCommand",
            set: vec![cfg(&[
                "config",
                "core.alternateRefsCommand",
                &format!("touch {}", m_alt.display()),
            ])],
            key: "core.alternaterefscommand".into(),
            control_redirects: None,
            marker: Some(m_alt.clone()),
        },
        Attempt {
            name: "gpg.program + push.gpgSign",
            set: vec![
                cfg(&[
                    "config",
                    "gpg.program",
                    &format!("touch {}", m_gpg.display()),
                ]),
                cfg(&["config", "push.gpgSign", "true"]),
            ],
            key: "gpg.program".into(),
            control_redirects: None,
            marker: Some(m_gpg.clone()),
        },
    ];
    let copy = root.join("control");
    for a in &attempts {
        // The control: the same key on a plain copy of the clone, read by raw git.
        if let Some(args) = &a.control_redirects {
            let st = Command::new("cp")
                .arg("-a")
                .arg(&work)
                .arg(&copy)
                .status()
                .unwrap();
            assert!(st.success());
            for s in &a.set {
                let v: Vec<&str> = s.iter().map(|x| x.as_str()).collect();
                git(&home, &copy, &v);
            }
            let v: Vec<&str> = args.iter().map(|x| x.as_str()).collect();
            let seen = git(&home, &copy, &v);
            eprintln!(
                "control {}: plain git sees {:?}",
                a.name,
                seen.lines().next()
            );
            assert!(
                seen.contains("decoyonly"),
                "control: {} would not redirect plain git, the attempt proves nothing: {seen}",
                a.name
            );
            std::fs::remove_dir_all(&copy).unwrap();
        }
        for s in &a.set {
            let v: Vec<&str> = s.iter().map(|x| x.as_str()).collect();
            git(&home, w.dir(), &v);
        }
        let found = w.foreign_config().unwrap().unwrap_or_default();
        assert!(
            found.eq_ignore_ascii_case(&a.key),
            "{}: found {found:?}",
            a.name
        );
        assert!(
            matches!(w.fetch(), Err(WriteError::Refused(_))),
            "fetch {}",
            a.name
        );
        assert!(
            matches!(
                w.push_rules_branch("team-rules/1"),
                Err(WriteError::Refused(_))
            ),
            "push {}",
            a.name
        );
        assert_eq!(
            refs(&home, &decoy),
            decoy_before,
            "decoy touched by {}",
            a.name
        );
        assert_eq!(
            refs(&home, &origin),
            origin_before,
            "origin pushed by {}",
            a.name
        );
        if let Some(m) = &a.marker {
            assert!(!m.exists(), "{} ran its program", a.name);
        }
        // Back to a clean clone for the next attempt.
        for s in a.set.iter().rev() {
            if s[1] == "config" || s[0] == "config" {
                let k = s.iter().rev().nth(1).unwrap().clone();
                let (_, _, _) = git_try(&home, w.dir(), &["config", "--unset-all", &k]);
                let (_, _, _) =
                    git_try(&home, w.dir(), &["config", "--worktree", "--unset-all", &k]);
            }
        }
        let (_, _, _) = git_try(
            &home,
            w.dir(),
            &["config", "--unset", "extensions.worktreeConfig"],
        );
        let _ = std::fs::remove_file(work.join(".git/config.worktree"));
        assert_eq!(w.foreign_config().unwrap(), None, "reset after {}", a.name);
    }
    // After all refusals the push itself still works, to the configured URL only.
    w.push_rules_branch("team-rules/1").unwrap();
    assert_eq!(
        git(&home, &origin, &["rev-parse", "team-rules/1"]),
        c.as_str()
    );
    assert_eq!(refs(&home, &decoy), decoy_before);
}
