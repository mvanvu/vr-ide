//! Server git tests (SEC-R22, AC-R12): the argument allow-list, the working-directory rule, the
//! shared hardened runner (forced config, hostile repository), limits, `GitProbe` and `NoGit`,
//! through the module API and over the wire.

use std::ffi::OsString;
use std::fs;
use std::io::{PipeWriter, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use vr_proto::ProtoError;
use vr_proto::limits::GIT_STDERR_MAX;
use vr_proto::marker::{MARKER_LEN, Nonce, start_line, start_marker};
use vr_proto::msg::{ClientMsg, PathProbe, Request, Response, RpcError, ServerMsg};
use vr_server::ServeOptions;
use vr_server::git::{
    self, HEAD_WIRE_MAX, OUTPUT_MAX, RunArgs, RunOutput, State, TIMEOUT_DEFAULT, TIMEOUT_MAX,
};

// --- helpers -----------------------------------------------------------------------------------

fn sh(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .status()
        .expect("git");
    assert!(st.success(), "git {args:?}");
}

/// A repo with one commit of `a.txt` ("one\ntwo\n"); returns (tempdir, canonical work tree).
fn repo() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::tempdir().expect("tempdir");
    let w = t.path().join("repo");
    fs::create_dir(&w).expect("mkdir");
    sh(&w, &["init", "-q", "-b", "main"]);
    sh(&w, &["config", "user.name", "t"]);
    sh(&w, &["config", "user.email", "t@t"]);
    fs::write(w.join("a.txt"), "one\ntwo\n").expect("write");
    sh(&w, &["add", "a.txt"]);
    sh(&w, &["commit", "-q", "-m", "init"]);
    let real = fs::canonicalize(&w).expect("canon");
    (t, real)
}

fn bytes(p: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().to_vec()
}

fn words(w: &[&str]) -> Vec<Vec<u8>> {
    w.iter().map(|s| s.as_bytes().to_vec()).collect()
}

fn no_cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

/// The module state with the root list the handler takes from fs_read's root table (canonical
/// server paths).
struct Rooted {
    st: State,
    roots: std::cell::RefCell<Vec<PathBuf>>,
}

impl Rooted {
    fn new(st: State, roots: &[PathBuf]) -> Rooted {
        Rooted {
            st,
            roots: std::cell::RefCell::new(roots.to_vec()),
        }
    }

    fn run(
        &self,
        prefix: Option<&Path>,
        req: RunArgs<'_>,
        cancel: Arc<AtomicBool>,
    ) -> Result<RunOutput, RpcError> {
        self.st.run(prefix, &self.roots.borrow(), req, cancel)
    }

    fn probe(
        &self,
        prefix: Option<&Path>,
        paths: &[Vec<u8>],
    ) -> Result<Vec<Option<PathProbe>>, RpcError> {
        self.st.probe(prefix, paths)
    }

    fn close_all(&self) {
        self.roots.borrow_mut().clear();
    }
}

fn run_in(
    st: &Rooted,
    cwd: &Path,
    args: &[&str],
    stdin: Option<&[u8]>,
) -> Result<RunOutput, RpcError> {
    let a = words(args);
    let c = bytes(cwd);
    st.run(
        None,
        RunArgs {
            cwd: &c,
            args: &a,
            stdin,
            timeout_ms: 10_000,
            max_output: 1 << 20,
        },
        no_cancel(),
    )
}

fn code_of(out: &RunOutput) -> (i32, Vec<u8>, bool) {
    match &out.done {
        Response::GitDone {
            code,
            stderr,
            truncated,
        } => (*code, stderr.clone(), *truncated),
        other => panic!("not GitDone: {other:?}"),
    }
}

fn env_of(pairs: &[(&str, &Path)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), v.as_os_str().to_os_string()))
        .collect()
}

/// A fake `git` that records its argv and environment per subcommand into its own directory.
/// `FAKE_MODE` (passed through the cleared environment, it is not a `GIT_*` name) picks a
/// behaviour: `sleep`, `stderr` (70,000 invalid UTF-8 bytes), `big` (4,000 bytes of stdout).
struct Fake {
    _t: tempfile::TempDir,
    bin: PathBuf,
    work: PathBuf,
}

const FAKE_GIT: &str = r#"#!/bin/sh
d=$(dirname "$0")
printf '%s\n' "$@" > "$d/argv.$3"
env > "$d/env.$3"
[ "$3" = config ] && exit 1
case "$FAKE_MODE" in
  sleep) sleep 5 ;;
  stderr) head -c 70000 /dev/zero | tr '\0' '\377' >&2; exit 3 ;;
  big) head -c 4000 /dev/zero ;;
  *) printf 'fake-out' ;;
esac
exit 0
"#;

fn fake() -> Fake {
    let t = tempfile::tempdir().expect("tempdir");
    let bin = fs::canonicalize(t.path()).expect("canon").join("bin");
    fs::create_dir(&bin).expect("mkdir");
    let git = bin.join("git");
    fs::write(&git, FAKE_GIT).expect("write");
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).expect("chmod");
    let work = fs::canonicalize(t.path()).expect("canon").join("work");
    fs::create_dir(&work).expect("mkdir");
    Fake { _t: t, bin, work }
}

impl Fake {
    fn state(&self, mode: &str) -> Rooted {
        let mut path = self.bin.as_os_str().to_os_string();
        path.push(":/usr/bin:/bin");
        let mut env = vec![
            ("PATH".into(), path),
            ("HOME".into(), self.work.clone().into()),
        ];
        env.push(("FAKE_MODE".into(), mode.into()));
        env.push(("GIT_DIR".into(), "/evil".into()));
        env.push(("GIT_CONFIG_PARAMETERS".into(), "'core.pager'='evil'".into()));
        Rooted::new(State::with_env(env), std::slice::from_ref(&self.work))
    }

    fn ran(&self, sub: &str) -> bool {
        self.bin.join(format!("argv.{sub}")).exists()
    }
}

// --- arguments ---------------------------------------------------------------------------------

#[test]
fn git_threat_model_words_are_refused_before_git_runs() {
    let f = fake();
    let st = f.state("");
    for bad in [
        &["rev-parse", "--output=/x", "HEAD"][..],
        &["-c", "core.sshCommand=x", "rev-parse", "HEAD"],
        &["rev-parse", "-c", "core.sshCommand=x"],
        &["ls-tree", "--upload-pack=x", "HEAD"],
        &["status"],
        &["config", "core.autocrlf", "true"],
        &["blame", "--contents", "/etc/passwd", "--", "a"],
        &["ls-files", "--", "../x"],
        &["ls-files", "--", "/etc/passwd"],
        &[],
    ] {
        assert_eq!(
            run_in(&st, &f.work, bad, None),
            Err(RpcError::GitRefused),
            "{bad:?}"
        );
    }
    assert!(!f.ran("rev-parse") && !f.ran("ls-tree") && !f.ran("config"));
    assert!(!f.ran("status") && !f.ran("blame") && !f.ran("ls-files"));
}

#[test]
fn git_dir_is_only_a_bare_rev_parse_query_word() {
    // D57: `--git-dir` as rev-parse's query word, never as an option with a value.
    assert_eq!(git::check_args(&words(&["rev-parse", "--git-dir"])), Ok(()));
    for bad in [
        &["rev-parse", "--git-dir=/x"][..],
        &["rev-parse", "--git-dir", "/x"],
        &["ls-files", "--git-dir", "--"],
        &["--git-dir=/x", "rev-parse"],
        &["rev-parse", "--work-tree=/x"],
    ] {
        assert_eq!(
            git::check_args(&words(bad)),
            Err(RpcError::GitRefused),
            "{bad:?}"
        );
    }
}

#[test]
fn git_arguments_are_checked_before_the_cwd_and_the_runner() {
    let st = Rooted::new(
        State::with_env(env_of(&[("PATH", Path::new("/nonexistent"))])),
        &[],
    );
    let a = words(&["rev-parse", "--output=/x"]);
    let r = st.run(
        None,
        RunArgs {
            cwd: b"relative",
            args: &a,
            stdin: None,
            timeout_ms: 0,
            max_output: 0,
        },
        no_cancel(),
    );
    assert_eq!(r.unwrap_err(), RpcError::GitRefused);
}

// --- working directory -------------------------------------------------------------------------

#[test]
fn git_cwd_must_be_a_root_beneath_one_or_an_ancestor() {
    let t = tempfile::tempdir().expect("tempdir");
    let base = fs::canonicalize(t.path()).expect("canon");
    let root = base.join("parent/root");
    let sub = root.join("sub");
    let sibling = base.join("parent/sibling");
    fs::create_dir_all(&sub).expect("mkdir");
    fs::create_dir_all(&sibling).expect("mkdir");
    fs::write(root.join("file"), "x").expect("write");
    std::os::unix::fs::symlink(&sibling, root.join("out")).expect("symlink");
    fs::create_dir(base.join("parent/.git")).expect("mkdir");
    let roots = vec![root.clone()];
    let ok = |p: &Path| git::check_cwd(&bytes(p), None, &roots);

    assert_eq!(ok(&root), Ok(root.clone()));
    assert_eq!(ok(&sub), Ok(sub.clone()));
    // Parent repository: the nearest ancestor of a root that holds `.git`.
    assert_eq!(ok(&base.join("parent")), Ok(base.join("parent")));

    let outside = |p: &Path| RpcError::OutsideRoot { target: bytes(p) };
    // Above the parent repository: no longer the repository of any root.
    assert_eq!(ok(&base), Err(outside(&base)));
    assert_eq!(ok(Path::new("/")), Err(outside(Path::new("/"))));
    assert_eq!(ok(&sibling), Err(outside(&sibling)));
    // Decided on the resolved path: a link and `..` cannot leave the root.
    assert_eq!(ok(&root.join("out")), Err(outside(&root.join("out"))));
    let dotdot = root.join("../sibling");
    assert_eq!(ok(&dotdot), Err(outside(&dotdot)));
    assert_eq!(ok(&root.join("missing")), Err(RpcError::NotFound));
    assert_eq!(ok(&root.join("file")), Err(RpcError::NotDir));
    assert_eq!(
        git::check_cwd(b"parent/root", None, &roots),
        Err(RpcError::BadPath)
    );
    assert_eq!(git::check_cwd(b"", None, &roots), Err(RpcError::BadPath));
    assert_eq!(
        git::check_cwd(b"/a\0b", None, &roots),
        Err(RpcError::BadPath)
    );
    // No open root: nothing is allowed.
    assert_eq!(
        git::check_cwd(&bytes(&root), None, &[]),
        Err(outside(&root))
    );
}

#[test]
fn git_cwd_of_an_outer_repository_around_a_nested_root_repository_is_outside() {
    // R13 review: a root that is its own repository inside another one (dotfiles in the home
    // folder) must not open the outer repository to `ls-files` / `cat-file`.
    let t = tempfile::tempdir().expect("tempdir");
    let base = fs::canonicalize(t.path()).expect("canon");
    let outer = base.join("outer");
    let inner = outer.join("work/inner");
    fs::create_dir_all(outer.join(".git")).expect("mkdir");
    fs::create_dir_all(inner.join(".git")).expect("mkdir");
    // A `.git` file (worktree or submodule) counts as a repository too.
    let wt = outer.join("wt");
    let wt_root = wt.join("src");
    fs::create_dir_all(&wt_root).expect("mkdir");
    fs::write(wt.join(".git"), "gitdir: /elsewhere\n").expect("write");
    let roots = vec![inner.clone(), wt_root.clone()];
    let ok = |p: &Path| git::check_cwd(&bytes(p), None, &roots);
    let outside = |p: &Path| RpcError::OutsideRoot { target: bytes(p) };
    assert_eq!(ok(&inner), Ok(inner.clone()));
    assert_eq!(ok(&outer), Err(outside(&outer)));
    assert_eq!(ok(&outer.join("work")), Err(outside(&outer.join("work"))));
    assert_eq!(ok(&wt), Ok(wt.clone()));
    // A root in no repository at all allows no ancestor.
    let plain = base.join("plain/root");
    fs::create_dir_all(&plain).expect("mkdir");
    let plain_roots = vec![plain.clone()];
    assert_eq!(
        git::check_cwd(&bytes(&base.join("plain")), None, &plain_roots),
        Err(outside(&base.join("plain")))
    );
}

#[test]
fn git_runs_only_in_open_roots_and_stops_after_close() {
    let f = fake();
    let st = f.state("");
    let other = tempfile::tempdir().expect("tempdir");
    let other = fs::canonicalize(other.path()).expect("canon");
    assert!(matches!(
        run_in(&st, &other, &["rev-parse", "HEAD"], None),
        Err(RpcError::OutsideRoot { .. })
    ));
    assert!(!f.ran("rev-parse"));
    assert!(run_in(&st, &f.work, &["rev-parse", "HEAD"], None).is_ok());
    st.close_all();
    assert!(matches!(
        run_in(&st, &f.work, &["rev-parse", "HEAD"], None),
        Err(RpcError::OutsideRoot { .. })
    ));
}

#[test]
fn git_cwd_and_probes_go_beneath_the_testkit_prefix() {
    let (_t, w) = repo();
    let prefix = w.parent().expect("parent").to_path_buf();
    let st = Rooted::new(State::default(), std::slice::from_ref(&w));
    let a = words(&["rev-parse", "--show-toplevel"]);
    let out = st
        .run(
            Some(&prefix),
            RunArgs {
                cwd: b"/repo",
                args: &a,
                stdin: None,
                timeout_ms: 0,
                max_output: 0,
            },
            no_cancel(),
        )
        .expect("run");
    assert_eq!(out.stdout, [bytes(&w), b"\n".to_vec()].concat());
    let p = st
        .probe(Some(&prefix), &[b"/repo/.git/HEAD".to_vec()])
        .expect("probe");
    assert_eq!(
        p[0].as_ref().and_then(|p| p.head.clone()).as_deref(),
        Some("ref: refs/heads/main\n")
    );
}

// --- the shared hardened runner ----------------------------------------------------------------

#[test]
fn git_runs_through_the_vr_git_runner_with_its_forced_config() {
    let f = fake();
    let st = f.state("");
    let out = run_in(&st, &f.work, &["rev-parse", "--show-toplevel"], None).expect("run");
    assert_eq!(out.stdout, b"fake-out");
    let argv = fs::read_to_string(f.bin.join("argv.rev-parse")).expect("argv");
    assert_eq!(
        argv.lines().collect::<Vec<_>>(),
        [
            "--no-pager",
            "--literal-pathspecs",
            "rev-parse",
            "--show-toplevel"
        ]
    );
    let env = fs::read_to_string(f.bin.join("env.rev-parse")).expect("env");
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    // Every key of the vr-git list, in order, with its value: the helper has no list of its own.
    for (i, (k, v)) in vr_git::FIXED_CONFIG.iter().enumerate() {
        assert_eq!(get(&format!("GIT_CONFIG_KEY_{i}")).as_deref(), Some(*k));
        assert_eq!(get(&format!("GIT_CONFIG_VALUE_{i}")).as_deref(), Some(*v));
    }
    assert_eq!(get("GIT_ALLOW_PROTOCOL").as_deref(), Some("none"));
    assert_eq!(get("GIT_TERMINAL_PROMPT").as_deref(), Some("0"));
    assert_eq!(get("GIT_OPTIONAL_LOCKS").as_deref(), Some("0"));
    assert_eq!(get("GIT_DIR"), None, "outer GIT_DIR is dropped");
    assert_eq!(get("GIT_CONFIG_PARAMETERS"), None);
    // The driver list was read first (blanking runs before every read).
    assert!(f.ran("config"));
}

#[test]
fn git_hostile_repository_runs_no_program() {
    let (t, w) = repo();
    let marker = t.path().join("MARK");
    let evil = t.path().join("evil");
    fs::write(
        &evil,
        format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
    )
    .expect("write");
    fs::set_permissions(&evil, fs::Permissions::from_mode(0o755)).expect("chmod");
    let e = evil.to_str().expect("utf8");
    sh(&w, &["config", "core.fsmonitor", e]);
    sh(&w, &["config", "filter.evil.clean", e]);
    sh(&w, &["config", "filter.evil.smudge", e]);
    sh(&w, &["config", "filter.evil.required", "true"]);
    sh(&w, &["config", "diff.evil.textconv", e]);
    let hooks = w.join(".git/hooks");
    fs::create_dir_all(&hooks).expect("hooks");
    for h in [
        "post-index-change",
        "reference-transaction",
        "post-checkout",
    ] {
        fs::copy(&evil, hooks.join(h)).expect("hook");
    }
    fs::write(w.join(".gitattributes"), "* filter=evil diff=evil\n").expect("attrs");
    fs::write(w.join("a.txt"), "one\nchanged\n").expect("touch work tree");

    // Control: a plain git in this repo does run the planted program.
    let _ = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&w)
        .env("HOME", t.path())
        .output()
        .expect("git");
    assert!(marker.exists(), "control: the hostile config is live");
    fs::remove_file(&marker).expect("rm");

    let st = Rooted::new(State::default(), std::slice::from_ref(&w));
    let oid = {
        let o =
            run_in(&st, &w, &["ls-files", "-z", "--stage", "--", "a.txt"], None).expect("ls-files");
        let text = String::from_utf8(o.stdout).expect("utf8");
        text.split_whitespace().nth(1).expect("oid").to_string()
    };
    for args in [
        &["rev-parse", "--is-inside-work-tree", "--show-toplevel"][..],
        &["symbolic-ref", "-q", "HEAD"],
        &["check-attr", "-z", "text", "crlf", "eol", "--", "a.txt"],
        &["ls-tree", "-z", "--name-only", "HEAD", "--"],
        &["cat-file", "blob", &oid],
        &["config", "--get", "core.autocrlf"],
    ] {
        run_in(&st, &w, args, None).expect("read");
    }
    // With the textconv program blanked git may refuse this blame (exit 128); either way it is
    // an answer and nothing planted runs.
    run_in(
        &st,
        &w,
        &["blame", "--porcelain", "--contents", "-", "--", "a.txt"],
        Some(b"one\nchanged\n"),
    )
    .expect("blame");
    assert!(!marker.exists(), "no planted program ran");
}

#[test]
fn git_answers_the_servers_repository_state() {
    let (_t, w) = repo();
    let st = Rooted::new(State::default(), std::slice::from_ref(&w));
    let top = run_in(&st, &w, &["rev-parse", "--show-toplevel"], None).expect("run");
    assert_eq!(code_of(&top).0, 0);
    assert_eq!(top.stdout, [bytes(&w), b"\n".to_vec()].concat());
    let head = run_in(&st, &w, &["symbolic-ref", "-q", "HEAD"], None).expect("run");
    assert_eq!(head.stdout, b"refs/heads/main\n");
    let ls = run_in(&st, &w, &["ls-files", "-z", "--stage", "--", "a.txt"], None).expect("run");
    let oid = String::from_utf8(ls.stdout).expect("utf8");
    let oid = oid.split_whitespace().nth(1).expect("oid").to_string();
    let blob = run_in(&st, &w, &["cat-file", "blob", &oid], None).expect("run");
    assert_eq!(blob.stdout, b"one\ntwo\n");
    let blame = run_in(
        &st,
        &w,
        &["blame", "--porcelain", "--contents", "-", "--", "a.txt"],
        Some(b"one\nthree\n"),
    )
    .expect("run");
    let text = String::from_utf8_lossy(&blame.stdout);
    assert!(
        text.contains("\tone\n") && text.contains("\tthree\n"),
        "{text}"
    );
    // A non-zero exit is an answer, not an error.
    let up = run_in(
        &st,
        &w,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
        None,
    )
    .expect("run");
    let (code, stderr, truncated) = code_of(&up);
    assert_ne!(code, 0);
    assert!(!stderr.is_empty() && !truncated);
    // Parent repository: a root below the work tree may run git at the top.
    let sub = w.join("sub");
    fs::create_dir(&sub).expect("mkdir");
    let st2 = Rooted::new(State::default(), &[sub]);
    assert!(run_in(&st2, &w, &["rev-parse", "--show-toplevel"], None).is_ok());
}

// --- limits ------------------------------------------------------------------------------------

#[test]
fn git_limits_are_clamped_to_the_helpers() {
    let l = git::limits(0, 0);
    assert_eq!((l.timeout, l.max_output), (TIMEOUT_DEFAULT, OUTPUT_MAX));
    let l = git::limits(u32::MAX, u64::MAX);
    assert_eq!((l.timeout, l.max_output), (TIMEOUT_MAX, OUTPUT_MAX));
    let l = git::limits(500, 10);
    assert_eq!((l.timeout, l.max_output), (Duration::from_millis(500), 10));
}

#[test]
fn git_output_over_the_cap_is_truncated_without_stdout() {
    let f = fake();
    let st = f.state("big");
    let a = words(&["rev-parse", "HEAD"]);
    let c = bytes(&f.work);
    let out = st
        .run(
            None,
            RunArgs {
                cwd: &c,
                args: &a,
                stdin: None,
                timeout_ms: 0,
                max_output: 100,
            },
            no_cancel(),
        )
        .expect("run");
    assert!(out.stdout.is_empty());
    assert!(code_of(&out).2, "truncated");
}

#[test]
fn git_stderr_fits_the_wire_cap() {
    let f = fake();
    let st = f.state("stderr");
    let out = run_in(&st, &f.work, &["rev-parse", "HEAD"], None).expect("run");
    let (code, stderr, _) = code_of(&out);
    assert_eq!(code, 3);
    assert!(
        !stderr.is_empty() && stderr.len() <= GIT_STDERR_MAX,
        "{}",
        stderr.len()
    );
}

#[test]
fn git_timeout_and_cancel_stop_the_run() {
    let f = fake();
    let st = f.state("sleep");
    let a = words(&["rev-parse", "HEAD"]);
    let c = bytes(&f.work);
    let req = RunArgs {
        cwd: &c,
        args: &a,
        stdin: None,
        timeout_ms: 300,
        max_output: 0,
    };
    let t0 = Instant::now();
    assert_eq!(st.run(None, req, no_cancel()), Err(RpcError::Timeout));
    assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
    let cancel = Arc::new(AtomicBool::new(true));
    assert_eq!(st.run(None, req, cancel), Err(RpcError::Cancelled));
}

// --- no git ------------------------------------------------------------------------------------

#[test]
fn git_missing_on_the_server_answers_no_git() {
    let t = tempfile::tempdir().expect("tempdir");
    let w = fs::canonicalize(t.path()).expect("canon");
    assert!(matches!(
        git::runner(Some(env_of(&[("PATH", Path::new("/nonexistent"))]))),
        Err(RpcError::NoGit)
    ));
    // A relative PATH entry holding a `git` does not count.
    let rel = w.join("git");
    fs::write(&rel, "#!/bin/sh\n").expect("write");
    fs::set_permissions(&rel, fs::Permissions::from_mode(0o755)).expect("chmod");
    let st = Rooted::new(
        State::with_env(vec![("PATH".into(), ".".into())]),
        std::slice::from_ref(&w),
    );
    assert_eq!(
        run_in(&st, &w, &["rev-parse", "HEAD"], None),
        Err(RpcError::NoGit)
    );
    assert_eq!(st.probe(None, &[bytes(&w)]), Err(RpcError::NoGit));
}

// --- probe -------------------------------------------------------------------------------------

#[test]
fn git_probe_reports_metadata_and_short_head_text_only() {
    let t = tempfile::tempdir().expect("tempdir");
    let d = fs::canonicalize(t.path()).expect("canon");
    let short = d.join("s");
    let long = d.join("l");
    let fifo = d.join("f");
    for x in [&short, &long, &fifo] {
        fs::create_dir(x).expect("mkdir");
    }
    fs::write(short.join("HEAD"), "ref: refs/heads/main\n").expect("write");
    fs::write(long.join("HEAD"), vec![b'a'; HEAD_WIRE_MAX + 1]).expect("write");
    fs::write(d.join("ORIG_HEAD"), "abc\n").expect("write");
    let edge = d.join("e");
    fs::create_dir(&edge).expect("mkdir");
    fs::write(edge.join("HEAD"), vec![b'b'; HEAD_WIRE_MAX]).expect("write");
    assert!(
        Command::new("mkfifo")
            .arg(fifo.join("HEAD"))
            .status()
            .expect("mkfifo")
            .success()
    );
    let st = State::default();
    let paths = vec![
        bytes(&short.join("HEAD")),
        bytes(&long.join("HEAD")),
        bytes(&edge.join("HEAD")),
        bytes(&d.join("ORIG_HEAD")),
        bytes(&d),
        bytes(&d.join("missing")),
        b"relative/HEAD".to_vec(),
        bytes(&fifo.join("HEAD")),
    ];
    let p = st.probe(None, &paths).expect("probe");
    assert_eq!(p.len(), paths.len());
    let head = |i: usize| p[i].as_ref().and_then(|x| x.head.clone());
    assert_eq!(head(0).as_deref(), Some("ref: refs/heads/main\n"));
    assert_eq!(p[0].as_ref().map(|x| (x.is_dir, x.len)), Some((false, 21)));
    assert_eq!(head(1), None, "longer than the wire limit: metadata only");
    assert_eq!(p[1].as_ref().map(|x| x.len), Some(HEAD_WIRE_MAX as u64 + 1));
    assert_eq!(head(2).map(|h| h.len()), Some(HEAD_WIRE_MAX));
    assert_eq!(head(3), None, "only a file named HEAD gives text");
    assert!(p[3].is_some());
    assert_eq!(p[4].as_ref().map(|x| x.is_dir), Some(true));
    assert_eq!(p[5], None);
    assert_eq!(p[6], None, "relative paths read as missing");
    assert_eq!(head(7), None, "a FIFO is never opened");
    assert!(p[7].is_some());
}

// --- over the wire -----------------------------------------------------------------------------

const WAIT: Duration = Duration::from_secs(10);

struct Client {
    w: PipeWriter,
    rx: Receiver<Result<Option<ServerMsg>, ProtoError>>,
    next: u32,
}

impl Client {
    fn launch() -> Client {
        let nonce = Nonce::from_bytes(*b"0123456789abcdef");
        let (sr, mut cw) = std::io::pipe().expect("pipe");
        let (mut cr, sw) = std::io::pipe().expect("pipe");
        thread::spawn(move || vr_server::serve(sr, sw, ServeOptions::default()));
        cw.write_all(&start_line(&nonce)).expect("start line");
        let mut m = [0u8; MARKER_LEN];
        cr.read_exact(&mut m).expect("marker");
        assert_eq!(m.as_slice(), start_marker(&nonce).as_slice());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let m = ServerMsg::read(&mut cr);
                let stop = !matches!(m, Ok(Some(_)));
                if tx.send(m).is_err() || stop {
                    break;
                }
            }
        });
        let mut c = Client { w: cw, rx, next: 1 };
        let id = c.req(Request::Hello {
            proto: vr_proto::PROTO,
            client: "test".into(),
        });
        assert!(matches!(c.res(id), Ok(Response::Welcome { .. })));
        c
    }

    fn req(&mut self, req: Request) -> u32 {
        let id = self.next;
        self.next += 1;
        let mut buf = Vec::new();
        ClientMsg::Req { stream: id, req }
            .encode(&mut buf)
            .expect("encode");
        self.w.write_all(&buf).expect("send");
        id
    }

    fn res(&self, stream: u32) -> Result<Response, RpcError> {
        match self.rx.recv_timeout(WAIT) {
            Ok(Ok(Some(ServerMsg::Res { stream: s, res }))) if s == stream => res,
            other => panic!("expected Res on {stream}, got {other:?}"),
        }
    }
}

fn git_run(cwd: &Path, args: &[&str]) -> Request {
    Request::GitRun {
        cwd: bytes(cwd),
        args: words(args),
        stdin: None,
        timeout_ms: 0,
        max_output: 0,
    }
}

#[test]
fn git_wire_refuses_bad_arguments_and_cwd_outside_every_root() {
    let (_t, w) = repo();
    let mut c = Client::launch();
    let id = c.req(git_run(&w, &["rev-parse", "--output=/x", "HEAD"]));
    assert_eq!(c.res(id), Err(RpcError::GitRefused));
    let id = c.req(git_run(&w, &["-c", "core.sshCommand=x", "rev-parse"]));
    assert_eq!(c.res(id), Err(RpcError::GitRefused));
    // No root is open on this connection.
    let id = c.req(git_run(&w, &["rev-parse", "HEAD"]));
    assert_eq!(c.res(id), Err(RpcError::OutsideRoot { target: bytes(&w) }));
}

#[test]
fn git_wire_probe_answers_in_order() {
    let (_t, w) = repo();
    let mut c = Client::launch();
    let id = c.req(Request::GitProbe {
        paths: vec![bytes(&w.join(".git/HEAD")), bytes(&w.join("nope"))],
    });
    match c.res(id) {
        Ok(Response::Probes(v)) => {
            assert_eq!(v.len(), 2);
            let p: &PathProbe = v[0].as_ref().expect("HEAD exists");
            assert_eq!(p.head.as_deref(), Some("ref: refs/heads/main\n"));
            assert_eq!(v[1], None);
        }
        other => panic!("{other:?}"),
    }
}
